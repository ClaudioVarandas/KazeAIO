//! Screens page: per-screen settings (saved through kazed), a live preview
//! drawn with the daemon's own renderer, and the image library (managed
//! directly: the user is in group kaze, the folder is group-writable).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::SystemTime;

use kaze_core::config::{ScreenCfg, ScreenTarget};
use kaze_core::hud::{self, HudPos, HudSize, Overlay, RingMode};
use kaze_core::images::{self, Entry};
use kaze_core::ipc::{self, Request, Response};
use kaze_core::render::{self, Align};
use slint::{ComponentHandle, Image, Rgb8Pixel, SharedPixelBuffer, Weak};

use crate::i18n::{tr, trf};
use crate::{model, output_label, sensor_label, strings, AppWindow, Chip, FanSpot, HudRow, LevelRow, Msg, Swatch, SwatchSet, Thumb};

const ROTATIONS: [(u64, &str); 4] = [(60, "1 min"), (300, "5 min"), (900, "15 min"), (3600, "1 h")];
const THUMB_PX: u32 = 216;
/// Glow / ring colours offered on the Text and Gauge tabs.
const ACCENTS: [&str; 8] = ["#00f0ff", "#ff28c8", "#a855f7", "#ff3b3b", "#ff8a00", "#ffd400", "#3dff8a", "#ffffff"];
/// Label and number fill colours (first: the default, white).
const TEXT_COLORS: [&str; 9] =
    ["#ffffff", "#c9fbff", "#00f0ff", "#ff28c8", "#a855f7", "#ffd400", "#ff8a00", "#3dff8a", "#fff1d6"];

/// Font families kazed can read: installed under /usr/share/fonts (it has
/// no access to home folders), minus symbol fonts and script-specific Noto.
fn fonts() -> &'static [String] {
    static FONTS: OnceLock<Vec<String>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let out = std::process::Command::new("fc-list").args(["-f", "%{family[0]}|%{file}\n"]).output();
        let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        let mut v: Vec<String> = text
            .lines()
            .filter_map(|l| l.split_once('|'))
            .filter(|(_, f)| f.starts_with("/usr/share/fonts/"))
            .map(|(fam, _)| fam.trim().to_string())
            .filter(|f| {
                let l = f.to_lowercase();
                !["emoji", "awesome", "icomoon", "octicons", "math", "symbol", "pomodoro"].iter().any(|x| l.contains(x))
                    && (!f.starts_with("Noto ") || ["Noto Sans", "Noto Serif", "Noto Sans Mono"].contains(&f.as_str()))
            })
            .collect();
        v.sort_by_key(|f| f.to_lowercase());
        v.dedup();
        v
    })
}

type Pixels = SharedPixelBuffer<Rgb8Pixel>;

/// Thumbnails by file name, with the mtime they were made from.
static THUMBS: Mutex<BTreeMap<String, (SystemTime, Pixels)>> = Mutex::new(BTreeMap::new());

#[derive(Clone, PartialEq)]
struct PreviewJob {
    path: PathBuf,
    mtime: Option<SystemTime>,
    side: u32,
    hud: Overlay,
}

/// What is selected in the case view.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum Sel {
    #[default]
    Aio,
    Fan(u8, u8),
}

/// This PC's fan screens: (port, fan, place, x, y), x/y as fractions of the
/// case drawing (the 3 radiator fans have no screen). Confirmed with
/// `kaze identify`: the "Lateral" column stands at the back, right side.
const FANS: [(u8, u8, &str, f32, f32); 6] = [
    (1, 1, "Rear", 0.15, 0.36),
    (2, 1, "Side", 0.85, 0.27),
    (2, 2, "Side", 0.85, 0.52),
    (2, 3, "Side", 0.85, 0.77),
    (3, 1, "Bottom", 0.36, 0.86),
    (3, 2, "Bottom", 0.58, 0.86),
];
const AIO_SPOT: (f32, f32) = (0.47, 0.47);

#[derive(Default)]
struct St {
    saved: Option<Vec<ScreenCfg>>,
    /// Entries to write, by target.
    edits: HashMap<ScreenTarget, ScreenCfg>,
    /// Saved per-fan entries to delete (the fan goes back to "same as the others").
    removed: HashSet<ScreenTarget>,
    sel: Sel,
    library: Vec<Entry>,
    picked: Option<String>,
    confirm_remove: bool,
    sensors: Vec<(String, Option<f32>)>,
    /// Every value a screen can show (sensors, <output>_rpm, <output>_pct).
    metrics: BTreeMap<String, Option<f32>>,
    busy: bool,
    message: Msg,
    preview_tx: Option<Sender<PreviewJob>>,
    last_job: Option<PreviewJob>,
    preview_caption: String,
}

thread_local! {
    static ST: RefCell<St> = RefCell::new(St::default());
}

fn lib_dir() -> PathBuf {
    images::images_dir()
}

fn default_screen(target: ScreenTarget) -> ScreenCfg {
    ScreenCfg { target, images: lib_dir(), rotate_s: 300, overlay: Vec::new(), hud: Default::default(), brightness: None }
}

impl St {
    fn saved_entry(&self, t: ScreenTarget) -> Option<ScreenCfg> {
        self.saved.as_ref()?.iter().find(|c| c.target == t).cloned()
    }

