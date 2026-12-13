//! Screen thread: images (with optional neon HUD) on the fan LCDs and the
//! AIO screen. Fan LCDs are separate USB devices owned here; the AIO screen
//! shares its device with pump control, so its frames go to the control
//! thread over a channel.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ab_glyph::FontVec;
use anyhow::Result;
use image::RgbImage;
use kaze_core::config::{ScreenCfg, ScreenTarget};
use kaze_core::ipc::Status;
use kaze_core::{render, Device, Kind};
use tracing::{debug, info, warn};

/// AIO screen side; its device lives in the control thread.
const AIO_SIDE: u32 = 480;
/// Resend the current frame this often even if nothing changed, so a screen
/// that reset (USB hiccup) gets its image back. Resume is handled apart
/// (reopen), so this can be slow and keep USB traffic to the fans low.
const RESEND: Duration = Duration::from_secs(300);
/// After resume, give the fan LCDs a moment before reopening them (they come
/// back with the USB reset, before kazed notices the resume); retry while
/// some are still missing.
const RESUME_SETTLE: Duration = Duration::from_millis(500);
const RESUME_RETRY: Duration = Duration::from_secs(2);
const RESUME_TRIES: u32 = 5;
/// Retry opening fan LCDs this often after a failure.
const FAN_RETRY: Duration = Duration::from_secs(60);

/// Work for the control thread, which owns the AIO device.
pub enum AioMsg {
    Jpeg(Vec<u8>),
    Brightness(u8),
}

pub enum ScreenCmd {
    Config(Vec<ScreenCfg>),
    /// Identification cards on the fan screens for a while.
    Identify(Duration),
    /// The system woke up: fan LCDs were power-cycled.
    Resumed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Dest {
    Aio,
    Fan { port: u8, fan: u8 },
}

struct Job {
    dest: Dest,
    cfg: ScreenCfg,
    /// Offset into the image list, so `all_fan_lcds` screens differ.
    offset: usize,
    images: Vec<PathBuf>,
    idx: usize,
    base: Option<RgbImage>,
    switched: Instant,
    sent: Option<Instant>,
    hud: Vec<(String, String)>,
    brightness_applied: bool,
    /// Fan screens: the frame being streamed to it.
    jpeg: Option<Vec<u8>>,
}

/// FNV-1a: a hash that stays the same across builds (std's does not).
fn fnv(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Which image each fan holds as its startup image (hash of the JPEG), so
/// flash is written only when the image changes.
struct Startup {
    path: PathBuf,
    stored: BTreeMap<String, String>,
    /// Failed this run: not retried until the image changes or kazed restarts.
    failed: BTreeMap<String, String>,
}

impl Startup {
    fn load(path: PathBuf) -> Self {
        let stored = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Startup { path, stored, failed: BTreeMap::new() }
    }

    /// Write `jpeg` as the startup image of `dev` unless it already is.
    fn ensure(&mut self, port: u8, fan: u8, dev: &mut Device, jpeg: &[u8]) {
        let key = format!("{port}-{fan}");
        let hash = fnv(jpeg);
        if self.stored.get(&key) == Some(&hash) || self.failed.get(&key) == Some(&hash) {
            return;
        }
        info!("screens: writing startup image to port {port} fan {fan} ({} bytes)", jpeg.len());
        match dev.write_startup_image(jpeg) {
            Ok(()) => {
                self.stored.insert(key, hash);
                let text = serde_json::to_string_pretty(&self.stored).unwrap_or_default();
                let tmp = self.path.with_extension("tmp");
                if let Err(e) = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &self.path)) {
                    warn!("screens: saving {}: {e}", self.path.display());
                }
            }
            Err(e) => {
                warn!("screens: startup image port {port} fan {fan}: {e:#} — not retried");
                self.failed.insert(key, hash);
            }
        }
    }
}

