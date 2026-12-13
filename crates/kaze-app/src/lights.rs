//! Lights page: the firmware lighting effects of the TL fans, the pump ring
//! and the radiator fans, saved through kazed (which applies them at once).
//! RAM (OpenRGB) and the motherboard strip are not handled here.

use std::cell::RefCell;
use std::collections::HashMap;
use std::thread;

use kaze_core::config::{RgbCfg, RgbScopeCfg, RgbTarget};
use kaze_core::ipc::{self, Request, Response};
use slint::{Color, ComponentHandle, Weak};

use crate::i18n::{tr, trf};
use crate::{model, rgb, AppWindow, Chip, LightZone, Msg};

/// The zones this page edits (whole zone, scope `all`).
const ZONES: [(RgbTarget, &str, &str); 3] = [
    (RgbTarget::AllTl, "Fans", "the 6 TL fans"),
    (RgbTarget::AioPump, "Pump", "pump head ring"),
    (RgbTarget::AioFans, "Radiator", "the 3 radiator fans"),
];

/// Effects every zone has (the AIO firmware knows only these).
const COMMON: [(&str, &str); 7] = [
    ("off", "Off"),
    ("static", "Static"),
    ("breathing", "Breathing"),
    ("runway", "Runway"),
    ("meteor", "Meteor"),
    ("rainbow", "Rainbow"),
    ("rainbow_morph", "Rainbow morph"),
];
/// Extra TL fan effects worth offering (the firmware has more).
const TL_EXTRA: [(&str, &str); 5] = [
    ("color_cycle", "Colour cycle"),
    ("tail_chasing", "Tail chasing"),
    ("wave", "Wave"),
    ("meteor_shower", "Meteor shower"),
    ("ripple", "Ripple"),
];
/// Effects that ignore the colours.
const RAINBOWS: [&str; 3] = ["rainbow", "rainbow_morph", "color_cycle"];
/// Effects without movement (no speed, no direction).
const STILL: [&str; 2] = ["off", "static"];

const PALETTE: [&str; 12] = [
    "#ff0028", "#ff5a00", "#ffb000", "#ffe600", "#3dff5a", "#00e5c8", "#00a8ff", "#2a4dff", "#8a00ff",
    "#d600ff", "#ff3da8", "#ffffff",
];
const SPEEDS: [&str; 5] = ["very slow", "slow", "medium", "fast", "very fast"];
const LEVELS: [&str; 5] = ["20%", "40%", "60%", "80%", "100%"];
const DIRECTIONS: [(&str, &str); 3] =
    [("", "Default"), ("clockwise", "↻ Clockwise"), ("counter_clockwise", "↺ Counter-clockwise")];

type Key = (RgbTarget, RgbScopeCfg);

#[derive(Default)]
struct St {
    saved: Option<Vec<RgbCfg>>,
    edits: HashMap<Key, RgbCfg>,
    zone: usize,
    slot: usize,
    busy: bool,
    message: Msg,
}

thread_local! {
    static ST: RefCell<St> = RefCell::new(St::default());
}

fn key(t: RgbTarget) -> Key {
    (t, RgbScopeCfg::All)
}

fn default_rgb(target: RgbTarget) -> RgbCfg {
    RgbCfg {
        target,
        mode: "static".into(),
        colors: vec!["#ff0028".into()],
        speed: 2,
        brightness: 4,
        scope: RgbScopeCfg::All,
        direction: None,
    }
}

impl St {
    fn saved_entry(&self, t: RgbTarget) -> Option<RgbCfg> {
        self.saved.as_ref()?.iter().find(|r| (r.target, r.scope) == key(t)).cloned()
    }

    fn entry(&self, t: RgbTarget) -> RgbCfg {
        self.edits.get(&key(t)).cloned().or_else(|| self.saved_entry(t)).unwrap_or_else(|| default_rgb(t))
    }