    /// The entry for `t` as it will be after saving (None: no entry).
    fn entry(&self, t: ScreenTarget) -> Option<ScreenCfg> {
        if self.removed.contains(&t) {
            return None;
        }
        self.edits.get(&t).cloned().or_else(|| self.saved_entry(t))
    }

    /// Entry or the default the daemon would use (AIO and all fans).
    fn entry_or_default(&self, t: ScreenTarget) -> ScreenCfg {
        self.entry(t).unwrap_or_else(|| default_screen(t))
    }

    fn own(&self, port: u8, fan: u8) -> bool {
        self.entry(ScreenTarget::FanLcd { port, fan }).is_some()
    }

    /// The entry the controls edit for the selection.
    fn edit_target(&self) -> ScreenTarget {
        match self.sel {
            Sel::Aio => ScreenTarget::AioLcd,
            Sel::Fan(port, fan) if self.own(port, fan) => ScreenTarget::FanLcd { port, fan },
            Sel::Fan(..) => ScreenTarget::AllFanLcds,
        }
    }

    fn current(&self) -> ScreenCfg {
        self.entry_or_default(self.edit_target())
    }

    /// Record `cfg` for its target, or drop the edit when it equals the saved entry.
    fn put(&mut self, cfg: ScreenCfg) {
        let t = cfg.target;
        self.removed.remove(&t);
        let saved = self.saved_entry(t).unwrap_or_else(|| default_screen(t));
        if cfg == saved {
            self.edits.remove(&t);
        } else {
            self.edits.insert(t, cfg);
        }
        self.message = Msg::default();
    }

    /// Speeds offered as chips (more can be set in config.toml).
    fn speed_keys(&self) -> Vec<String> {
        ["pump_rpm", "pump_pct", "radiator_rpm"]
            .into_iter()
            .filter(|k| self.metrics.contains_key(*k))
            .map(String::from)
            .collect()
    }

    fn metric_label(n: &str) -> String {
        if let Some(o) = n.strip_suffix("_rpm") {
            format!("{} rpm", output_label(o))
        } else if let Some(o) = n.strip_suffix("_pct") {
            format!("{} %", output_label(o))
        } else {
            sensor_label(n)
        }
    }

    /// The overlay settings as rows of chips.
    fn hud_rows(&self, cfg: &ScreenCfg) -> Vec<HudRow> {
        let h = &cfg.hud;
        let chip = |key: &str, label: String, on: bool| Chip { key: key.into(), label: label.into(), on };
        let row = |key: &str, label: String, chips: Vec<Chip>| HudRow {
            key: key.into(),
            label: label.into(),
            chips: model(chips.into_iter()),
        };
        let gauge = h.big.is_some();
        let mut rows = vec![row(
            "layout",
            tr("Layout"),
            vec![
                chip("lines", tr("Lines"), !gauge),
                chip("gauge", tr("Gauge"), gauge),
            ],
        )];
        if gauge {
            let mut chips = vec![chip("off", tr("No"), !h.clock)];
            chips.extend(
                [(HudSize::Small, "small", tr("S")), (HudSize::Medium, "medium", tr("M")), (HudSize::Large, "large", tr("L"))]
                    .into_iter()
                    .map(|(z, k, l)| chip(k, l, h.clock && h.clock_size == z)),
            );
            rows.push(row("clocksize", tr("Clock"), chips));
        }
        if gauge {
            rows.push(row(
                "main",
                tr("Big + ring"),
                self.sensors.iter().map(|(n, _)| chip(n, sensor_label(n), h.big.as_ref() == Some(n))).collect(),
            ));
        } else {
            rows.push(row(
                "position",
                tr("Position"),
                [(HudPos::Top, "top", tr("Top")), (HudPos::Center, "center", tr("Centre")), (HudPos::Bottom, "bottom", tr("Bottom"))]
                    .into_iter()
                    .map(|(p, k, l)| chip(k, l, h.position == p))
                    .collect(),
            ));
        }
        let shown = |n: &String| cfg.overlay.contains(n);
        rows.push(row(
            "values",
            tr("Temperatures"),
            self.sensors.iter().map(|(n, _)| chip(n, sensor_label(n), shown(n))).collect(),
        ));
        let speeds = self.speed_keys();
        if !speeds.is_empty() {
            rows.push(row("values", tr("Speeds"), speeds.iter().map(|n| chip(n, Self::metric_label(n), shown(n))).collect()));
        }
        rows
    }

    /// Style tab: size and backdrop as chips (font and colours are set apart).
    fn style_rows(&self, cfg: &ScreenCfg) -> Vec<HudRow> {
        let h = &cfg.hud;
        let chip = |key: &str, label: String, on: bool| Chip { key: key.into(), label: label.into(), on };
        vec![HudRow {
            key: "text".into(),
            label: tr("Size").into(),
            chips: model(
                vec![
                    chip("small", tr("S"), h.size == HudSize::Small),
                    chip("medium", tr("M"), h.size == HudSize::Medium),
                    chip("large", tr("L"), h.size == HudSize::Large),
                    chip("band", tr("Dark backdrop"), h.band),
                ]
                .into_iter(),
            ),
        }]
    }

