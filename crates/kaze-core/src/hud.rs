//! What the screens print over their image: lines of values, an optional
//! big number at the centre, a ring gauge around the round edge and a clock.
//!
//! Values are "metrics": a sensor name (°C), or an output name followed by
//! `_rpm` or `_pct` (e.g. `pump_rpm`, `radiator_pct`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::config::{Config, ScreenCfg};
use crate::ipc::Status;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HudPos {
    Top,
    Center,
    #[default]
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HudSize {
    Small,
    #[default]
    Medium,
    Large,
}

/// How the ring gauge is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RingMode {
    /// Green / orange / red by the metric's `levels`.
    #[default]
    Levels,
    /// A smooth green → yellow → red along the scale.
    Gradient,
    /// One colour: `accent`, else neon cyan.
    Accent,
}

/// How a screen's overlay looks. Every field is optional in the config.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Hud {
    /// Metric shown in large numbers at the centre.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub big: Option<String>,
    /// Metric drawn as a ring around the edge, green to red.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ring: Option<String>,
    /// Ring scale (defaults depend on the metric).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ring_min: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ring_max: Option<f32>,
    /// Where the lines go when there is no big number.
    pub position: HudPos,
    pub size: HudSize,
    /// Darken behind the text for legibility.
    pub band: bool,
    /// Show the time (HH:MM) at the top.
    pub clock: bool,
    /// Size of the clock (default small).
    pub clock_size: HudSize,
    /// Font family as fontconfig knows it (`fc-list : family`), e.g. "Hack"
    /// or "Noto Sans:bold". Bold is added when no style is given. Unset: the
    /// default bold sans. Must be installed system-wide (/usr/share/fonts).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// Fill colour of the text, "#rrggbb" (default white). `colors` sets
    /// each value's glow and edge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_color: Option<String>,
    /// Fill colour of the labels (LIQ, CPU…); default `text_color`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label_color: Option<String>,
    /// Fill colour of the numbers; default `text_color`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_color: Option<String>,
    /// How the ring is coloured (default: levels).
    pub ring_mode: RingMode,
    /// Warning and critical thresholds per metric, `[warn, crit]`, in the
    /// metric's unit. Defaults: coolant 35/40, cpu 70/85, gpu 70/83, other
    /// temperatures 60/75, percentages 70/90, rpm 70/90 % of the ring scale.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub levels: BTreeMap<String, [f32; 2]>,
    /// The three level colours, ok / warn / crit (default neon green,
    /// orange, laser red).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level_colors: Option<Vec<String>>,
    /// Numbers past their warning level take the level colour. Applies to
    /// temperatures and to metrics with explicit `levels`.
    pub alert_values: bool,
    /// One colour for every value's glow (and the ring in `accent` mode),
    /// "#rrggbb" (default: alternating neon cyan/pink). `colors` and
    /// `ring_color` still win where set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// Fixed ring colour, "#rrggbb"; wins over `ring_mode` when set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ring_color: Option<String>,
    /// Label per metric, replacing LIQ, CPU, PUMP…
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    /// Colour per metric, "#rrggbb".
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub colors: BTreeMap<String, String>,
}

impl Default for Hud {
    fn default() -> Self {
        Self {
            big: None,
            ring: None,
            ring_min: None,
            ring_max: None,
            position: HudPos::Bottom,
            size: HudSize::Medium,
            band: true,
            clock: false,
            clock_size: HudSize::Small,
            font: None,
            accent: None,
            text_color: None,
            label_color: None,
            value_color: None,
            ring_mode: RingMode::Levels,
            levels: BTreeMap::new(),
            level_colors: None,
            alert_values: true,
            ring_color: None,
            labels: BTreeMap::new(),
            colors: BTreeMap::new(),
        }
    }
}

impl Hud {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// What kind of value a metric is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Temp,
    Rpm,
    Pct,
}

/// Split a metric name; None if it names nothing in `cfg`.
pub fn kind(cfg: &Config, name: &str) -> Option<Kind> {
    if cfg.sensors.contains_key(name) {
        return Some(Kind::Temp);
    }
    let has = |o: &str| cfg.outputs.iter().any(|x| x.name == o);
    if let Some(o) = name.strip_suffix("_rpm") {
        return has(o).then_some(Kind::Rpm);
    }
    if let Some(o) = name.strip_suffix("_pct") {
        return has(o).then_some(Kind::Pct);
    }
    None
}

