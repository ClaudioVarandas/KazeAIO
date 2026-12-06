//! lianctld — drives Lian Li fans and pump from temperature curves.

mod sensors;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use clap::Parser;
use lianctl_core::config::{Config, Target, DEFAULT_CONFIG};
use lianctl_core::curve::{Curve, Ema, Governor};
use lianctl_core::{Device, Kind};
use tracing::{debug, error, info, warn};

use sensors::Sensor;

#[derive(Parser)]
#[command(name = "lianctld", version, about = "Lian Li fan/pump curve daemon")]
struct Args {
    /// Config file (default: $XDG_CONFIG_HOME/lianctl/config.toml).
    #[arg(long)]
    config: Option<PathBuf>,
    /// Read sensors and compute speeds, but never write to the hardware.
    #[arg(long)]
    dry_run: bool,
    /// Write the default config if none exists, then exit.
    #[arg(long)]
    init: bool,
    /// Print the default config to stdout and exit.
    #[arg(long)]
    print_default_config: bool,
}

/// Consecutive failed reads before a sensor counts as lost (its curves → 100%).
const SENSOR_GRACE_TICKS: u32 = 3;

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,lianli_devices=warn,lianli_transport=warn".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    if let Err(e) = run(Args::parse()) {
        error!("{e:#}");
        std::process::exit(1);
    }
}

fn run(args: Args) -> Result<()> {
    if args.print_default_config {
        print!("{DEFAULT_CONFIG}");
        return Ok(());
    }
    let path = args.config.clone().unwrap_or_else(Config::default_path);
    if args.init {
        if path.exists() {
            bail!("{} already exists, not overwriting", path.display());
        }
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(&path, DEFAULT_CONFIG)?;
        println!("wrote {}", path.display());
        return Ok(());
    }
    let cfg = Config::load(&path).with_context(|| {
        "no usable config (create one with `lianctld --init`)".to_string()
    })?;
    info!("config {}{}", path.display(), if args.dry_run { " — DRY RUN" } else { "" });

    let stop = install_signal_thread()?;

    let hw = Hardware::open(&cfg, &stop)?;
    let mut ctl = Controller::new(&cfg, hw, args.dry_run)?;
    ctl.start()?;
    let result = ctl.run(&stop);
    ctl.shutdown();
    result
}

/// Block SIGINT/SIGTERM in every thread (driver I/O threads inherit the
/// mask, so a signal can't interrupt a USB read with EINTR) and take them
/// synchronously on one dedicated thread instead. Must run before any
/// device is opened.
fn install_signal_thread() -> Result<Arc<AtomicBool>> {
    // SAFETY: plain libc signal-set manipulation on local storage.
    let set = unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGTERM);
        let rc = libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        if rc != 0 {
            bail!("pthread_sigmask failed: {rc}");
        }
        set
    };
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    std::thread::Builder::new().name("signals".into()).spawn(move || loop {
        let mut sig = 0;
        // SAFETY: `set` is a valid, initialised sigset owned by this closure.
        if unsafe { libc::sigwait(&set, &mut sig) } == 0 {
            info!("received signal {sig}");
            flag.store(true, Ordering::Relaxed);
        }
    })?;
    Ok(stop)
}

// ── Hardware ───────────────────────────────────────────────────────────

struct Hardware {
    aio: Option<Device>,
    tl: Option<Device>,
}

impl Hardware {
    fn open(cfg: &Config, stop: &AtomicBool) -> Result<Self> {
        let needs_tl = cfg.outputs.iter().any(|o| matches!(o.target, Target::TlPort { .. }));
        let needs_aio = cfg.outputs.iter().any(|o| matches!(o.target, Target::AioFan | Target::AioPump))
            || cfg.sensors.values().any(|s| {
                matches!(s.source, lianctl_core::config::SensorSource::AioCoolant)
            });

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
}

// ── Control loop ───────────────────────────────────────────────────────

struct SensorState {
    sensor: Sensor,
    ema: Ema,
    value: Option<f32>,
    failures: u32,
    lost_logged: bool,
}

struct Output {
    name: String,
    target: Target,
    curves: Vec<(String, Curve)>,
    governor: Governor,
    write_failures: u32,
}

struct Controller {
    hw: Hardware,
    dry_run: bool,
    interval: Duration,
    on_exit: f32,
    sensors: BTreeMap<String, SensorState>,
    /// curve name → sensor name
    curve_sensor: BTreeMap<String, String>,
    outputs: Vec<Output>,
    last_rpm_log: Option<Instant>,
}

impl Controller {
    fn new(cfg: &Config, hw: Hardware, dry_run: bool) -> Result<Self> {
        let curves = cfg.parsed_curves()?;
        let sensors = cfg
            .sensors
            .iter()
            .map(|(name, s)| {
                let st = SensorState {
                    sensor: Sensor::new(s.source.clone()),
                    ema: Ema::new(s.smoothing_s),
                    value: None,
                    failures: 0,
                    lost_logged: false,
                };
                (name.clone(), st)
            })
            .collect();
        let outputs = cfg
            .outputs
            .iter()
            .map(|o| Output {
                name: o.name.clone(),
                target: o.target,
                curves: o.curves.iter().map(|c| (c.clone(), curves[c].clone())).collect(),
                governor: Governor::new(
                    o.hysteresis_c,
                    o.ramp_up,
                    o.ramp_down,
                    o.min_percent,
                    o.max_percent,
                ),
                write_failures: 0,
            })
            .collect();
        Ok(Self {
            hw,
            dry_run,
            interval: Duration::from_millis(cfg.interval_ms),
            on_exit: cfg.on_exit_percent,
            sensors,
            curve_sensor: cfg.curves.iter().map(|(n, c)| (n.clone(), c.sensor.clone())).collect(),
            outputs,
            last_rpm_log: None,
        })
    }