    /// Gauge tab: ring colouring and whether numbers follow the levels.
    fn gauge_rows(cfg: &ScreenCfg) -> Vec<HudRow> {
        let h = &cfg.hud;
        let chip = |key: &str, label: String, on: bool| Chip { key: key.into(), label: label.into(), on };
        let mode = if h.ring_color.is_some() { RingMode::Accent } else { h.ring_mode };
        let mut rows = Vec::new();
        if h.ring.is_some() {
            rows.push(HudRow {
                key: "ringmode".into(),
                label: tr("Ring").into(),
                chips: model(
                    vec![
                        chip("levels", tr("Levels"), mode == RingMode::Levels),
                        chip("gradient", tr("Gradient"), mode == RingMode::Gradient),
                        chip("accent", tr("One colour"), mode == RingMode::Accent),
                    ]
                    .into_iter(),
                ),
            });
        }
        rows.push(HudRow {
            key: "alert".into(),
            label: tr("Numbers").into(),
            chips: model(std::iter::once(chip("alert", tr("Change colour past the limits"), h.alert_values))),
        });
        rows
    }

    /// Values whose limits are shown: the ring's (in levels mode) and the
    /// temperatures on screen (when numbers change colour).
    fn level_keys(cfg: &ScreenCfg) -> Vec<String> {
        let h = &cfg.hud;
        let mut keys = Vec::new();
        if let Some(r) = &h.ring {
            if (h.ring_mode == RingMode::Levels && h.ring_color.is_none()) || h.alert_values {
                keys.push(r.clone());
            }
        }
        if h.alert_values {
            let temps = h.big.iter().chain(&cfg.overlay).filter(|n| !n.ends_with("_rpm") && !n.ends_with("_pct"));
            for n in temps.chain(h.levels.keys()) {
                if !keys.contains(n) {
                    keys.push(n.clone());
                }
            }
        }
        keys
    }

    fn level_rows(cfg: &ScreenCfg) -> Vec<LevelRow> {
        Self::level_keys(cfg)
            .into_iter()
            .map(|n| {
                let [w, c] = hud::levels_of(&cfg.hud, &n);
                LevelRow {
                    label: Self::metric_label(&n).into(),
                    warn: hud::format(&n, Some(w)).into(),
                    crit: hud::format(&n, Some(c)).into(),
                    key: n.into(),
                }
            })
            .collect()
    }

    fn level_step(&mut self, key: &str, which: usize, dir: i32) {
        self.change(|c| {
            let step = hud::level_step(key);
            let [mut w, mut cr] = hud::levels_of(&c.hud, key);
            if which == 0 {
                w = (w + step * dir as f32).max(0.0);
                if cr <= w {
                    cr = w + step;
                }
            } else {
                cr = (cr + step * dir as f32).max(step);
                if w >= cr {
                    w = cr - step;
                }
            }
            if [w, cr] == hud::default_levels(key) {
                c.hud.levels.remove(key);
            } else {
                c.hud.levels.insert(key.into(), [w, cr]);
            }
        });
    }

    /// Label, number or ring colour picked. Text colour set in the config
    /// is split into the two fills first, so the swatches show what is drawn.
    fn pick_color(&mut self, role: &str, key: &str) {
        let key = if key.is_empty() {
            String::new()
        } else {
            match hud::normalize_color(key) {
                Some(k) => k,
                None => {
                    self.message = Msg::bad(trf("Not a colour: {}. Use #rrggbb.", &[&key]));
                    return;
                }
            }
        };
        let key = key.as_str();
        self.change(|c| {
            let h = &mut c.hud;
            if let Some(t) = h.text_color.take() {
                h.label_color.get_or_insert(t.clone());
                h.value_color.get_or_insert(t);
            }
            let v = (!key.is_empty() && key != TEXT_COLORS[0]).then(|| key.to_string());
            match role {
                "label" => h.label_color = v,
                "value" => h.value_color = v,
                "ring" => h.ring_color = (!key.is_empty()).then(|| key.to_string()),
                "glow" => h.accent = (!key.is_empty()).then(|| key.to_string()),
                _ => {}
            }
        });
    }

    /// Font choices: the default, the system fonts, and the configured one
    /// if it is not among them. Returns the list and the selected index.
    fn font_choices(cfg: &ScreenCfg) -> (Vec<String>, i32) {
        let mut list = vec![tr("Default")];
        list.extend(fonts().iter().cloned());
        let idx = match &cfg.hud.font {
            None => 0,
            Some(f) => match list.iter().skip(1).position(|x| x == f) {
                Some(i) => i as i32 + 1,
                None => {
                    list.push(f.clone());
                    list.len() as i32 - 1
                }
            },
        };
        (list, idx)
    }

