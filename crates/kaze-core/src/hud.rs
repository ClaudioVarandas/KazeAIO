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
    /// Font family as fontconfig knows it (`fc-list : family`), e.g. "Hack"
    /// or "Noto Sans:bold". Bold is added when no style is given. Unset: the
    /// default bold sans. Must be installed system-wide (/usr/share/fonts).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// Fill colour of the text, "#rrggbb" (default white). `colors` sets
    /// each value's glow and edge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_color: Option<String>,
    /// One colour for every value's glow and the ring, "#rrggbb" (default:
    /// alternating neon cyan/pink and a green → red ring). `colors` and
    /// `ring_color` still win where set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// Fixed ring colour, "#rrggbb" (default: green → yellow → red).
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
            font: None,
            accent: None,
            text_color: None,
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

fn format(name: &str, v: Option<f32>) -> String {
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

const NEON: [[u8; 3]; 2] = [[0, 240, 255], [255, 40, 200]];

fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let s = s.strip_prefix('#')?;
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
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
    pub color: [u8; 3],
}

/// A screen's overlay, ready to draw. Compare two to know if a redraw is due.
#[derive(Debug, Clone, PartialEq)]
pub struct Overlay {
    pub lines: Vec<Line>,
    pub big: Option<Line>,
    /// Ring fill in percent, and its colour.
    pub ring: Option<(u8, [u8; 3])>,
    pub clock: Option<String>,
    pub position: HudPos,
    pub size: HudSize,
    pub band: bool,
    /// Font family (None: the default).
    pub font: Option<String>,
    /// Fill colour of the text.
    pub text: [u8; 3],
}

impl Default for Overlay {
    fn default() -> Self {
        Self {
            lines: Vec::new(),
            big: None,
            ring: None,
            clock: None,
            position: HudPos::default(),
            size: HudSize::default(),
            band: true,
            font: None,
            text: [255, 255, 255],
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
                .map(|(i, (l, v))| Line { label: l.clone(), value: v.clone(), color: NEON[i % 2] })
                .collect(),
            band: true,
            ..Default::default()
        }
    }
}

/// Build a screen's overlay from current values. `clock` is "HH:MM".
pub fn build(cfg: &ScreenCfg, values: &BTreeMap<String, Option<f32>>, clock: &str) -> Overlay {
    let h = &cfg.hud;
    let val = |n: &str| values.get(n).copied().flatten();
    let accent = h.accent.as_deref().and_then(parse_hex);
    let line = |n: &str, i: usize| Line {
        label: h.labels.get(n).cloned().unwrap_or_else(|| label(n)),
        value: format(n, val(n)),
        color: h.colors.get(n).and_then(|c| parse_hex(c)).or(accent).unwrap_or(NEON[i % 2]),
    };
    let ring = h.ring.as_deref().map(|n| {
        let (lo0, hi0) = ring_range(n);
        let (lo, hi) = (h.ring_min.unwrap_or(lo0), h.ring_max.unwrap_or(hi0));
        let f = val(n).map_or(0.0, |v| ((v - lo) / (hi - lo).max(0.001)).clamp(0.0, 1.0));
        let color = h.ring_color.as_deref().and_then(parse_hex).or(accent).unwrap_or_else(|| heat(f));
        ((f * 100.0).round() as u8, color)
    });
    Overlay {
        lines: cfg.overlay.iter().enumerate().map(|(i, n)| line(n, i)).collect(),
        big: h.big.as_deref().map(|n| line(n, 0)),
        ring,
        clock: h.clock.then(|| clock.to_string()),
        position: h.position,
        size: h.size,
        band: h.band,
        font: h.font.clone(),
        text: h.text_color.as_deref().and_then(parse_hex).unwrap_or([255, 255, 255]),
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
        assert_eq!(o.ring.unwrap().0, 50);
        assert_eq!(o.big.as_ref().unwrap().value, "35°");
        assert_eq!(o.lines[0].color, [255, 0, 0]);
        assert_eq!(o.clock.as_deref(), Some("12:34"));
        cfg.hud.ring_max = Some(35.0);
        assert_eq!(build(&cfg, &v, "").ring.unwrap().0, 100);
    }
}
