//! The control loop: sensors → curves → governors → hardware.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use kaze_core::config::{Config, SensorSource, Target};
use kaze_core::curve::{Curve, Ema, Governor};
use kaze_core::ipc::{CurveDemand, OutputStatus, SensorStatus, Status};
use kaze_core::{Device, Kind};
use tracing::{debug, info, warn};

use crate::ipc::Command;
use crate::screens::{AioMsg, ScreenCmd};
use crate::sensors::Sensor;

/// Consecutive failed reads before a sensor counts as lost (its curves → 100%).
const SENSOR_GRACE_TICKS: u32 = 3;
/// How often RPM is read back from the hardware (for status).
const RPM_POLL: Duration = Duration::from_secs(5);
/// Log a summary line at least this often, even when nothing changes.
const HEARTBEAT_LOG: Duration = Duration::from_secs(600);
/// Log immediately when any output moved this many points since the last log.
const LOG_DELTA: f32 = 5.0;
/// Wall time (CLOCK_BOOTTIME) running ahead of CLOCK_MONOTONIC by more than
/// this between ticks means the machine was suspended.
const SUSPEND_GAP: Duration = Duration::from_secs(5);
/// Consecutive failed ticks on any output before the devices are reopened.
const REOPEN_AFTER_FAILURES: u32 = 5;
/// After resume/reopen, log every tick (with RPM) for this long.
const VERIFY_WINDOW: Duration = Duration::from_secs(30);

/// Time since boot including suspend (Instant/CLOCK_MONOTONIC excludes it).
fn boottime() -> Duration {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: valid out-pointer; CLOCK_BOOTTIME always exists on Linux.
    unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts) };
    Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
}

// ── Hardware ───────────────────────────────────────────────────────────

pub struct Hardware {
    aio: Option<Device>,
    tl: Option<Device>,
}

fn needs(cfg: &Config) -> (bool, bool) {
    use kaze_core::config::RgbTarget;
    let tl = cfg.outputs.iter().any(|o| matches!(o.target, Target::TlPort { .. }))
        || cfg.rgb.iter().any(|r| matches!(r.target, RgbTarget::TlPort { .. } | RgbTarget::AllTl));
    let aio = cfg.outputs.iter().any(|o| matches!(o.target, Target::AioFan | Target::AioPump))
        || cfg.sensors.values().any(|s| s.source == SensorSource::AioCoolant)
        || cfg.rgb.iter().any(|r| matches!(r.target, RgbTarget::AioPump | RgbTarget::AioFans));
    (tl, aio)
}

impl Hardware {
    /// No devices at all (for --offline).
    pub fn offline() -> Self {
        Hardware { aio: None, tl: None }
    }

    pub fn open(cfg: &Config, stop: &AtomicBool) -> Result<Self> {
        let (needs_tl, needs_aio) = needs(cfg);
        Self::open_needed(needs_tl, needs_aio, stop)
    }