    fn hud_pick(&mut self, row: &str, key: &str) {
        let order: Vec<String> = self.sensors.iter().map(|(n, _)| n.clone()).chain(self.speed_keys()).collect();
        let first_sensor = self.sensors.first().map(|(n, _)| n.clone());
        self.change(|c| {
            let h = &mut c.hud;
            match (row, key) {
                ("layout", "lines") => {
                    if let Some(main) = h.big.take() {
                        if !c.overlay.contains(&main) {
                            c.overlay.insert(0, main);
                        }
                    }
                    h.ring = None;
                    h.clock = false;
                }
                ("layout", "gauge") if h.big.is_none() => {
                    let main = c
                        .overlay
                        .iter()
                        .find(|n| !n.ends_with("_rpm") && !n.ends_with("_pct"))
                        .cloned()
                        .or(first_sensor);
                    if let Some(main) = main {
                        c.overlay.retain(|n| *n != main);
                        h.ring = Some(main.clone());
                        h.big = Some(main);
                    }
                }
                ("clocksize", "off") => h.clock = false,
                ("clocksize", k) => {
                    h.clock = true;
                    h.clock_size = match k {
                        "medium" => HudSize::Medium,
                        "large" => HudSize::Large,
                        _ => HudSize::Small,
                    }
                }
                ("main", k) => {
                    c.overlay.retain(|n| n != k);
                    h.big = Some(k.into());
                    h.ring = Some(k.into());
                }
                ("position", k) => {
                    h.position = match k {
                        "top" => HudPos::Top,
                        "center" => HudPos::Center,
                        _ => HudPos::Bottom,
                    }
                }
                ("values", k) => {
                    if let Some(i) = c.overlay.iter().position(|n| n == k) {
                        c.overlay.remove(i);
                    } else {
                        c.overlay.push(k.into());
                        c.overlay.sort_by_key(|n| order.iter().position(|o| o == n).unwrap_or(99));
                    }
                }
                ("ringmode", k) => {
                    h.ring_color = None;
                    h.ring_mode = match k {
                        "gradient" => RingMode::Gradient,
                        "accent" => RingMode::Accent,
                        _ => RingMode::Levels,
                    }
                }
                ("alert", _) => h.alert_values = !h.alert_values,
                ("text", "band") => h.band = !h.band,
                ("text", k) => {
                    h.size = match k {
                        "small" => HudSize::Small,
                        "large" => HudSize::Large,
                        _ => HudSize::Medium,
                    }
                }
                _ => {}
            }
        });
    }

    fn change(&mut self, f: impl FnOnce(&mut ScreenCfg)) {
        let mut cfg = self.current();
        f(&mut cfg);
        self.put(cfg);
    }

    /// "This fan only" (own entry, starting from the shared settings)
    /// or "Same as the others" (no entry).
    fn set_own(&mut self, own: bool) {
        let Sel::Fan(port, fan) = self.sel else { return };
        let t = ScreenTarget::FanLcd { port, fan };
        if own == self.own(port, fan) {
            return;
        }
        if own {
            let mut cfg = self.entry_or_default(ScreenTarget::AllFanLcds);
            cfg.target = t;
            self.removed.remove(&t);
            self.edits.insert(t, cfg.clone());
            if self.saved_entry(t).as_ref() == Some(&cfg) {
                self.edits.remove(&t);
            }
        } else {
            self.edits.remove(&t);
            if self.saved_entry(t).is_some() {
                self.removed.insert(t);
            }
        }
        self.message = Msg::default();
    }

    fn dirty(&self, t: ScreenTarget) -> bool {
        self.edits.contains_key(&t) || self.removed.contains(&t)
    }

    fn single_file(cfg: &ScreenCfg) -> Option<String> {
        (cfg.images != lib_dir() && cfg.images.extension().is_some())
            .then(|| cfg.images.file_name().map(|n| n.to_string_lossy().into_owned()))
            .flatten()
    }

    /// The library image a screen starts with: its single file, or (a
    /// rotation) the one at its offset, as the daemon picks it.
    fn shown(&self, cfg: &ScreenCfg, offset: usize) -> Option<String> {
        if let Some(n) = St::single_file(cfg) {
            return Some(n);
        }
        (!self.library.is_empty()).then(|| self.library[offset % self.library.len()].name.clone())
    }

    /// Fans that follow the shared settings, in the daemon's order.
    fn followers(&self) -> Vec<(u8, u8)> {
        FANS.iter().filter(|f| !self.own(f.0, f.1)).map(|f| (f.0, f.1)).collect()
    }
}

