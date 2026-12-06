//! The control loop: sensors → curves → governors → hardware.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use lianctl_core::config::{Config, SensorSource, Target};
use lianctl_core::curve::{Curve, Ema, Governor};
use lianctl_core::ipc::{CurveDemand, OutputStatus, SensorStatus, Status};
use lianctl_core::{Device, Kind};
use tracing::{debug, info, warn};

use crate::ipc::Command;
use crate::sensors::Sensor;

/// Consecutive failed reads before a sensor counts as lost (its curves → 100%).
const SENSOR_GRACE_TICKS: u32 = 3;
/// How often RPM is read back from the hardware (for status).
const RPM_POLL: Duration = Duration::from_secs(5);
/// Log a summary line at least this often, even when nothing changes.
const HEARTBEAT_LOG: Duration = Duration::from_secs(600);
/// Log immediately when any output moved this many points since the last log.
const LOG_DELTA: f32 = 5.0;

// ── Hardware ───────────────────────────────────────────────────────────

pub struct Hardware {
    aio: Option<Device>,
    tl: Option<Device>,
}

fn needs(cfg: &Config) -> (bool, bool) {
    let tl = cfg.outputs.iter().any(|o| matches!(o.target, Target::TlPort { .. }));
    let aio = cfg.outputs.iter().any(|o| matches!(o.target, Target::AioFan | Target::AioPump))
        || cfg.sensors.values().any(|s| s.source == SensorSource::AioCoolant);
    (tl, aio)
}