/// The kind as guessed from the name alone (for drawing).
fn kind_of_name(name: &str) -> Kind {
    if name.ends_with("_rpm") {
        Kind::Rpm
    } else if name.ends_with("_pct") {
        Kind::Pct
    } else {
        Kind::Temp
    }
}

/// Every metric's current value, from a daemon status.
pub fn metrics(st: &Status) -> BTreeMap<String, Option<f32>> {
    let mut m: BTreeMap<String, Option<f32>> = st.sensors.iter().map(|s| (s.name.clone(), s.celsius)).collect();
    for o in &st.outputs {
        let rpm: Vec<u16> = o.rpm.iter().copied().filter(|&r| r > 0).collect();
        let avg = (!rpm.is_empty()).then(|| rpm.iter().map(|&r| r as f32).sum::<f32>() / rpm.len() as f32);
        m.insert(format!("{}_rpm", o.name), avg);
        m.insert(format!("{}_pct", o.name), o.percent);
    }
    m
}

/// Short default label for a metric.
pub fn label(name: &str) -> String {
    let base = name.strip_suffix("_rpm").or_else(|| name.strip_suffix("_pct")).unwrap_or(name);
    match base {
        "coolant" => "LIQ".into(),
        "radiator" => "RAD".into(),
        b => b.chars().take(4).collect::<String>().to_uppercase(),
    }
}

/// A value as printed on the screen ("61°", "2130", "44%", "--").
pub fn format(name: &str, v: Option<f32>) -> String {
    match (kind_of_name(name), v) {
        (_, None) => "--".into(),
        (Kind::Temp, Some(v)) => format!("{v:.0}°"),
        (Kind::Rpm, Some(v)) => format!("{:.0}", (v / 10.0).round() * 10.0),
        (Kind::Pct, Some(v)) => format!("{v:.0}%"),
    }
}

/// Default ring scale for a metric.
fn ring_range(name: &str) -> (f32, f32) {
    match (kind_of_name(name), name) {
        (Kind::Temp, "coolant") => (25.0, 45.0),
        (Kind::Temp, _) => (30.0, 90.0),
        (Kind::Pct, _) => (0.0, 100.0),
        (Kind::Rpm, n) if n.starts_with("pump") => (0.0, 3200.0),
        (Kind::Rpm, _) => (0.0, 2000.0),
    }
}

/// One step when adjusting a metric's levels.
pub fn level_step(name: &str) -> f32 {
    match kind_of_name(name) {
        Kind::Temp => 1.0,
        Kind::Pct => 5.0,
        Kind::Rpm => 100.0,
    }
}

/// A metric's `[warn, crit]`: configured, or the default.
pub fn levels_of(h: &Hud, name: &str) -> [f32; 2] {
    h.levels.get(name).copied().unwrap_or_else(|| default_levels(name))
}

/// Default `[warn, crit]` for a metric.
pub fn default_levels(name: &str) -> [f32; 2] {
    match (kind_of_name(name), name) {
        (Kind::Temp, "coolant") => [35.0, 40.0],
        (Kind::Temp, "cpu") => [70.0, 85.0],
        (Kind::Temp, "gpu") => [70.0, 83.0],
        (Kind::Temp, _) => [60.0, 75.0],
        (Kind::Pct, _) => [70.0, 90.0],
        (Kind::Rpm, n) => {
            let (lo, hi) = ring_range(n);
            [lo + (hi - lo) * 0.7, lo + (hi - lo) * 0.9]
        }
    }
}

/// Neon green, orange, laser red.
pub const LEVEL_COLORS: [[u8; 3]; 3] = [[0x39, 0xff, 0x14], [0xff, 0x8a, 0x00], [0xff, 0x07, 0x3a]];

const NEON: [[u8; 3]; 2] = [[0, 240, 255], [255, 40, 200]];

fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let s = s.strip_prefix('#')?;
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// Cyberpunk neon palette offered in the app, "#rrggbb".
pub const NEON_PALETTE: [&str; 22] = [
    "#00f0ff", "#00b3ff", "#2979ff", "#4d4dff", "#7b2fff", "#a855f7", "#d400ff", "#ff00e6", "#ff28c8", "#ff3c8e",
    "#ff073a", "#ff3b3b", "#ff5e00", "#ff8a00", "#ffb300", "#ffd400", "#e4ff1a", "#39ff14", "#3dff8a", "#00ffc6",
    "#c9fbff", "#ffffff",
];