    fn put(&mut self, cfg: RgbCfg) {
        let k = (cfg.target, cfg.scope);
        let saved = self.saved_entry(cfg.target);
        if saved.as_ref() == Some(&cfg) {
            self.edits.remove(&k);
        } else {
            self.edits.insert(k, cfg);
        }
        self.message = Msg::default();
    }

    fn change(&mut self, f: impl FnOnce(&mut RgbCfg)) {
        let mut cfg = self.entry(ZONES[self.zone].0);
        f(&mut cfg);
        self.put(cfg);
    }

    /// Entries this page does not edit (per port, or one ring).
    fn advanced(&self) -> usize {
        self.saved
            .as_ref()
            .map_or(0, |v| v.iter().filter(|r| !ZONES.iter().any(|z| key(z.0) == (r.target, r.scope))).count())
    }
}

fn modes(t: RgbTarget) -> Vec<(&'static str, &'static str)> {
    let mut v = COMMON.to_vec();
    if t == RgbTarget::AllTl {
        v.extend(TL_EXTRA);
    }
    v
}

fn mode_label(mode: &str) -> String {
    COMMON.iter().chain(TL_EXTRA.iter()).find(|(k, _)| *k == mode).map_or(mode.to_string(), |(_, l)| tr(l))
}

pub fn hex(c: &str) -> Color {
    kaze_core::config::parse_color(c).map_or(rgb(0x444444), |[r, g, b]| Color::from_rgb_u8(r, g, b))
}

fn hsv(h: f32) -> Color {
    let x = 1.0 - ((h / 60.0) % 2.0 - 1.0).abs();
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (1.0, x, 0.0),
        1 => (x, 1.0, 0.0),
        2 => (0.0, 1.0, x),
        3 => (0.0, x, 1.0),
        4 => (x, 0.0, 1.0),
        _ => (1.0, 0.0, x),
    };
    Color::from_rgb_f32(r, g, b)
}

/// 16 LED colours approximating the effect, for the ring preview.
fn dots(cfg: &RgbCfg) -> Vec<Color> {
    const N: usize = 16;
    let colors: Vec<Color> = if cfg.colors.is_empty() { vec![rgb(0xffffff)] } else { cfg.colors.iter().map(|c| hex(c)).collect() };
    let dim = rgb(0x26222c);
    (0..N)
        .map(|i| match cfg.mode.as_str() {
            "off" => dim,
            m if RAINBOWS.contains(&m) => hsv(i as f32 * 360.0 / N as f32),
            "static" | "breathing" => colors[i * colors.len() / N],
            "meteor" | "tail_chasing" | "meteor_shower" => {
                // A bright head with a fading tail, once per colour.
                let per = N / colors.len().max(1);
                let pos = i % per;
                let c = colors[(i / per).min(colors.len() - 1)];
                if pos < per / 2 { c.with_alpha(1.0 - pos as f32 / (per / 2) as f32 * 0.85) } else { dim }
            }
            _ => {
                // Runway and friends: blocks of each colour with gaps.
                if i % 4 == 3 { dim } else { colors[(i / 4) % colors.len()] }
            }
        })
        .collect()
}