    fn start(&mut self) -> Result<()> {
        if self.dry_run {
            return Ok(());
        }
        for o in &self.outputs {
            if let Target::TlPort { port } = o.target {
                self.hw.tl.as_ref().unwrap().take_port(port)?;
            }
        }
        if let Some(aio) = &self.hw.aio {
            aio.set_software_cooling(true)?;
        }
        Ok(())
    }

    fn run(&mut self, stop: &AtomicBool) -> Result<()> {
        let mut last = Instant::now();
        let mut first = true;
        while !stop.load(Ordering::Relaxed) {
            let now = Instant::now();
            let dt = if first { 0.0 } else { now.duration_since(last).as_secs_f32() };
            last = now;
            self.tick(dt, first);
            first = false;

            let deadline = now + self.interval;
            while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        info!("stopping");
        Ok(())
    }

    fn tick(&mut self, dt: f32, first: bool) {
        let aio = self.hw.aio.as_ref();
        for (name, s) in &mut self.sensors {
            match s.sensor.read(aio) {
                Ok(raw) => {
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
                        s.ema.reset();
                        if !s.lost_logged {
                            warn!("sensor {name} ({}) lost: {e:#} — its curves go to 100%",
                                s.sensor.describe());
                            s.lost_logged = true;
                        }
                    }
                }
            }
        }

        let temps: BTreeMap<&str, Option<f32>> =
            self.sensors.iter().map(|(n, s)| (n.as_str(), s.value)).collect();
        let mut summary = Vec::new();
        for o in &mut self.outputs {
            let curve_sensor = &self.curve_sensor;
            let eval = |offset: f32| {
                o.curves
                    .iter()
                    .map(|(cname, curve)| match temps[curve_sensor[cname].as_str()] {
                        Some(t) => curve.eval(t + offset),
                        None => 100.0, // failsafe
                    })
                    .fold(0.0_f32, f32::max)
            };
            let pct = o.governor.step(eval, dt).round();
            summary.push(format!("{}={pct:.0}%", o.name));

            if self.dry_run {
                continue;
            }
            // Resend every tick: the firmware expects a steady stream, like L-Connect.
            let res = match o.target {
                Target::TlPort { port } => self.hw.tl.as_ref().unwrap().set_port_percent(port, pct),
                Target::AioFan => self.hw.aio.as_ref().unwrap().set_aio_fan_percent(pct),
                Target::AioPump => self.hw.aio.as_ref().unwrap().set_pump_percent(pct),
            };
            match res {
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

        let t: Vec<String> = self
            .sensors
            .iter()
            .map(|(n, s)| match s.value {
                Some(v) => format!("{n}={v:.1}"),
                None => format!("{n}=?"),
            })
            .collect();
        let line = format!("{} | {}", t.join(" "), summary.join(" "));
        let rpm_due = self.last_rpm_log.is_none_or(|t| t.elapsed() >= Duration::from_secs(5));
        if first || self.dry_run || rpm_due {
            info!("{line}");
        } else {
            debug!("{line}");
        }
        if rpm_due {
            self.last_rpm_log = Some(Instant::now());
            info!("rpm  | {}", self.rpm_summary());
        }
    }

    fn rpm_summary(&self) -> String {
        let mut parts = Vec::new();
        for o in &self.outputs {
            match o.target {
                Target::TlPort { port } => {
                    let rpms = self.hw.tl.as_ref().unwrap().port_rpms();
                    if let Some((_, r)) = rpms.iter().find(|(p, _)| *p == port) {
                        parts.push(format!("{}={r:?}", o.name));
                    }
                }
                Target::AioFan | Target::AioPump => {
                    if let Some((f, p)) = self.hw.aio.as_ref().unwrap().aio_rpms() {
                        let v = if o.target == Target::AioFan { f } else { p };
                        parts.push(format!("{}={v}", o.name));
                    }
                }
            }
        }
        parts.join(" ")
    }

    fn shutdown(&mut self) {
        if self.dry_run {
            return;
        }
        info!("applying on-exit speed {:.0}%", self.on_exit);
        for o in &mut self.outputs {
            let pct = o.governor.force(self.on_exit);
            let res = match o.target {
                Target::TlPort { port } => self.hw.tl.as_ref().unwrap().set_port_percent(port, pct),
                Target::AioFan => self.hw.aio.as_ref().unwrap().set_aio_fan_percent(pct),
                Target::AioPump => self.hw.aio.as_ref().unwrap().set_pump_percent(pct),
            };
            if let Err(e) = res {
                warn!("on-exit write for {} failed: {e:#}", o.name);
            }
        }
        if let Some(aio) = &self.hw.aio {
            let _ = aio.set_software_cooling(false);
        }
    }
}