/// "#rrggbb" from three bytes.
pub fn to_hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// A typed colour made canonical: "00F0FF" or "#00f0ff" → "#00f0ff".
pub fn normalize_color(s: &str) -> Option<String> {
    let t = s.trim();
    let t = t.strip_prefix('#').unwrap_or(t);
    parse_hex(&format!("#{t}")).map(to_hex)
}

/// Up to `n` vivid hues found in an image, brightened to neon: the most
/// present saturated colours, each from a different part of the colour wheel.
pub fn vivid_colors(img: &image::RgbImage, n: usize) -> Vec<String> {
    const BINS: usize = 24;
    let small = image::imageops::thumbnail(img, 64, 64);
    // Per hue bin: weight, and weighted sums of hue (as a vector) and saturation.
    let mut w = [0f32; BINS];
    let mut hx = [0f32; BINS];
    let mut hy = [0f32; BINS];
    let mut sat = [0f32; BINS];
    let mut total = 0f32;
    for p in small.pixels() {
        let [r, g, b] = p.0.map(|c| c as f32 / 255.0);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let (v, d) = (max, max - min);
        let s = if max > 0.0 { d / max } else { 0.0 };
        if s < 0.45 || v < 0.35 {
            continue;
        }
        let h = if max == r {
            ((g - b) / d).rem_euclid(6.0)
        } else if max == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        } * 60.0;
        let wt = s * v * v;
        let i = (h / 360.0 * BINS as f32) as usize % BINS;
        w[i] += wt;
        hx[i] += wt * h.to_radians().cos();
        hy[i] += wt * h.to_radians().sin();
        sat[i] += wt * s;
        total += wt;
    }
    let mut order: Vec<usize> = (0..BINS).filter(|&i| w[i] > total * 0.02).collect();
    order.sort_by(|a, b| w[*b].total_cmp(&w[*a]));
    let mut picked: Vec<usize> = Vec::new();
    for i in order {
        let near = picked.iter().any(|&j| {
            let d = (i as i32 - j as i32).rem_euclid(BINS as i32);
            d.min(BINS as i32 - d) <= 1
        });
        if !near {
            picked.push(i);
        }
        if picked.len() == n {
            break;
        }
    }
    picked
        .into_iter()
        .map(|i| {
            let h = hy[i].atan2(hx[i]).to_degrees().rem_euclid(360.0);
            let s = (sat[i] / w[i] * 1.1).clamp(0.7, 1.0);
            to_hex(hsv(h, s, 1.0))
        })
        .collect()
}

fn hsv(h: f32, s: f32, v: f32) -> [u8; 3] {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    [r, g, b].map(|t| ((t + m) * 255.0).round() as u8)
}

pub fn valid_color(s: &str) -> bool {
    parse_hex(s).is_some()
}

/// Green → yellow → red along 0..=1.
fn heat(f: f32) -> [u8; 3] {
    let f = f.clamp(0.0, 1.0);
    let (a, b, t) = if f < 0.5 {
        ([60.0, 220.0, 120.0], [250.0, 200.0, 40.0], f * 2.0)
    } else {
        ([250.0, 200.0, 40.0], [255.0, 60.0, 70.0], (f - 0.5) * 2.0)
    };
    [0, 1, 2].map(|i| (a[i] + (b[i] - a[i]) * t) as u8)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub label: String,
    pub value: String,
    /// Glow and edge colour.
    pub color: [u8; 3],
    /// Fill colours of the label and of the number.
    pub label_fill: [u8; 3],
    pub value_fill: [u8; 3],
    /// Glow of the number: the level colour past a warning, else `color`.
    pub value_glow: [u8; 3],
}

/// The ring gauge, ready to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct Ring {
    /// Filled part, in percent of the arc.
    pub fill: u8,
    pub color: [u8; 3],
    /// Where warn and crit sit on the arc (percent), and the three level
    /// colours to tint the track with. None: a plain track.
    pub zones: Option<([u8; 2], [[u8; 3]; 3])>,
}

/// A screen's overlay, ready to draw. Compare two to know if a redraw is due.
#[derive(Debug, Clone, PartialEq)]
pub struct Overlay {
    pub lines: Vec<Line>,
    pub big: Option<Line>,
    pub ring: Option<Ring>,
    pub clock: Option<String>,
    pub clock_size: HudSize,
    pub position: HudPos,
    pub size: HudSize,
    pub band: bool,
    /// Font family (None: the default).
    pub font: Option<String>,
    /// Fill and glow colours of the clock.
    pub clock_fill: [u8; 3],
    pub clock_glow: [u8; 3],
}