pub fn init(ui: &AppWindow) {
    let (tx, rx) = mpsc::channel();
    ST.with_borrow_mut(|s| s.preview_tx = Some(tx));
    let w = ui.as_weak();
    thread::spawn(move || preview_worker(rx, w));

    let w = ui.as_weak();
    ui.on_s_pick_spot(move |key| {
        edit(&w, |s| {
            s.sel = match key.split_once('-').and_then(|(p, f)| Some((p.parse().ok()?, f.parse().ok()?))) {
                Some((p, f)) => Sel::Fan(p, f),
                None => Sel::Aio,
            };
            s.confirm_remove = false;
        })
    });
    let w = ui.as_weak();
    ui.on_s_set_own(move |own| edit(&w, |s| s.set_own(own)));
    let w = ui.as_weak();
    ui.on_s_identify(move || {
        let w = w.clone();
        thread::spawn(move || {
            let r = match ipc::request(&Request::IdentifyScreens { seconds: 30 }) {
                Ok(Response::Ok { .. }) => {
                    Ok((None, tr("each fan shows its number for 30 s")))
                }
                Ok(Response::Error { message }) => Err(message),
                Ok(_) => Err(tr("unexpected reply from kazed")),
                Err(e) => Err(format!("{e:#}")),
            };
            report(&w, r);
        });
    });
    let w = ui.as_weak();
    ui.on_s_set_single(move |single| {
        edit(&w, |s| {
            let pick = s.picked.clone().or_else(|| s.library.first().map(|e| e.name.clone()));
            s.change(|c| {
                if !single {
                    c.images = lib_dir();
                } else if St::single_file(c).is_none() {
                    if let Some(n) = pick {
                        c.images = lib_dir().join(n);
                    }
                }
            });
            if single && St::single_file(&s.current()).is_none() {
                s.message = Msg::bad(tr("the library is empty: add an image first"));
            }
        })
    });
    let w = ui.as_weak();
    ui.on_s_pick_rotation(move |k| {
        edit(&w, |s| {
            if let Ok(v) = k.parse() {
                s.change(|c| c.rotate_s = v);
            }
        })
    });
    let w = ui.as_weak();
    ui.on_s_hud_pick(move |row, key| edit(&w, |s| s.hud_pick(&row, &key)));
    let w = ui.as_weak();
    ui.on_s_pick_font(move |i| {
        edit(&w, |s| {
            let (list, _) = St::font_choices(&s.current());
            let font = (i > 0).then(|| list.get(i as usize).cloned()).flatten();
            s.change(|c| c.hud.font = font);
        })
    });
    let w = ui.as_weak();
    ui.on_s_pick_accent(move |k| edit(&w, |s| s.pick_color("glow", &k)));
    let w = ui.as_weak();
    ui.on_s_level_step(move |k, i, d| edit(&w, |s| s.level_step(&k, i as usize, d)));
    let w = ui.as_weak();
    ui.on_s_pick_color(move |r, k| {
        edit(&w, |s| s.pick_color(&r, &k))
    });
    let w = ui.as_weak();
    ui.on_s_toggle_brightness(move || {
        edit(&w, |s| s.change(|c| c.brightness = if c.brightness.is_some() { None } else { Some(100) }))
    });
    let w = ui.as_weak();
    ui.on_s_brightness_changed(move |v| edit(&w, |s| s.change(|c| c.brightness = Some(v.round().clamp(0.0, 100.0) as u8))));
    let w = ui.as_weak();
    ui.on_s_pick_thumb(move |n| {
        edit(&w, |s| {
            s.picked = Some(n.to_string());
            s.confirm_remove = false;
            // In single-image mode, picking an image is choosing it.
            if St::single_file(&s.current()).is_some() {
                s.change(|c| c.images = lib_dir().join(n.as_str()));
            }
        })
    });
    let w = ui.as_weak();
    ui.on_s_use_picked(move || {
        edit(&w, |s| {
            if let Some(n) = s.picked.clone() {
                s.change(|c| c.images = lib_dir().join(n));
            }
        })
    });
    let w = ui.as_weak();
    ui.on_s_reframe(move |a| {
        let align = match a.as_str() {
            "left" => Align::Left,
            "right" => Align::Right,
            "top" => Align::Top,
            "bottom" => Align::Bottom,
            _ => Align::Center,
        };
        let Some(name) = ST.with_borrow(|s| s.picked.clone()) else { return };
        library_job(&w, move || images::reframe(&lib_dir(), &name, align).map(|()| (None, tr("reframed"))));
    });
    let w = ui.as_weak();
    ui.on_s_remove_picked(move || {
        let confirmed = ST.with_borrow_mut(|s| {
            let c = s.confirm_remove;
            s.confirm_remove = !c;
            c
        });
        if !confirmed {
            if let Some(ui) = w.upgrade() {
                refresh(&ui);
            }
            return;
        }
        let Some(name) = ST.with_borrow_mut(|s| s.picked.take()) else { return };
        // Screens still pointing at it would go blank: refuse.
        let used = ST.with_borrow(|s| {
            let mut targets = vec![ScreenTarget::AioLcd, ScreenTarget::AllFanLcds];
            targets.extend(FANS.iter().map(|f| ScreenTarget::FanLcd { port: f.0, fan: f.1 }));
            targets.iter().filter_map(|&t| s.entry(t)).any(|c| St::single_file(&c).as_deref() == Some(name.as_str()))
        });
        if used {
            edit(&w, |s| {
                s.picked = Some(name.clone());
                s.message = Msg::bad(trf("{} is chosen on a screen: change it before removing it", &[&name]));
            });
            return;
        }
        library_job(&w, move || images::remove(&lib_dir(), &name).map(|_| (None, trf("{} removed", &[&name]))));
    });
    let w = ui.as_weak();
    ui.on_s_add_images(move || {
        let w = w.clone();
        thread::spawn(move || {
            let files = match pick_files() {
                Ok(f) => f,
                Err(e) => return report(&w, Err(e)),
            };
            if files.is_empty() {
                return;
            }
            let dir = lib_dir();
            let (mut last, mut ok, mut errors) = (None, 0, Vec::new());
            for f in &files {
                match images::add(f, &dir, Align::Center, true) {
                    Ok(p) => {
                        ok += 1;
                        last = p.file_name().map(|n| n.to_string_lossy().into_owned());
                    }
                    Err(e) => errors.push(format!("{e:#}")),
                }
            }
            let msg = if errors.is_empty() {
                Ok((last, trf("{} image(s) added", &[&ok])))
            } else {
                Err(trf("{} added; failed: {}", &[&ok, &errors.join("; ")]))
            };
            rescan(&w, true);
            report(&w, msg);
        });
    });
    let w = ui.as_weak();
    ui.on_s_revert(move || {
        edit(&w, |s| {
            s.edits.clear();
            s.removed.clear();
            s.message = Msg::info(tr("changes discarded"));
        })
    });
    let w = ui.as_weak();
    ui.on_s_save(move || {
        let (edits, removed): (Vec<ScreenCfg>, Vec<ScreenTarget>) = ST.with_borrow_mut(|s| {
            s.busy = true;
            (s.edits.values().cloned().collect(), s.removed.iter().copied().collect())
        });
        if let Some(ui) = w.upgrade() {
            refresh(&ui);
        }
        let w = w.clone();
        thread::spawn(move || save(w, edits, removed));
    });
}