    fn open_needed(needs_tl: bool, needs_aio: bool, stop: &AtomicBool) -> Result<Self> {
        let mut hw = Hardware { aio: None, tl: None };
        for info in kaze_core::discover()? {
            let slot = match info.kind {
                Kind::Aio if needs_aio && hw.aio.is_none() => &mut hw.aio,
                Kind::FanController if needs_tl && hw.tl.is_none() => &mut hw.tl,
                _ => continue,
            };
            let name = format!("{} [{}]", info.name, info.usb_path);
            let dev = kaze_core::open(info).with_context(|| format!("opening {name}"))?;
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
        let missing = || anyhow::anyhow!("device not open");
        match target {
            Target::TlPort { port } => self.tl.as_ref().ok_or_else(missing)?.set_port_percent(port, pct),
            Target::AioFan => self.aio.as_ref().ok_or_else(missing)?.set_aio_fan_percent(pct),
            Target::AioPump => self.aio.as_ref().ok_or_else(missing)?.set_pump_percent(pct),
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
    /// Devices the current config needs: (TL controller, AIO).
    needs: (bool, bool),
    verbose_until: Option<Instant>,
    resumes: u32,
    reopens: u32,
    phase: String,
    /// Frames for the AIO screen from the screens thread.
    aio_screen: Option<Receiver<AioMsg>>,
    /// Config updates for the screens thread.
    screen_cmds: Option<std::sync::mpsc::Sender<ScreenCmd>>,
    /// Lighting effects, re-applied whenever devices are (re)claimed.
    rgb: Vec<kaze_core::config::RgbCfg>,
    /// Config as written (profiles are applied on top of it).
    base_cfg: Config,
    profile: Option<String>,
    boost_until: Option<Instant>,
    /// Remembers the picked profile across restarts.
    state_path: std::path::PathBuf,
    /// Sensor history served to the tray/app.
    history: Option<Arc<Mutex<kaze_core::ipc::History>>>,
    last_history: Option<Instant>,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct SavedState {
    #[serde(default)]
    profile: Option<String>,
}

fn load_state(path: &std::path::Path) -> SavedState {
    std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

impl Controller {
    pub fn new(
        cfg: &Config,
        hw: Hardware,
        dry_run: bool,
        config_path: String,
        state_path: std::path::PathBuf,
        status: Arc<Mutex<Status>>,
    ) -> Result<Self> {
        let profile = cfg.pick_profile(load_state(&state_path).profile.as_deref());
        let base_cfg = cfg.clone();
        let cfg = &cfg.with_profile(profile.as_deref())?;
        if let Some(p) = &profile {
            info!("profile: {p}");
        }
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
            needs: needs(cfg),
            verbose_until: None,
            resumes: 0,
            reopens: 0,
            phase: "running".into(),
            aio_screen: None,
            screen_cmds: None,
            rgb: cfg.rgb.clone(),
            base_cfg,
            profile,
            boost_until: None,
            state_path,
            history: None,
            last_history: None,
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
        self.needs = needs(cfg);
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

    /// Claim control: TL ports out of motherboard-PWM mode, AIO in software
    /// cooling mode. Needed at start and again whenever the firmware may
    /// have reset (resume, reopen).
    pub fn start(&mut self) -> Result<()> {
        if self.dry_run {
            return Ok(());
        }
        for port in self.tl_ports() {
            self.hw.tl.as_ref().context("TL controller not open")?.take_port(port)?;
        }
        if let Some(aio) = &self.hw.aio {
            aio.set_software_cooling(true)?;
        }
        self.apply_rgb();
        Ok(())
    }

    /// Send every configured lighting effect. Failures are logged only:
    /// lighting must never get in the way of cooling.
    fn apply_rgb(&self) {
        use kaze_core::config::{RgbScopeCfg, RgbTarget};
        if self.dry_run || self.rgb.is_empty() {
            return;
        }
        // Whole-zone effects first, so top/bottom/inner/outer ones refine them.
        let mut entries: Vec<&kaze_core::config::RgbCfg> = self.rgb.iter().collect();
        entries.sort_by_key(|r| r.scope != RgbScopeCfg::All);
        let (mut ok, mut failed) = (0, 0);
        for r in entries {
            let jobs: Vec<(Option<&kaze_core::Device>, Option<u8>)> = match r.target {
                RgbTarget::TlPort { port } => vec![(self.hw.tl.as_ref(), Some(port))],
                RgbTarget::AllTl => {
                    let Some(tl) = self.hw.tl.as_ref() else {
                        warn!("rgb: TL controller not open");
                        failed += 1;
                        continue;
                    };
                    tl.rgb_tl_ports()
                        .into_iter()
                        .filter(|&p| {
                            !self.rgb.iter().any(|o| {
                                o.target == RgbTarget::TlPort { port: p } && o.scope == r.scope
                            })
                        })
                        .map(|p| (Some(tl), Some(p)))
                        .collect()
                }
                RgbTarget::AioPump | RgbTarget::AioFans => vec![(self.hw.aio.as_ref(), None)],
            };
            for (dev, port) in jobs {
                let res = match dev {
                    None => Err(anyhow::anyhow!("device not open")),
                    Some(d) => d.set_rgb(r, port),
                };
                match res {
                    Ok(()) => ok += 1,
                    Err(e) => {
                        failed += 1;
                        warn!("rgb {:?}{}: {e:#}", r.target, port.map_or(String::new(), |p| format!(" port {p}")));
                    }
                }
            }
        }
        if failed == 0 {
            info!("rgb: {ok} effect(s) applied");
        } else {
            warn!("rgb: {ok} effect(s) applied, {failed} failed");
        }
    }

    fn on_resume(&mut self, slept: Duration, stop: &AtomicBool) {
        self.resumes += 1;
        info!("resume detected (suspended ~{:.0} s) — re-claiming devices", slept.as_secs_f32());
        // Temperatures moved while asleep; don't blend with stale values.
        for s in self.sensors.values_mut() {
            s.ema.reset();
        }
        self.verbose_until = Some(Instant::now() + VERIFY_WINDOW);
        // The fan LCDs lost power too: they need a fresh open + init.
        if let Some(tx) = &self.screen_cmds {
            let _ = tx.send(ScreenCmd::Resumed);
        }
        if let Err(e) = self.start() {
            warn!("re-claim after resume failed: {e:#} — reopening devices");
            self.reopen(stop, true, true);
        }
    }

    /// Drop and reopen the failing devices only (a TL reopen must not cost
    /// the AIO its ~14 s re-init). Retries until it works or we're stopped.
    fn reopen(&mut self, stop: &AtomicBool, tl: bool, aio: bool) {
        self.reopens += 1;
        let tl = tl && self.needs.0;
        let aio = aio && self.needs.1;
        let which = match (tl, aio) {
            (true, true) => "TL controller + AIO",
            (true, false) => "TL controller",
            _ => "AIO",
        };
        warn!("reopening {which} (#{})", self.reopens);
        // Drop handles (and upstream reader threads) of the failing devices.
        if tl {
            self.hw.tl = None;
        }
        if aio {
            self.hw.aio = None;
        }
        self.phase = format!("reopening {which}");
        self.publish();
        let mut delay = Duration::from_secs(1);
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(delay);
            match Hardware::open_needed(tl, aio, stop) {
                Ok(fresh) => {
                    if tl {
                        self.hw.tl = fresh.tl;
                    }
                    if aio {
                        self.hw.aio = fresh.aio;
                    }
                    match self.start() {
                        Ok(()) => {
                            info!("devices reopened and re-claimed");
                            self.phase = "running".into();
                            for o in &mut self.outputs {
                                o.write_failures = 0;
                            }
                            self.verbose_until = Some(Instant::now() + VERIFY_WINDOW);
                            return;
                        }
                        Err(e) => warn!("re-claim after reopen failed: {e:#}"),
                    }
                    if tl {
                        self.hw.tl = None;
                    }
                    if aio {
                        self.hw.aio = None;
                    }
                }
                Err(e) => warn!("reopen failed: {e:#}"),
            }
            delay = (delay * 2).min(Duration::from_secs(15));
        }
    }

    pub fn attach_history(&mut self, history: Arc<Mutex<kaze_core::ipc::History>>) {
        self.history = Some(history);
    }

    fn record_history(&mut self) {
        let step = Duration::from_secs(kaze_core::ipc::History::STEP_S.into());
        let Some(h) = &self.history else { return };
        if self.last_history.is_some_and(|t| t.elapsed() < step) {
            return;
        }
        self.last_history = Some(Instant::now());
        let samples: Vec<(String, Option<f32>)> =
            self.sensors.iter().map(|(n, s)| (n.clone(), s.value)).collect();
        h.lock().unwrap().push(&samples);
    }

    /// Connect the screens thread (not used in dry-run).
    pub fn attach_screens(&mut self, aio: Receiver<AioMsg>, cmds: std::sync::mpsc::Sender<ScreenCmd>) {
        self.aio_screen = Some(aio);
        self.screen_cmds = Some(cmds);
    }

    /// Apply the newest pending AIO frame (older ones are stale) and any brightness.
    fn pump_aio_screen(&mut self) {
        let Some(rx) = &self.aio_screen else { return };
        let mut jpeg = None;
        let mut brightness = None;
        while let Ok(msg) = rx.try_recv() {
            match msg {
                AioMsg::Jpeg(j) => jpeg = Some(j),
                AioMsg::Brightness(b) => brightness = Some(b),
            }
        }
        let Some(aio) = self.hw.aio.as_mut() else { return };
        if let Some(b) = brightness {
            if let Err(e) = aio.set_lcd_brightness(b) {
                warn!("AIO screen brightness: {e:#}");
            }
        }
        if let Some(j) = jpeg {
            if let Err(e) = aio.show_jpeg(&j) {
                warn!("AIO screen: {e:#}");
            }
        }
    }

    fn set_profile(&mut self, name: &str) -> Result<String> {
        if !self.base_cfg.profiles.contains_key(name) {
            let names = self.base_cfg.profile_names();
            if names.is_empty() {
                bail!("no profiles defined in {}", self.config_path);
            }
            bail!("no profile '{name}' (have: {})", names.join(", "));
        }
        let cfg = self.base_cfg.with_profile(Some(name))?;
        self.apply_config(&cfg)?; // outputs keep their speed and ramp to the new curves
        self.profile = Some(name.to_owned());
        self.last_log = None;
        let saved = SavedState { profile: self.profile.clone() };
        if let Err(e) = std::fs::write(&self.state_path, serde_json::to_string(&saved)?) {
            warn!("could not remember the profile in {}: {e}", self.state_path.display());
        }
        info!("profile: {name}");
        self.publish();
        Ok(format!("profile {name}"))
    }

    fn boost(&mut self, seconds: u64) -> Result<String> {
        if seconds == 0 {
            let was = self.boost_until.take().is_some();
            info!("boost cancelled");
            return Ok(if was { "boost cancelled".into() } else { "no boost running".into() });
        }
        anyhow::ensure!(seconds <= 24 * 3600, "boost is limited to 24 h");
        self.boost_until = Some(Instant::now() + Duration::from_secs(seconds));
        info!("boost: every output at 100% for {seconds} s");
        Ok(format!("boost for {}", fmt_secs(seconds)))
    }

    /// Write one curve into the config file (comments kept, previous file
    /// saved as `.bak`, atomic replace) and apply it.
    fn set_curve(&mut self, profile: Option<&str>, curve: &str, points: &[[f32; 2]]) -> Result<String> {
        if let Some(p) = profile {
            anyhow::ensure!(self.base_cfg.profiles.contains_key(p), "no profile '{p}'");
        }
        // Only curve points change: apply them in place (no device, port,
        // screen or RGB changes, so no full reload).
        self.save_config(
            |old| kaze_core::config::edit_curve(old, profile, curve, points),
            |ctl, base| {
                let cfg = base.with_profile(ctl.profile.as_deref())?;
                ctl.apply_config(&cfg)?;
                ctl.base_cfg = base;
                Ok(())
            },
        )?;
        self.last_log = None;
        self.publish();
        let what = format!("curve {curve}{}", profile.map(|p| format!(" ({p})")).unwrap_or_default());
        info!("{what} saved");
        Ok(format!("{what} saved"))
    }

    /// Save one screen's settings. Images must come from the image library.
    fn set_screen(&mut self, screen: &kaze_core::config::ScreenCfg) -> Result<String> {
        let lib = kaze_core::images::images_dir();
        let lib = lib.canonicalize().unwrap_or(lib);
        let img = screen.images.canonicalize().with_context(|| format!("{}", screen.images.display()))?;
        anyhow::ensure!(
            img == lib || img.parent() == Some(lib.as_path()),
            "images must be the library ({}) or one file in it",
            lib.display()
        );
        self.save_config(
            |old| kaze_core::config::edit_screen(old, screen),
            |ctl, base| {
                if let Some(tx) = &ctl.screen_cmds {
                    let _ = tx.send(ScreenCmd::Config(base.screens.clone()));
                }
                ctl.base_cfg = base;
                Ok(())
            },
        )?;
        let what = format!("screen {:?}", screen.target);
        info!("{what} saved");
        Ok("screen saved".into())
    }

    /// Save one lighting effect and send the effects again.
    fn set_rgb(&mut self, rgb: &kaze_core::config::RgbCfg) -> Result<String> {
        self.save_config(
            |old| kaze_core::config::edit_rgb(old, rgb),
            |ctl, base| {
                if base.rgb != ctl.rgb {
                    ctl.rgb = base.rgb.clone();
                    ctl.apply_rgb();
                }
                ctl.base_cfg = base;
                Ok(())
            },
        )?;
        info!("rgb {:?} {:?} saved: {}", rgb.target, rgb.scope, rgb.mode);
        Ok("lighting saved".into())
    }

    /// Delete one screen's entry (a fan goes back to `all_fan_lcds`).
    fn remove_screen(&mut self, target: kaze_core::config::ScreenTarget) -> Result<String> {
        self.save_config(
            |old| kaze_core::config::remove_screen(old, target),
            |ctl, base| {
                if let Some(tx) = &ctl.screen_cmds {
                    let _ = tx.send(ScreenCmd::Config(base.screens.clone()));
                }
                ctl.base_cfg = base;
                Ok(())
            },
        )?;
        info!("screen {target:?} removed");
        Ok("screen removed".into())
    }

    /// Edit the config file (previous one kept as `.bak`, atomic replace),
    /// then apply the new config; the file is restored if applying fails.
    fn save_config(
        &mut self,
        edit: impl FnOnce(&str) -> Result<String>,
        apply: impl FnOnce(&mut Self, Config) -> Result<()>,
    ) -> Result<()> {
        let path = std::path::PathBuf::from(&self.config_path);
        let old = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        let new = edit(&old)?;
        let dir = path.parent().unwrap_or(std::path::Path::new(".")).to_path_buf();
        let name = path.file_name().context("config path has no file name")?.to_string_lossy().into_owned();
        let writable = |e: std::io::Error| {
            anyhow::anyhow!(
                "cannot write in {}: {e} (the package's tmpfiles rule makes it group-writable by kaze; \
                 run 'sudo systemd-tmpfiles --create' after updating)",
                dir.display()
            )
        };
        std::fs::write(dir.join(format!("{name}.bak")), &old).map_err(writable)?;
        let tmp = dir.join(format!(".{name}.tmp"));
        {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o664)
                .open(&tmp)
                .map_err(writable)?;
            f.write_all(new.as_bytes())?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, &path).map_err(writable)?;
        let applied = toml::from_str::<Config>(&new).map_err(anyhow::Error::from).and_then(|base| apply(self, base));
        if let Err(e) = applied {
            let _ = std::fs::write(&path, &old);
            return Err(e.context("applying the change (config file restored)"));
        }
        Ok(())
    }

    fn reload(&mut self) -> Result<String> {
        let base = Config::load(std::path::Path::new(&self.config_path))?;
        let profile = base.pick_profile(self.profile.as_deref());
        let cfg = base.with_profile(profile.as_deref())?;
        let (needs_tl, needs_aio) = needs(&cfg);
        if (needs_tl && self.hw.tl.is_none()) || (needs_aio && self.hw.aio.is_none()) {
            bail!("new config needs a device that is not open — restart kazed instead");
        }
        let before = self.tl_ports();
        self.apply_config(&cfg)?;
        self.base_cfg = base;
        if profile != self.profile {
            info!("profile: {}", profile.as_deref().unwrap_or("(none)"));
        }
        self.profile = profile;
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
        if let Some(tx) = &self.screen_cmds {
            let _ = tx.send(ScreenCmd::Config(cfg.screens.clone()));
        }
        // Re-sending unchanged effects would restart their animations.
        if cfg.rgb != self.rgb {
            self.rgb = cfg.rgb.clone();
            self.apply_rgb();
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
        let mut last_boot = boottime();
        let mut first = true;
        while !stop.load(Ordering::Relaxed) {
            let now = Instant::now();
            let boot = boottime();
            let mono_dt = now.duration_since(last);
            let slept = (boot - last_boot).saturating_sub(mono_dt);
            if !first && slept > SUSPEND_GAP {
                self.on_resume(slept, stop);
            }
            let dt = if first { 0.0 } else { mono_dt.as_secs_f32() };
            last = now;
            last_boot = boot;
            self.tick(dt);
            first = false;

            let failing = |aio: bool| {
                self.outputs.iter().any(|o| {
                    o.write_failures >= REOPEN_AFTER_FAILURES
                        && matches!(o.target, Target::AioFan | Target::AioPump) == aio
                })
            };
            let (tl_bad, aio_bad) = (failing(false), failing(true));
            if !self.dry_run && (tl_bad || aio_bad) {
                self.reopen(stop, tl_bad, aio_bad);
                last = Instant::now();
                last_boot = boottime();
            }

            let deadline = now + self.interval;
            while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
                self.pump_aio_screen();
                while let Ok(cmd) = commands.try_recv() {
                    match cmd {
                        Command::Reload(reply) => {
                            let _ = reply.send(self.reload().map_err(|e| format!("{e:#}")));
                        }
                        Command::Profile(name, reply) => {
                            let _ = reply.send(self.set_profile(&name).map_err(|e| format!("{e:#}")));
                        }
                        Command::Boost(secs, reply) => {
                            let _ = reply.send(self.boost(secs).map_err(|e| format!("{e:#}")));
                        }
                        Command::Curves(reply) => {
                            let _ = reply.send(self.base_cfg.curves_info().map_err(|e| format!("{e:#}")));
                        }
                        Command::Screens(reply) => {
                            let _ = reply.send(Ok(self.base_cfg.screens.clone()));
                        }
                        Command::IdentifyScreens(secs, reply) => {
                            let r = match &self.screen_cmds {
                                None => Err("screens are not running (dry run?)".to_string()),
                                Some(tx) => {
                                    let secs = secs.clamp(3, 120);
                                    tx.send(ScreenCmd::Identify(Duration::from_secs(secs)))
                                        .map(|()| format!("identifying fan screens for {secs} s"))
                                        .map_err(|_| "screens thread is not running".to_string())
                                }
                            };
                            let _ = reply.send(r);
                        }
                        Command::Rgb(reply) => {
                            let _ = reply.send(Ok(self.base_cfg.rgb.clone()));
                        }
                        Command::SetRgb(rgb, reply) => {
                            let _ = reply.send(self.set_rgb(&rgb).map_err(|e| format!("{e:#}")));
                        }
                        Command::RemoveScreen(target, reply) => {
                            let _ = reply.send(self.remove_screen(target).map_err(|e| format!("{e:#}")));
                        }
                        Command::SetScreen(screen, reply) => {
                            let _ = reply.send(self.set_screen(&screen).map_err(|e| format!("{e:#}")));
                        }
                        Command::SetCurve { profile, curve, points, reply } => {
                            let r = self.set_curve(profile.as_deref(), &curve, &points);
                            let _ = reply.send(r.map_err(|e| format!("{e:#}")));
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

        if self.boost_until.is_some_and(|t| Instant::now() >= t) {
            self.boost_until = None;
            info!("boost over — back to the curves");
            self.last_log = None;
        }
        let boosting = self.boost_until.is_some();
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
            let lost = o.curves.iter().any(|(n, _)| temps[cs[n].as_str()].is_none());
            // Boost and lost sensors: 100% at once; afterwards the governor
            // ramps down from there at ramp_down.
            let pct = if lost || boosting { o.governor.failsafe() } else { o.governor.step(eval, dt).round() };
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

        let verifying = self.verbose_until.is_some_and(|t| Instant::now() < t);
        if verifying || self.last_rpm_poll.is_none_or(|t| t.elapsed() >= RPM_POLL) {
            self.last_rpm_poll = Some(Instant::now());
            for o in &mut self.outputs {
                o.rpm = self.hw.rpm(o.target);
            }
        }

        self.log_line(verifying);
        self.record_history();
        self.publish();
    }

    /// Info-level line on start, after big moves, and every few minutes.
    fn log_line(&mut self, verifying: bool) {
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
        let mut line = format!("{} | {}", temps.join(" "), outs.join(" "));
        if verifying {
            let rpm: Vec<String> =
                self.outputs.iter().map(|o| format!("{}={:?}", o.name, o.rpm)).collect();
            line = format!("[verify] {line} | rpm {}", rpm.join(" "));
        }
        if due || self.dry_run || verifying {
            info!("{line}");
            self.last_log = Some((Instant::now(), pcts));
        } else {
            debug!("{line}");
        }
    }

    fn publish(&self) {
        let status = Status {
            version: env!("CARGO_PKG_VERSION").into(),
            phase: self.phase.clone(),
            uptime_s: self.started.elapsed().as_secs(),
            config: self.config_path.clone(),
            dry_run: self.dry_run,
            resumes: self.resumes,
            reopens: self.reopens,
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
            profile: self.profile.clone(),
            profiles: self.base_cfg.profile_names(),
            boost_left_s: self
                .boost_until
                .map(|t| t.saturating_duration_since(Instant::now()).as_secs()),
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

fn fmt_secs(s: u64) -> String {
    match s {
        s if s % 3600 == 0 => format!("{} h", s / 3600),
        s if s % 60 == 0 => format!("{} min", s / 60),
        s => format!("{s} s"),
    }
}