impl Default for Overlay {
    fn default() -> Self {
        Self {
            lines: Vec::new(),
            big: None,
            ring: None,
            clock: None,
            clock_size: HudSize::Small,
            position: HudPos::default(),
            size: HudSize::default(),
            band: true,
            font: None,
            clock_fill: WHITE,
            clock_glow: [235, 235, 245],
        }
    }
}

impl Overlay {
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.big.is_none() && self.ring.is_none() && self.clock.is_none()
    }

    /// Plain lines with the classic look (used by `kaze preview`).
    pub fn lines(lines: &[(String, String)]) -> Self {
        Self {
            lines: lines
                .iter()
                .enumerate()
                .map(|(i, (l, v))| Line {
                    label: l.clone(),
                    value: v.clone(),
                    color: NEON[i % 2],
                    label_fill: WHITE,
                    value_fill: WHITE,
                    value_glow: NEON[i % 2],
                })
                .collect(),
            band: true,
            ..Default::default()
        }
    }
}

const WHITE: [u8; 3] = [255, 255, 255];

/// 0 ok, 1 warn, 2 crit.
fn level(v: f32, [warn, crit]: [f32; 2]) -> usize {
    if v >= crit {
        2
    } else if v >= warn {
        1
    } else {
        0
    }
}

/// Build a screen's overlay from current values. `clock` is "HH:MM".
pub fn build(cfg: &ScreenCfg, values: &BTreeMap<String, Option<f32>>, clock: &str) -> Overlay {
    let h = &cfg.hud;
    let val = |n: &str| values.get(n).copied().flatten();
    let hex = |c: &Option<String>| c.as_deref().and_then(parse_hex);
    let accent = hex(&h.accent);
    let text = hex(&h.text_color).unwrap_or(WHITE);
    let label_fill = hex(&h.label_color).unwrap_or(text);
    let value_fill = hex(&h.value_color).unwrap_or(text);
    let lc = match &h.level_colors {
        Some(v) if v.len() == 3 => {
            let p: Vec<[u8; 3]> = v.iter().filter_map(|c| parse_hex(c)).collect();
            if p.len() == 3 { [p[0], p[1], p[2]] } else { LEVEL_COLORS }
        }
        _ => LEVEL_COLORS,
    };
    let levels_of = |n: &str| levels_of(h, n);
    let line = |n: &str, i: usize| {
        let alert = h.alert_values && (h.levels.contains_key(n) || kind_of_name(n) == Kind::Temp);
        let lvl = val(n).filter(|_| alert).map_or(0, |v| level(v, levels_of(n)));
        let color = h.colors.get(n).and_then(|c| parse_hex(c)).or(accent).unwrap_or(NEON[i % 2]);
        Line {
            label: h.labels.get(n).cloned().unwrap_or_else(|| label(n)),
            value: format(n, val(n)),
            color,
            label_fill,
            value_fill: if lvl > 0 { lc[lvl] } else { value_fill },
            value_glow: if lvl > 0 { lc[lvl] } else { color },
        }
    };
    let ring = h.ring.as_deref().map(|n| {
        let (lo0, hi0) = ring_range(n);
        let (lo, hi) = (h.ring_min.unwrap_or(lo0), h.ring_max.unwrap_or(hi0));
        let frac = |v: f32| ((v - lo) / (hi - lo).max(0.001)).clamp(0.0, 1.0);
        let f = val(n).map_or(0.0, frac);
        let pct = |f: f32| (f * 100.0).round() as u8;
        let fixed = hex(&h.ring_color);
        let (color, zones) = match h.ring_mode {
            _ if fixed.is_some() => (fixed.unwrap(), None),
            RingMode::Levels => {
                let lv = levels_of(n);
                let c = val(n).map_or(lc[0], |v| lc[level(v, lv)]);
                (c, Some(([pct(frac(lv[0])), pct(frac(lv[1]))], lc)))
            }
            RingMode::Gradient => (heat(f), None),
            RingMode::Accent => (accent.unwrap_or(NEON[0]), None),
        };
        Ring { fill: pct(f), color, zones }
    });
    Overlay {
        lines: cfg.overlay.iter().enumerate().map(|(i, n)| line(n, i)).collect(),
        big: h.big.as_deref().map(|n| line(n, 0)),
        ring,
        clock: h.clock.then(|| clock.to_string()),
        clock_size: h.clock_size,
        position: h.position,
        size: h.size,
        band: h.band,
        font: h.font.clone(),
        // The clock reads like a number: number colour, chosen glow.
        clock_fill: value_fill,
        clock_glow: accent.unwrap_or(NEON[0]),
    }
}