fn save(w: Weak<AppWindow>, edits: Vec<ScreenCfg>, removed: Vec<ScreenTarget>) {
    let mut done = Vec::new();
    let mut error = None;
    let reqs = removed
        .into_iter()
        .map(|target| (target, Request::RemoveScreen { target }))
        .chain(edits.into_iter().map(|screen| (screen.target, Request::SetScreen { screen: Box::new(screen) })));
    for (target, req) in reqs {
        match ipc::request(&req) {
            Ok(Response::Ok { .. }) => done.push(target),
            Ok(Response::Error { message }) => {
                error = Some(message);
                break;
            }
            Ok(_) => {
                error = Some(tr("unexpected reply from kazed"));
                break;
            }
            Err(e) => {
                error = Some(format!("{e:#}"));
                break;
            }
        }
    }
    let saved = fetch().ok();
    let _ = w.upgrade_in_event_loop(move |ui| {
        ST.with_borrow_mut(|s| {
            s.busy = false;
            for t in &done {
                s.edits.remove(t);
                s.removed.remove(t);
            }
            if saved.is_some() {
                s.saved = saved;
            }
            s.message = match error {
                Some(m) => Msg::bad(trf("not saved: {}", &[&m])),
                None => Msg::ok(tr("saved: the screens change within seconds")),
            };
        });
        refresh(&ui);
    });
}

pub fn fetch() -> Result<Vec<ScreenCfg>, String> {
    match ipc::request(&Request::Screens) {
        Ok(Response::Screens { screens }) => Ok(screens),
        Ok(Response::Error { message }) => Err(message),
        Ok(_) => Err(tr("unexpected reply from kazed")),
        Err(e) => Err(format!("{e:#}")),
    }
}

pub fn set_saved(ui: &AppWindow, screens: Vec<ScreenCfg>) {
    ST.with_borrow_mut(|s| s.saved = Some(screens));
    refresh(ui);
}

pub fn set_live(ui: &AppWindow, sensors: Vec<(String, Option<f32>)>, metrics: BTreeMap<String, Option<f32>>) {
    ST.with_borrow_mut(|s| {
        s.sensors = sensors;
        s.metrics = metrics;
    });
    refresh(ui);
}

/// Run a library change off the UI thread, then rescan and report.
fn library_job(w: &Weak<AppWindow>, job: impl FnOnce() -> anyhow::Result<(Option<String>, String)> + Send + 'static) {
    let w = w.clone();
    thread::spawn(move || {
        let r = job().map_err(|e| format!("{e:#}"));
        rescan(&w, true);
        report(&w, r);
    });
}

/// Show a message; `Some(name)` also picks that image.
fn report(w: &Weak<AppWindow>, r: Result<(Option<String>, String), String>) {
    let _ = w.upgrade_in_event_loop(move |ui| {
        ST.with_borrow_mut(|s| {
            s.confirm_remove = false;
            match r {
                Ok((pick, msg)) => {
                    if pick.is_some() {
                        s.picked = pick;
                    }
                    s.message = Msg::ok(msg);
                }
                Err(e) => s.message = Msg::bad(e),
            }
        });
        refresh(&ui);
    });
}

/// Library file names and modification times, to notice changes.
type LibSig = Vec<(String, Option<SystemTime>)>;
static LIB_SIG: Mutex<Option<LibSig>> = Mutex::new(None);

/// Re-list the library if it changed (or `force`), making thumbnails for
/// new or changed files. Safe to call from any thread but the UI's.
pub fn rescan(w: &Weak<AppWindow>, force: bool) {
    let dir = lib_dir();
    let entries = images::list(&dir);
    let sig: Vec<(String, Option<SystemTime>)> = entries.iter().map(|e| (e.name.clone(), mtime(&e.path))).collect();
    {
        let mut last = LIB_SIG.lock().unwrap();
        if !force && last.as_ref() == Some(&sig) {
            return;
        }
        *last = Some(sig.clone());
    }
    for (e, (_, mt)) in entries.iter().zip(&sig) {
        let Some(mt) = *mt else { continue };
        let fresh = THUMBS.lock().unwrap().get(&e.name).is_some_and(|(t, _)| *t == mt);
        if fresh {
            continue;
        }
        if let Ok(img) = image::open(&e.path) {
            let t = img.thumbnail(THUMB_PX, THUMB_PX).to_rgb8();
            let px = Pixels::clone_from_slice(t.as_raw(), t.width(), t.height());
            THUMBS.lock().unwrap().insert(e.name.clone(), (mt, px));
        }
    }
    THUMBS.lock().unwrap().retain(|n, _| entries.iter().any(|e| &e.name == n));
    let _ = w.upgrade_in_event_loop(move |ui| {
        ST.with_borrow_mut(|s| {
            if s.picked.as_ref().is_some_and(|p| !entries.iter().any(|e| &e.name == p)) {
                s.picked = None;
            }
            s.library = entries;
            s.last_job = None; // a file may have changed under the preview
        });
        refresh(&ui);
    });
}

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// KDE's file dialog, or GNOME's.
fn pick_files() -> Result<Vec<PathBuf>, String> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    let filter = format!("{} (*.jpg *.jpeg *.png *.webp *.JPG *.JPEG *.PNG *.WEBP)", tr("Images"));
    let title = tr("Add images");
    let out = std::process::Command::new("kdialog")
        .args(["--title", &title, "--multiple", "--separate-output", "--getopenfilename", &home, &filter])
        .output()
        .or_else(|_| {
            std::process::Command::new("zenity")
                .args([
                    "--file-selection",
                    "--multiple",
                    "--separator=\n",
                    &format!("--title={title}"),
                    &format!("--file-filter={} | *.jpg *.jpeg *.png *.webp *.JPG *.JPEG *.PNG *.WEBP", tr("Images")),
                ])
                .output()
        })
        .map_err(|_| tr("no file dialog found (kdialog or zenity)"))?;
    // Exit code 1: cancelled.
    Ok(String::from_utf8_lossy(&out.stdout).lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect())
}