pub fn init(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_l_pick_zone(move |i| {
        edit(&w, |s| {
            s.zone = (i.max(0) as usize).min(ZONES.len() - 1);
            s.slot = 0;
        })
    });
    let w = ui.as_weak();
    ui.on_l_pick_mode(move |m| {
        edit(&w, |s| {
            s.change(|c| {
                c.mode = m.to_string();
                if STILL.contains(&c.mode.as_str()) || RAINBOWS.contains(&c.mode.as_str()) {
                    c.direction = None;
                }
            })
        })
    });
    let w = ui.as_weak();
    ui.on_l_pick_slot(move |i| edit(&w, |s| s.slot = i.max(0) as usize));
    let w = ui.as_weak();
    ui.on_l_pick_color(move |c| {
        edit(&w, |s| {
            let slot = s.slot;
            s.change(|cfg| {
                if slot < cfg.colors.len() {
                    cfg.colors[slot] = c.to_string();
                } else {
                    cfg.colors.push(c.to_string());
                }
            })
        })
    });
    let w = ui.as_weak();
    ui.on_l_add_slot(move || {
        edit(&w, |s| {
            let n = s.entry(ZONES[s.zone].0).colors.len();
            if n < 4 {
                s.change(|c| c.colors.push(PALETTE[(n * 4) % PALETTE.len()].into()));
                s.slot = n;
            }
        })
    });
    let w = ui.as_weak();
    ui.on_l_remove_slot(move || {
        edit(&w, |s| {
            let slot = s.slot;
            s.change(|c| {
                if c.colors.len() > 1 && slot < c.colors.len() {
                    c.colors.remove(slot);
                }
            });
            s.slot = s.slot.saturating_sub(1);
        })
    });
    let w = ui.as_weak();
    ui.on_l_pick_speed(move |v| edit(&w, |s| s.change(|c| c.speed = v.clamp(0, 4) as u8)));
    let w = ui.as_weak();
    ui.on_l_pick_brightness(move |v| edit(&w, |s| s.change(|c| c.brightness = v.clamp(0, 4) as u8)));
    let w = ui.as_weak();
    ui.on_l_pick_direction(move |d| {
        edit(&w, |s| s.change(|c| c.direction = (!d.is_empty()).then(|| d.to_string())))
    });
    let w = ui.as_weak();
    ui.on_l_copy_to_all(move || {
        edit(&w, |s| {
            let src = s.entry(ZONES[s.zone].0);
            let common = COMMON.iter().any(|(k, _)| *k == src.mode);
            let mut n = 0;
            for &(t, _, _) in &ZONES {
                if t == src.target || (!common && t != RgbTarget::AllTl) {
                    continue;
                }
                let mut c = src.clone();
                c.target = t;
                s.put(c);
                n += 1;
            }
            s.message = if n == 0 {
                Msg::bad(tr("this effect only exists on the TL fans"))
            } else {
                Msg::info(tr("copied to the other zones: not saved yet"))
            };
        })
    });
    let w = ui.as_weak();
    ui.on_l_revert(move || {
        edit(&w, |s| {
            s.edits.clear();
            s.message = Msg::info(tr("changes discarded"));
        })
    });
    let w = ui.as_weak();
    ui.on_l_save(move || {
        let edits: Vec<RgbCfg> = ST.with_borrow_mut(|s| {
            s.busy = true;
            s.edits.values().cloned().collect()
        });
        if let Some(ui) = w.upgrade() {
            refresh(&ui);
        }
        let w = w.clone();
        thread::spawn(move || save(w, edits));
    });
}

fn save(w: Weak<AppWindow>, edits: Vec<RgbCfg>) {
    let mut done = Vec::new();
    let mut error = None;
    for rgb in edits {
        let k = (rgb.target, rgb.scope);
        match ipc::request(&Request::SetRgb { rgb }) {
            Ok(Response::Ok { .. }) => done.push(k),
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
            for k in &done {
                s.edits.remove(k);
            }
            if saved.is_some() {
                s.saved = saved;
            }
            s.message = match error {
                Some(m) => Msg::bad(trf("not saved: {}", &[&m])),
                None => Msg::ok(tr("saved and applied")),
            };
        });
        refresh(&ui);
    });
}

pub fn fetch() -> Result<Vec<RgbCfg>, String> {
    match ipc::request(&Request::Rgb) {
        Ok(Response::Rgb { rgb }) => Ok(rgb),
        Ok(Response::Error { message }) => Err(message),
        Ok(_) => Err(tr("unexpected reply from kazed")),
        Err(e) => Err(format!("{e:#}")),
    }
}

pub fn set_saved(ui: &AppWindow, rgb: Vec<RgbCfg>) {
    ST.with_borrow_mut(|s| s.saved = Some(rgb));
    refresh(ui);
}