/// Local time as "HH:MM".
pub fn local_hm() -> String {
    // SAFETY: localtime_r writes into the tm we own.
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return "--:--".into();
        }
        format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_values() {
        assert_eq!(label("coolant"), "LIQ");
        assert_eq!(label("pump_rpm"), "PUMP");
        assert_eq!(label("radiator_pct"), "RAD");
        assert_eq!(format("cpu", Some(61.4)), "61°");
        assert_eq!(format("pump_rpm", Some(2134.0)), "2130");
        assert_eq!(format("pump_pct", Some(44.2)), "44%");
        assert_eq!(format("gpu", None), "--");
    }

    #[test]
    fn ring_fills_by_range() {
        let mut cfg: ScreenCfg = toml::from_str(
            r##"target = { kind = "aio_lcd" }
images = "/x"
overlay = ["cpu"]
hud = { big = "coolant", ring = "coolant", clock = true, colors = { cpu = "#ff0000" } }"##,
        )
        .unwrap();
        let v: BTreeMap<String, Option<f32>> =
            [("coolant".to_string(), Some(35.0)), ("cpu".to_string(), Some(50.0))].into();
        let o = build(&cfg, &v, "12:34");
        let r = o.ring.clone().unwrap();
        assert_eq!(r.fill, 50);
        // 35° is coolant's warning level: orange ring and number.
        assert_eq!(r.color, LEVEL_COLORS[1]);
        assert_eq!(r.zones.unwrap().0, [50, 75]);
        assert_eq!(o.big.as_ref().unwrap().value_fill, LEVEL_COLORS[1]);
        assert_eq!(o.lines[0].value_fill, [255, 255, 255]);
        assert_eq!(o.big.as_ref().unwrap().value, "35°");
        assert_eq!(o.lines[0].color, [255, 0, 0]);
        assert_eq!(o.clock.as_deref(), Some("12:34"));
        assert_eq!((o.clock_fill, o.clock_glow), ([255, 255, 255], NEON[0]));
        cfg.hud.ring_max = Some(35.0);
        assert_eq!(build(&cfg, &v, "").ring.unwrap().fill, 100);
        cfg.hud.ring_mode = RingMode::Gradient;
        cfg.hud.alert_values = false;
        let o = build(&cfg, &v, "");
        assert!(o.ring.unwrap().zones.is_none());
        assert_eq!(o.big.unwrap().value_fill, [255, 255, 255]);
    }

    #[test]
    fn picks_vivid_hues() {
        // Half neon pink, a quarter cyan, the rest dark grey.
        let img = image::RgbImage::from_fn(64, 64, |x, y| {
            image::Rgb(if x < 32 {
                [230, 30, 180]
            } else if y < 32 {
                [20, 200, 230]
            } else {
                [40, 40, 40]
            })
        });
        let c = vivid_colors(&img, 6);
        assert_eq!(c.len(), 2, "{c:?}");
        let [r, g, b] = parse_hex(&c[0]).unwrap();
        assert!(r == 255 && b > 150 && g < 80, "{c:?}");
        let [r, g, b] = parse_hex(&c[1]).unwrap();
        assert!(b == 255 && g > 180 && r < 80, "{c:?}");
        assert_eq!(normalize_color(" 00F0FF ").as_deref(), Some("#00f0ff"));
        assert_eq!(normalize_color("#12345"), None);
    }

    #[test]
    fn label_and_value_colours() {
        let cfg: ScreenCfg = toml::from_str(
            r##"target = { kind = "aio_lcd" }
images = "/x"
overlay = ["cpu", "pump_pct"]
hud = { text_color = "#111111", value_color = "#00f0ff", levels = { pump_pct = [40, 50] }, level_colors = ["#000001", "#000002", "#000003"] }"##,
        )
        .unwrap();
        let v: BTreeMap<String, Option<f32>> =
            [("cpu".to_string(), Some(90.0)), ("pump_pct".to_string(), Some(45.0))].into();
        let o = build(&cfg, &v, "");
        assert_eq!(o.lines[0].label_fill, [0x11, 0x11, 0x11]);
        assert_eq!(o.lines[0].value_fill, [0, 0, 3]);
        assert_eq!(o.lines[1].value_fill, [0, 0, 2]);
    }
}