fn preview_worker(rx: Receiver<PreviewJob>, w: Weak<AppWindow>) {
    static FONT: OnceLock<Option<ab_glyph::FontVec>> = OnceLock::new();
    while let Ok(mut job) = rx.recv() {
        while let Ok(newer) = rx.try_recv() {
            job = newer; // only the latest matters
        }
        let mut vivid = Vec::new();
        let px = render::load_square(&job.path, job.side).ok().map(|mut img| {
            vivid = hud::vivid_colors(&img, 6);
            if let Some(font) = FONT.get_or_init(|| render::load_font().ok()) {
                render::draw_overlay(&mut img, font, &job.hud);
            }
            Pixels::clone_from_slice(img.as_raw(), img.width(), img.height())
        });
        let _ = w.upgrade_in_event_loop(move |ui| {
            ui.set_s_image_colors(swatches(vivid.iter().map(String::as_str), None));
            match px {
                Some(px) => {
                    ui.set_s_preview(Image::from_rgb8(px));
                    ui.set_s_preview_ready(true);
                }
                None => ui.set_s_preview_ready(false),
            }
        });
    }
}

/// Swatches for `colors`, marking `chosen`; a chosen colour that is not
/// among them is added at the end so the row shows what is drawn.
fn swatches<'a>(colors: impl Iterator<Item = &'a str>, chosen: Option<&str>) -> slint::ModelRc<Swatch> {
    let mut list: Vec<Swatch> =
        colors.map(|c| Swatch { key: c.into(), color: crate::lights::hex(c), on: chosen == Some(c) }).collect();
    if let Some(c) = chosen {
        if !list.iter().any(|s| s.on) {
            list.push(Swatch { key: c.into(), color: crate::lights::hex(c), on: true });
        }
    }
    model(list.into_iter())
}

fn edit(w: &Weak<AppWindow>, f: impl FnOnce(&mut St)) {
    ST.with_borrow_mut(f);
    if let Some(ui) = w.upgrade() {
        refresh(&ui);
    }
}

fn sel_label(sel: Sel) -> (String, String) {
    match sel {
        Sel::Aio => (tr("Pump"), tr("AIO screen · 480×480")),
        Sel::Fan(p, f) => {
            let place = FANS.iter().find(|x| x.0 == p && x.1 == f).map_or("", |x| x.2);
            (trf("Fan {}", &[&format!("{p}-{f}")]), format!("{} · 400×400", tr(place)))
        }
    }
}