fn edit(w: &Weak<AppWindow>, f: impl FnOnce(&mut St)) {
    ST.with_borrow_mut(f);
    if let Some(ui) = w.upgrade() {
        refresh(&ui);
    }
}

fn chips<'a>(items: impl Iterator<Item = (String, &'a str, bool)>) -> slint::ModelRc<Chip> {
    model(items.map(|(k, l, on)| Chip { key: k.into(), label: tr(l).into(), on }))
}

pub fn refresh(ui: &AppWindow) {
    ST.with_borrow_mut(|s| {
        ui.set_l_loaded(s.saved.is_some());
        ui.set_l_message(s.message.text.clone().into());
        ui.set_l_message_kind(s.message.kind);
        ui.set_l_busy(s.busy);
        ui.set_l_dirty_count(s.edits.len() as i32);
        if s.saved.is_none() {
            return;
        }
        let advanced = s.advanced();
        ui.set_l_note(
            if advanced > 0 {
                trf("+ {} advanced rule(s) in config.toml (per port or per ring), kept as they are", &[&advanced])
            } else {
                String::new()
            }
            .into(),
        );
        ui.set_l_zones(model(ZONES.iter().enumerate().map(|(i, &(t, label, detail))| {
            let c = s.entry(t);
            let speed = if STILL.contains(&c.mode.as_str()) { 0 } else { c.speed as i32 + 1 };
            LightZone {
                label: tr(label).into(),
                detail: tr(detail).into(),
                mode: mode_label(&c.mode).into(),
                dots: model(dots(&c).into_iter()),
                spin: if matches!(c.mode.as_str(), "off" | "static" | "breathing") { 0 } else { speed },
                reverse: c.direction.as_deref() == Some("counter_clockwise"),
                breathe: c.mode == "breathing",
                level: (c.brightness as f32 + 1.0) / 5.0,
                on: i == s.zone,
                dirty: s.edits.contains_key(&key(t)),
            }
        })));

        let (t, _, _) = ZONES[s.zone];
        let c = s.entry(t);
        s.slot = s.slot.min(c.colors.len().saturating_sub(1));
        let m = c.mode.as_str();
        let all = modes(t);
        let (first, rest) = all.split_at(COMMON.len().min(all.len()));
        ui.set_l_modes(chips(first.iter().map(|&(k, l)| (k.to_string(), l, k == m))));
        ui.set_l_modes2(chips(rest.iter().map(|&(k, l)| (k.to_string(), l, k == m))));
        ui.set_l_uses_colors(!RAINBOWS.contains(&m) && m != "off");
        ui.set_l_moves(!STILL.contains(&m));
        ui.set_l_has_direction(!STILL.contains(&m) && !RAINBOWS.contains(&m) && m != "breathing");
        ui.set_l_slots(model(c.colors.iter().map(|x| hex(x))));
        ui.set_l_slot(s.slot as i32);
        let cur = c.colors.get(s.slot).cloned().unwrap_or_default().to_lowercase();
        ui.set_l_palette(model(PALETTE.iter().map(|p| crate::Swatch { key: (*p).into(), color: hex(p), on: *p == cur })));
        ui.set_l_speeds(chips(SPEEDS.iter().enumerate().map(|(i, l)| (i.to_string(), *l, i as u8 == c.speed))));
        ui.set_l_levels(chips(LEVELS.iter().enumerate().map(|(i, l)| (i.to_string(), *l, i as u8 == c.brightness))));
        let d = c.direction.clone().unwrap_or_default();
        ui.set_l_directions(chips(DIRECTIONS.iter().map(|(k, l)| (k.to_string(), *l, *k == d))));
        let common = COMMON.iter().any(|(k, _)| *k == m);
        ui.set_l_copy_text(if common { tr("Use on all zones") } else { String::new() }.into());
    });
}