pub fn spawn(
    cfg: Vec<ScreenCfg>,
    startup_path: PathBuf,
    status: Arc<Mutex<Status>>,
    aio_tx: Sender<AioMsg>,
    cmds: Receiver<ScreenCmd>,
    stop: Arc<AtomicBool>,
) -> Result<()> {
    std::thread::Builder::new().name("screens".into()).spawn(move || {
        let mut s = Screens {
            cfg,
            status,
            aio_tx,
            font: render::load_font()
                .map_err(|e| warn!("screens: {e:#} — HUD overlays disabled"))
                .ok(),
            fans: BTreeMap::new(),
            fans_tried: None,
            jobs: Vec::new(),
            identify: None,
            cards: BTreeMap::new(),
            reopen_at: None,
            reopen_tries: 0,
            expected: 0,
            startup: Startup::load(startup_path),
        };
        s.rebuild();
        while !stop.load(Ordering::Relaxed) {
            while let Ok(cmd) = cmds.try_recv() {
                match cmd {
                    ScreenCmd::Config(cfg) => {
                        info!("screens: config reloaded ({} entries)", cfg.len());
                        s.cfg = cfg;
                        s.rebuild();
                    }
                    ScreenCmd::Identify(d) => {
                        info!("screens: identifying fan screens for {} s", d.as_secs());
                        s.identify = Some((Instant::now() + d, false));
                    }
                    ScreenCmd::Resumed => {
                        info!("screens: resume — reopening fan LCDs");
                        s.expected = s.expected.max(s.fans.len());
                        s.fans.clear();
                        s.reopen_at = Some(Instant::now() + RESUME_SETTLE);
                        s.reopen_tries = 0;
                    }
                }
            }
            s.tick();
            for _ in 0..10 {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    })?;
    Ok(())
}

struct Screens {
    cfg: Vec<ScreenCfg>,
    status: Arc<Mutex<Status>>,
    aio_tx: Sender<AioMsg>,
    font: Option<FontVec>,
    /// Open fan LCDs by (port, 1-based fan).
    fans: BTreeMap<(u8, u8), Device>,
    fans_tried: Option<Instant>,
    jobs: Vec<Job>,
    /// Identification running until, and whether its cards were sent.
    identify: Option<(Instant, bool)>,
    /// Identification cards by fan, streamed while identifying.
    cards: BTreeMap<(u8, u8), Vec<u8>>,
    /// Fan LCDs closed after resume; reopen them at this time.
    reopen_at: Option<Instant>,
    reopen_tries: u32,
    /// Most fan LCDs seen open at once, to tell when a reopen is complete.
    expected: usize,
    startup: Startup,
}

impl Screens {
    /// Returns true while identification owns the fan screens.
    fn identifying(&mut self) -> bool {
        let Some((until, shown)) = self.identify else { return false };
        if Instant::now() >= until {
            self.identify = None;
            self.cards.clear();
            for j in &mut self.jobs {
                j.sent = None; // put the images back right away
            }
            return false;
        }
        if !shown {
            if self.fans.is_empty() {
                self.open_fans();
            }
            if let Some(font) = &self.font {
                for (&(port, fan), dev) in &self.fans {
                    let size = dev.lcd_size().unwrap_or((400, 400));
                    match render::identify_card(size, font, port, fan) {
                        Ok(jpeg) => {
                            self.cards.insert((port, fan), jpeg);
                        }
                        Err(e) => warn!("screens: identify card: {e:#}"),
                    }
                }
            }
            self.identify = Some((until, true));
        }
        for (key, jpeg) in &self.cards {
            if let Some(dev) = self.fans.get_mut(key) {
                if let Err(e) = dev.stream_jpeg(jpeg) {
                    debug!("screens: identify port {} fan {}: {e:#}", key.0, key.1);
                }
            }
        }
        true
    }

    fn wants_fans(&self) -> bool {
        self.cfg.iter().any(|c| !matches!(c.target, ScreenTarget::AioLcd))
    }

    fn open_fans(&mut self) {
        self.fans_tried = Some(Instant::now());
        self.fans.clear();
        let mut found = match kaze_core::discover() {
            Ok(d) => d,
            Err(e) => return warn!("screens: discovery failed: {e:#}"),
        };
        kaze_core::identify_fan_lcds(&mut found);
        for info in found.into_iter().filter(|d| d.kind == Kind::FanLcd) {
            let Some((port, index)) = info.chain_slot else { continue };
            match kaze_core::open(info) {
                Ok(dev) => {
                    self.fans.insert((port, index + 1), dev);
                }
                Err(e) => warn!("screens: fan LCD port {port} fan {}: {e:#}", index + 1),
            }
        }
        self.expected = self.expected.max(self.fans.len());
        info!("screens: {} fan LCD(s) open", self.fans.len());
    }

    /// Turn config entries into one job per physical screen.
    fn rebuild(&mut self) {
        if self.wants_fans() && self.fans.is_empty() {
            self.open_fans();
        }
        let mut jobs = Vec::new();
        let explicit: Vec<Dest> = self
            .cfg
            .iter()
            .filter_map(|c| match c.target {
                ScreenTarget::FanLcd { port, fan } => Some(Dest::Fan { port, fan }),
                _ => None,
            })
            .collect();
        for c in &self.cfg {
            let dests: Vec<Dest> = match c.target {
                ScreenTarget::AioLcd => vec![Dest::Aio],
                ScreenTarget::FanLcd { port, fan } => {
                    if !self.fans.contains_key(&(port, fan)) {
                        warn!("screens: no fan LCD at port {port} fan {fan}");
                    }
                    vec![Dest::Fan { port, fan }]
                }
                ScreenTarget::AllFanLcds => self
                    .fans
                    .keys()
                    .map(|&(port, fan)| Dest::Fan { port, fan })
                    .filter(|d| !explicit.contains(d))
                    .collect(),
            };
            for (i, dest) in dests.into_iter().enumerate() {
                jobs.push(Job {
                    dest,
                    cfg: c.clone(),
                    offset: i,
                    images: Vec::new(),
                    idx: 0,
                    base: None,
                    switched: Instant::now(),
                    sent: None,
                    hud: Vec::new(),
                    brightness_applied: false,
                    jpeg: None,
                });
            }
        }
        jobs.sort_by_key(|j| j.dest);
        self.jobs = jobs;
    }

    fn side(&self, dest: Dest) -> u32 {
        match dest {
            Dest::Aio => AIO_SIDE,
            Dest::Fan { port, fan } => {
                self.fans.get(&(port, fan)).and_then(Device::lcd_size).map_or(400, |(w, _)| w)
            }
        }
    }

    fn tick(&mut self) {
        if self.reopen_at.is_some_and(|at| Instant::now() >= at) {
            self.reopen_at = None;
            if self.wants_fans() {
                self.open_fans();
                self.reopen_tries += 1;
                if self.fans.len() < self.expected && self.reopen_tries < RESUME_TRIES {
                    // Some still booting: show what we have, try again soon.
                    self.reopen_at = Some(Instant::now() + RESUME_RETRY);
                }
            }
            self.rebuild(); // fresh jobs: every screen gets its image now
        }
        if self.identifying() {
            return;
        }
        if self.reopen_at.is_some() && self.fans.is_empty() {
            return; // just resumed: wait for the reopen
        }
        if self.wants_fans()
            && self.fans.is_empty()
            && self.fans_tried.is_none_or(|t| t.elapsed() >= FAN_RETRY)
        {
            self.open_fans();
            self.rebuild();
        }
        let temps: BTreeMap<String, Option<f32>> = {
            let st = self.status.lock().unwrap();
            st.sensors.iter().map(|s| (s.name.clone(), s.celsius)).collect()
        };
        let mut fan_failed = false;
        for i in 0..self.jobs.len() {
            let side = self.side(self.jobs[i].dest);
            let job = &mut self.jobs[i];

            // Slideshow: rescan the folder on every switch so new files show up.
            let due = job.base.is_none()
                || (job.images.len() > 1
                    && job.switched.elapsed() >= Duration::from_secs(job.cfg.rotate_s));
            if due {
                job.images = render::list_images(&job.cfg.images);
                if job.images.is_empty() {
                    if job.base.is_none() && job.sent.is_none() {
                        warn!("screens: no images in {}", job.cfg.images.display());
                        job.sent = Some(Instant::now()); // warn once per rebuild
                    }
                    continue;
                }
                if job.base.is_some() {
                    job.idx += 1;
                }
                let n = job.images.len();
                let path = &job.images[(job.idx + job.offset) % n];
                match render::load_square(path, side) {
                    Ok(img) => {
                        debug!("screens: {:?} ← {}", job.dest, path.display());
                        job.base = Some(img);
                    }
                    Err(e) => warn!("screens: {e:#}"),
                }
                job.switched = Instant::now();
                job.sent = None;
            }
            let Some(base) = &job.base else { continue };

            let hud: Vec<(String, String)> = job
                .cfg
                .overlay
                .iter()
                .map(|n| {
                    let v = temps.get(n).copied().flatten();
                    (render::hud_label(n), v.map_or("--".into(), |c| format!("{c:.0}°")))
                })
                .collect();
            let changed = hud != job.hud;
            if !(job.sent.is_none() || changed || job.sent.is_some_and(|t| t.elapsed() >= RESEND)) {
                continue;
            }
            let mut frame = base.clone();
            if let Some(font) = &self.font {
                render::draw_hud(&mut frame, font, &hud);
            }
            let (quality, limit) = match job.dest {
                Dest::Aio => (85, render::AIO_LCD_MAX_BYTES),
                Dest::Fan { .. } => (90, render::FAN_LCD_MAX_BYTES),
            };
            let jpeg = match render::encode_for_screen(&frame, quality, limit) {
                Ok(j) => j,
                Err(e) => {
                    warn!("screens: {e:#}");
                    continue;
                }
            };
            let brightness = (!job.brightness_applied).then_some(job.cfg.brightness).flatten();
            let ok = match job.dest {
                Dest::Aio => {
                    if let Some(b) = brightness {
                        let _ = self.aio_tx.send(AioMsg::Brightness(b));
                    }
                    self.aio_tx.send(AioMsg::Jpeg(jpeg)).is_ok()
                }
                Dest::Fan { port, fan } => match self.fans.get_mut(&(port, fan)) {
                    None => false,
                    Some(dev) => {
                        if let Some(b) = brightness {
                            if let Err(e) = dev.set_lcd_brightness(b) {
                                warn!("screens: brightness port {port} fan {fan}: {e:#}");
                            }
                        }
                        // Startup image = the first image of this fan's
                        // rotation, without HUD, so power-on shows the same.
                        if job.idx == 0 {
                            let still = if hud.is_empty() {
                                Ok(jpeg.clone())
                            } else {
                                render::encode_for_screen(base, quality, limit)
                            };
                            match still {
                                Ok(still) => self.startup.ensure(port, fan, dev, &still),
                                Err(e) => warn!("screens: {e:#}"),
                            }
                        }
                        job.jpeg = Some(jpeg);
                        true
                    }
                },
            };
            if ok {
                job.sent = Some(Instant::now());
                job.hud = hud;
                job.brightness_applied = true;
            }
        }
        // The TL firmware only shows streamed frames (its "show JPEG" path
        // leaves the screen on "No files"); a streamed frame is not known to
        // stay, so send every fan's frame on every tick (~1 s), like video.
        for job in &self.jobs {
            let (Dest::Fan { port, fan }, Some(jpeg)) = (job.dest, &job.jpeg) else { continue };
            let Some(dev) = self.fans.get_mut(&(port, fan)) else { continue };
            if let Err(e) = dev.stream_jpeg(jpeg) {
                warn!("screens: port {port} fan {fan}: {e:#}");
                fan_failed = true;
            }
        }
        if fan_failed {
            // Drop handles; reopened after FAN_RETRY.
            warn!("screens: fan LCD write failed — reopening in {} s", FAN_RETRY.as_secs());
            self.fans.clear();
            self.fans_tried = Some(Instant::now());
        }
    }
}