impl Hardware {
    pub fn open(cfg: &Config, stop: &AtomicBool) -> Result<Self> {
        let (needs_tl, needs_aio) = needs(cfg);
        let mut hw = Hardware { aio: None, tl: None };
        for info in lianctl_core::discover()? {
            let slot = match info.kind {
                Kind::Aio if needs_aio && hw.aio.is_none() => &mut hw.aio,
                Kind::FanController if needs_tl && hw.tl.is_none() => &mut hw.tl,
                _ => continue,
            };
            let name = format!("{} [{}]", info.name, info.usb_path);
            let dev = lianctl_core::open(info).with_context(|| format!("opening {name}"))?;
            info!("opened {name}");
            *slot = Some(dev);
        }
        if needs_tl && hw.tl.is_none() {
            bail!("config drives TL ports but no TL controller was found");
        }
        if needs_aio && hw.aio.is_none() {
            bail!("config uses the AIO but none was found");
        }

        // The AIO settles for ~10 s before accepting control.
        let start = Instant::now();
        for dev in [&hw.aio, &hw.tl].into_iter().flatten() {
            while !dev.is_ready() {
                if stop.load(Ordering::Relaxed) {
                    bail!("interrupted during device init");
                }
                if start.elapsed() > Duration::from_secs(40) {
                    bail!("{} not ready after 40 s", dev.info.name);
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        info!("devices ready after {:.1} s", start.elapsed().as_secs_f32());
        Ok(hw)
    }

    fn write(&self, target: Target, pct: f32) -> Result<()> {
        match target {
            Target::TlPort { port } => self.tl.as_ref().unwrap().set_port_percent(port, pct),
            Target::AioFan => self.aio.as_ref().unwrap().set_aio_fan_percent(pct),
            Target::AioPump => self.aio.as_ref().unwrap().set_pump_percent(pct),
        }
    }

    fn rpm(&self, target: Target) -> Vec<u16> {
        match target {
            Target::TlPort { port } => self
                .tl
                .as_ref()
                .and_then(|d| d.port_rpms().into_iter().find(|(p, _)| *p == port))
                .map(|(_, r)| r)
                .unwrap_or_default(),
            Target::AioFan | Target::AioPump => self
                .aio
                .as_ref()
                .and_then(Device::aio_rpms)
                .map(|(f, p)| vec![if target == Target::AioFan { f } else { p }])
                .unwrap_or_default(),
        }
    }
}

// ── State ──────────────────────────────────────────────────────────────

struct SensorState {
    source: SensorSource,
    sensor: Sensor,
    ema: Ema,
    value: Option<f32>,
    raw: Option<f32>,
    failures: u32,
    lost_logged: bool,
}

impl SensorState {
    fn new(source: &SensorSource, smoothing_s: f32) -> Self {
        Self {
            source: source.clone(),
            sensor: Sensor::new(source.clone()),
            ema: Ema::new(smoothing_s),
            value: None,
            raw: None,
            failures: 0,
            lost_logged: false,
        }
    }
}

struct Output {
    name: String,
    target: Target,
    curves: Vec<(String, Curve)>,
    governor: Governor,
    demands: Vec<f32>,
    rpm: Vec<u16>,
    write_failures: u32,
}

pub struct Controller {
    hw: Hardware,
    dry_run: bool,
    config_path: String,
    interval: Duration,
    on_exit: f32,
    sensors: BTreeMap<String, SensorState>,
    /// curve name → sensor name
    curve_sensor: BTreeMap<String, String>,
    outputs: Vec<Output>,
    started: Instant,
    last_rpm_poll: Option<Instant>,
    last_log: Option<(Instant, Vec<f32>)>,
    status: Arc<Mutex<Status>>,
}

impl Controller {
    pub fn new(
        cfg: &Config,
        hw: Hardware,
        dry_run: bool,
        config_path: String,
        status: Arc<Mutex<Status>>,
    ) -> Result<Self> {
        let mut c = Self {
            hw,
            dry_run,
            config_path,
            interval: Duration::from_millis(cfg.interval_ms),
            on_exit: cfg.on_exit_percent,
            sensors: BTreeMap::new(),
            curve_sensor: BTreeMap::new(),
            outputs: Vec::new(),
            started: Instant::now(),
            last_rpm_poll: None,
            last_log: None,
            status,
        };
        c.apply_config(cfg)?;
        Ok(c)
    }

    /// Build sensors/curves/outputs from `cfg`. Sensors with an unchanged
    /// source keep their smoothing state; outputs on the same target keep
    /// their current percent, so a reload never makes speeds jump.
    fn apply_config(&mut self, cfg: &Config) -> Result<()> {
        let curves = cfg.parsed_curves()?;
        let mut old_sensors = std::mem::take(&mut self.sensors);
        for (name, s) in &cfg.sensors {
            let state = match old_sensors.remove(name) {
                Some(old) if old.source == s.source => old,
                _ => SensorState::new(&s.source, s.smoothing_s),
            };
            self.sensors.insert(name.clone(), state);
        }
        self.curve_sensor =
            cfg.curves.iter().map(|(n, c)| (n.clone(), c.sensor.clone())).collect();

        let old_outputs = std::mem::take(&mut self.outputs);
        for o in &cfg.outputs {
            let mut governor =
                Governor::new(o.hysteresis_c, o.ramp_up, o.ramp_down, o.min_percent, o.max_percent);
            if let Some(cur) = old_outputs
                .iter()
                .find(|x| x.target == o.target)
                .and_then(|x| x.governor.current())
            {
                governor.force(cur);
            }
            self.outputs.push(Output {
                name: o.name.clone(),
                target: o.target,
                curves: o.curves.iter().map(|c| (c.clone(), curves[c].clone())).collect(),
                governor,
                demands: Vec::new(),
                rpm: Vec::new(),
                write_failures: 0,
            });
        }
        self.interval = Duration::from_millis(cfg.interval_ms);
        self.on_exit = cfg.on_exit_percent;
        Ok(())
    }

    fn tl_ports(&self) -> BTreeSet<u8> {
        self.outputs
            .iter()
            .filter_map(|o| match o.target {
                Target::TlPort { port } => Some(port),
                _ => None,
            })
            .collect()
    }

    pub fn start(&mut self) -> Result<()> {
        if self.dry_run {
            return Ok(());
        }
        for port in self.tl_ports() {
            self.hw.tl.as_ref().unwrap().take_port(port)?;
        }
        if let Some(aio) = &self.hw.aio {
            aio.set_software_cooling(true)?;
        }
        Ok(())
    }

    fn reload(&mut self) -> Result<String> {
        let cfg = Config::load(std::path::Path::new(&self.config_path))?;
        let (needs_tl, needs_aio) = needs(&cfg);
        if (needs_tl && self.hw.tl.is_none()) || (needs_aio && self.hw.aio.is_none()) {
            bail!("new config needs a device that is not open — restart lianctld instead");
        }
        let before = self.tl_ports();
        self.apply_config(&cfg)?;
        let after = self.tl_ports();
        if !self.dry_run {
            let tl = self.hw.tl.as_ref();
            for &port in after.difference(&before) {
                tl.unwrap().take_port(port)?;
            }
            for &port in before.difference(&after) {
                // No longer ours: hand it back to motherboard-PWM follow mode.
                tl.unwrap().release_port(port)?;
            }
        }
        self.last_log = None; // log the new state on the next tick
        let msg = format!(
            "reloaded {}: {} sensors, {} curves, {} outputs",
            self.config_path,
            cfg.sensors.len(),
            cfg.curves.len(),
            cfg.outputs.len()
        );
        info!("{msg}");
        Ok(msg)
    }

    pub fn run(&mut self, stop: &AtomicBool, commands: &Receiver<Command>) -> Result<()> {
        let mut last = Instant::now();
        let mut first = true;
        while !stop.load(Ordering::Relaxed) {
            let now = Instant::now();
            let dt = if first { 0.0 } else { now.duration_since(last).as_secs_f32() };
            last = now;
            self.tick(dt);
            first = false;

            let deadline = now + self.interval;
            while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
                while let Ok(cmd) = commands.try_recv() {
                    match cmd {
                        Command::Reload(reply) => {
                            let _ = reply.send(self.reload().map_err(|e| format!("{e:#}")));
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        info!("stopping");
        Ok(())
    }

    fn tick(&mut self, dt: f32) {
        let aio = self.hw.aio.as_ref();
        for (name, s) in &mut self.sensors {
            match s.sensor.read(aio) {
                Ok(raw) => {
                    s.raw = Some(raw);
                    s.value = Some(s.ema.update(raw, dt));
                    if s.failures >= SENSOR_GRACE_TICKS {
                        info!("sensor {name} back: {raw:.1} °C");
                    }
                    s.failures = 0;
                    s.lost_logged = false;
                }
                Err(e) => {
                    s.failures += 1;
                    if s.failures >= SENSOR_GRACE_TICKS {
                        s.value = None;
                        s.raw = None;
                        s.ema.reset();
                        if !s.lost_logged {
                            warn!(
                                "sensor {name} ({}) lost: {e:#} — its curves go to 100%",
                                s.sensor.describe()
                            );
                            s.lost_logged = true;
                        }
                    }
                }
            }
        }

        let temps: BTreeMap<&str, Option<f32>> =
            self.sensors.iter().map(|(n, s)| (n.as_str(), s.value)).collect();
        let demand = |curve_sensor: &BTreeMap<String, String>, cname: &str, c: &Curve, off: f32| {
            match temps[curve_sensor[cname].as_str()] {
                Some(t) => c.eval(t + off),
                None => 100.0, // failsafe
            }
        };
        for o in &mut self.outputs {
            let cs = &self.curve_sensor;
            o.demands = o.curves.iter().map(|(n, c)| demand(cs, n, c, 0.0)).collect();
            let eval = |off: f32| {
                o.curves.iter().map(|(n, c)| demand(cs, n, c, off)).fold(0.0_f32, f32::max)
            };
            let pct = o.governor.step(eval, dt).round();
            if self.dry_run {
                continue;
            }
            // Resend every tick: the firmware expects a steady stream, like L-Connect.
            match self.hw.write(o.target, pct) {
                Ok(()) => {
                    if o.write_failures > 0 {
                        info!("output {} writing again", o.name);
                    }
                    o.write_failures = 0;
                }
                Err(e) => {
                    o.write_failures += 1;
                    if o.write_failures == 1 || o.write_failures % 60 == 0 {
                        warn!("output {}: write failed ({}x): {e:#}", o.name, o.write_failures);
                    }
                }
            }
        }

        if self.last_rpm_poll.is_none_or(|t| t.elapsed() >= RPM_POLL) {
            self.last_rpm_poll = Some(Instant::now());
            for o in &mut self.outputs {
                o.rpm = self.hw.rpm(o.target);
            }
        }

        self.log_line();
        self.publish();
    }

    /// Info-level line on start, after big moves, and every few minutes.
    fn log_line(&mut self) {
        let pcts: Vec<f32> =
            self.outputs.iter().map(|o| o.governor.current().unwrap_or(0.0)).collect();
        let due = match &self.last_log {
            None => true,
            Some((t, prev)) => {
                t.elapsed() >= HEARTBEAT_LOG
                    || prev.len() != pcts.len()
                    || prev.iter().zip(&pcts).any(|(a, b)| (a - b).abs() >= LOG_DELTA)
            }
        };
        let temps: Vec<String> = self
            .sensors
            .iter()
            .map(|(n, s)| match s.value {
                Some(v) => format!("{n}={v:.1}"),
                None => format!("{n}=?"),
            })
            .collect();
        let outs: Vec<String> =
            self.outputs.iter().zip(&pcts).map(|(o, p)| format!("{}={p:.0}%", o.name)).collect();
        let line = format!("{} | {}", temps.join(" "), outs.join(" "));
        if due || self.dry_run {
            info!("{line}");
            self.last_log = Some((Instant::now(), pcts));
        } else {
            debug!("{line}");
        }
    }

    fn publish(&self) {
        let status = Status {
            version: env!("CARGO_PKG_VERSION").into(),
            uptime_s: self.started.elapsed().as_secs(),
            config: self.config_path.clone(),
            dry_run: self.dry_run,
            sensors: self
                .sensors
                .iter()
                .map(|(n, s)| SensorStatus {
                    name: n.clone(),
                    source: s.sensor.describe(),
                    celsius: s.value,
                    raw: s.raw,
                    lost: s.failures >= SENSOR_GRACE_TICKS,
                })
                .collect(),
            outputs: self
                .outputs
                .iter()
                .map(|o| OutputStatus {
                    name: o.name.clone(),
                    target: o.target,
                    percent: o.governor.current(),
                    curves: o
                        .curves
                        .iter()
                        .zip(&o.demands)
                        .map(|((n, _), d)| CurveDemand {
                            name: n.clone(),
                            sensor: self.curve_sensor[n].clone(),
                            percent: *d,
                        })
                        .collect(),
                    rpm: o.rpm.clone(),
                    write_failures: o.write_failures,
                })
                .collect(),
        };
        *self.status.lock().unwrap() = status;
    }

    pub fn shutdown(&mut self) {
        if self.dry_run {
            return;
        }
        info!("applying on-exit speed {:.0}%", self.on_exit);
        for o in &mut self.outputs {
            let pct = o.governor.force(self.on_exit);
            if let Err(e) = self.hw.write(o.target, pct) {
                warn!("on-exit write for {} failed: {e:#}", o.name);
            }
        }
        if let Some(aio) = &self.hw.aio {
            let _ = aio.set_software_cooling(false);
        }
    }
}