pub fn refresh(ui: &AppWindow) {
    ST.with_borrow_mut(|s| {
        ui.set_s_loaded(s.saved.is_some());
        ui.set_s_message(s.message.text.clone().into());
        ui.set_s_message_kind(s.message.kind);
        ui.set_s_busy(s.busy);
        ui.set_s_dirty_count((s.edits.len() + s.removed.len()) as i32);
        ui.set_s_confirm_remove(s.confirm_remove);

        let thumbs = THUMBS.lock().unwrap();
        let thumb = |name: &Option<String>| {
            name.as_ref().and_then(|n| thumbs.get(n)).map(|(_, px)| Image::from_rgb8(px.clone()))
        };
        ui.set_s_thumbs(model(s.library.iter().map(|e| Thumb {
            name: e.name.clone().into(),
            image: thumbs.get(&e.name).map(|(_, px)| Image::from_rgb8(px.clone())).unwrap_or_default(),
            has_original: e.original.is_some(),
        })));
        ui.set_s_picked(s.picked.clone().unwrap_or_default().into());
        ui.set_s_picked_has_original(
            s.picked.as_ref().is_some_and(|p| s.library.iter().any(|e| &e.name == p && e.original.is_some())),
        );

        if s.saved.is_none() {
            return;
        }

        // Case view: what each screen starts with, as the daemon picks it.
        let shared = s.entry_or_default(ScreenTarget::AllFanLcds);
        let followers = s.followers();
        let mut spots = Vec::new();
        let aio = s.shown(&s.entry_or_default(ScreenTarget::AioLcd), 0);
        let aio_img = thumb(&aio);
        spots.push(FanSpot {
            key: "aio".into(),
            label: tr("Pump").into(),
            x: AIO_SPOT.0,
            y: AIO_SPOT.1,
            has_image: aio_img.is_some(),
            image: aio_img.unwrap_or_default(),
            own: false,
            dirty: s.dirty(ScreenTarget::AioLcd),
            aio: true,
            on: s.sel == Sel::Aio,
        });
        for &(port, fan, _, x, y) in &FANS {
            let t = ScreenTarget::FanLcd { port, fan };
            let (cfg, offset) = match s.entry(t) {
                Some(c) => (c, 0),
                None => (shared.clone(), followers.iter().position(|&f| f == (port, fan)).unwrap_or(0)),
            };
            let img = thumb(&s.shown(&cfg, offset));
            let own = s.entry(t).is_some();
            spots.push(FanSpot {
                key: format!("{port}-{fan}").into(),
                label: format!("{port}-{fan}").into(),
                x,
                y,
                has_image: img.is_some(),
                image: img.unwrap_or_default(),
                own,
                dirty: s.dirty(t) || (!own && s.dirty(ScreenTarget::AllFanLcds)),
                aio: false,
                on: s.sel == Sel::Fan(port, fan),
            });
        }
        drop(thumbs);
        ui.set_s_spots(model(spots.into_iter()));

        let (title, subtitle) = sel_label(s.sel);
        ui.set_s_title(title.into());
        ui.set_s_subtitle(subtitle.into());
        let is_fan = matches!(s.sel, Sel::Fan(..));
        ui.set_s_is_fan(is_fan);
        let own = matches!(s.sel, Sel::Fan(p, f) if s.own(p, f));
        ui.set_s_own(own);
        ui.set_s_shared_note(
            if is_fan && !own {
                trf("these settings apply to the {} fans set to \"same as the others\"", &[&followers.len()])
            } else {
                String::new()
            }
            .into(),
        );

        let cfg = s.current();
        let single = St::single_file(&cfg);
        ui.set_s_single(single.is_some());
        ui.set_s_single_name(single.clone().unwrap_or_default().into());
        ui.set_s_rotations(model(ROTATIONS.iter().map(|(v, l)| Chip {
            key: v.to_string().into(),
            label: (*l).into(),
            on: cfg.rotate_s == *v,
        })));
        ui.set_s_hud_rows(model(s.hud_rows(&cfg).into_iter()));
        ui.set_s_style_rows(model(s.style_rows(&cfg).into_iter()));
        let (fonts, font_idx) = St::font_choices(&cfg);
        ui.set_s_fonts(strings(fonts.into_iter()));
        ui.set_s_font_index(font_idx);
        let lower = |o: &Option<String>| o.as_deref().map(str::to_lowercase);
        let accent = lower(&cfg.hud.accent);
        ui.set_s_accent_auto(accent.is_none());
        ui.set_s_accents(swatches(ACCENTS.into_iter(), accent.as_deref()));
        ui.set_s_neon(model(
            hud::NEON_PALETTE.chunks(11).map(|row| SwatchSet { items: swatches(row.iter().copied(), None) }),
        ));
        let text = lower(&cfg.hud.text_color);
        let fills = |chosen: Option<String>| {
            let chosen = chosen.or(text.clone()).unwrap_or_else(|| TEXT_COLORS[0].into());
            swatches(TEXT_COLORS.into_iter(), Some(&chosen))
        };
        ui.set_s_label_colors(fills(lower(&cfg.hud.label_color)));
        ui.set_s_value_colors(fills(lower(&cfg.hud.value_color)));
        ui.set_s_gauge_rows(model(St::gauge_rows(&cfg).into_iter()));
        ui.set_s_level_rows(model(St::level_rows(&cfg).into_iter()));
        let ring_color = lower(&cfg.hud.ring_color);
        ui.set_s_ring_auto(ring_color.is_none());
        let accent_mode = cfg.hud.ring.is_some() && (cfg.hud.ring_mode == RingMode::Accent || ring_color.is_some());
        ui.set_s_ring_colors(if accent_mode {
            swatches(ACCENTS.into_iter(), ring_color.as_deref())
        } else {
            model(std::iter::empty())
        });
        ui.set_s_gauge_note(
            if cfg.hud.ring.is_none() { tr("No ring: choose Gauge on the Overlay tab.") } else { String::new() }.into(),
        );
        ui.set_s_set_brightness(cfg.brightness.is_some());
        ui.set_s_brightness(cfg.brightness.unwrap_or(100) as f32);

        // Preview: what the selected screen starts with (or, in rotation,
        // the picked library image), with its temperatures.
        let offset = match s.sel {
            Sel::Fan(p, f) if !own => followers.iter().position(|&x| x == (p, f)).unwrap_or(0),
            _ => 0,
        };
        let shown = match &single {
            Some(n) => Some(n.clone()),
            None => s
                .picked
                .clone()
                .filter(|p| s.library.iter().any(|e| &e.name == p))
                .or_else(|| s.shown(&cfg, offset)),
        };
        let path = shown.as_ref().map(|n| lib_dir().join(n));
        let side = if s.sel == Sel::Aio { 480 } else { 400 };
        let hud = hud::build(&cfg, &s.metrics, &hud::local_hm());
        let caption = match (&shown, &single) {
            (None, _) => tr("the library is empty"),
            (Some(_), Some(_)) => tr("as it shows on the screen"),
            (Some(n), None) => trf("{} · in rotation", &[n]),
        };
        if caption != s.preview_caption {
            s.preview_caption = caption.clone();
            ui.set_s_preview_caption(caption.into());
        }
        match path {
            None => {
                s.last_job = None;
                ui.set_s_preview_ready(false);
            }
            Some(path) => {
                let job = PreviewJob { mtime: mtime(&path), path, side, hud };
                if s.last_job.as_ref() != Some(&job) {
                    s.last_job = Some(job.clone());
                    if let Some(tx) = &s.preview_tx {
                        let _ = tx.send(job);
                    }
                }
            }
        }
    });
}
