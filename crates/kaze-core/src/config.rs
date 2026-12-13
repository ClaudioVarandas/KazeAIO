//! `config.toml` schema and validation.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::curve::Curve;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Control loop period.
    #[serde(default = "default_interval")]
    pub interval_ms: u64,
    /// Percent applied to every output when the daemon exits.
    #[serde(default = "default_exit")]
    pub on_exit_percent: f32,
    pub sensors: BTreeMap<String, SensorCfg>,
    pub curves: BTreeMap<String, CurveCfg>,
    #[serde(default, rename = "output")]
    pub outputs: Vec<OutputCfg>,
    /// Images on the LCDs. Optional.
    #[serde(default, rename = "screen")]
    pub screens: Vec<ScreenCfg>,
    /// Hardware lighting effects. Optional; unset zones are left as they are.
    #[serde(default, rename = "rgb")]
    pub rgb: Vec<RgbCfg>,
    /// Named curve sets (`kaze profile <name>`). Optional.
    #[serde(default, rename = "profile")]
    pub profiles: BTreeMap<String, ProfileCfg>,
    /// Profile used until one is picked with `kaze profile`.
    #[serde(default)]
    pub default_profile: Option<String>,
}

/// A profile replaces the points of some curves; the others stay as defined
/// in `[curves]`. An empty profile means "the curves as written".
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileCfg {
    #[serde(default)]
    pub curves: BTreeMap<String, Vec<[f32; 2]>>,
}

/// One hardware lighting effect on one zone (or one ring of it).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RgbCfg {
    pub target: RgbTarget,
    /// Effect name. AIO (pump, aio fans): off, static, rainbow, rainbow_morph,
    /// breathing, runway, meteor. TL fans also: color_cycle, staggered, tide,
    /// mixing, voice, door, render, ripple, reflect, tail_chasing, paint,
    /// ping_pong, stack, cover_cycle, wave, racing, lottery, intertwine,
    /// meteor_shower, collide, electric_current, kaleidoscope.
    pub mode: String,
    /// 1 to 4 colours, "#rrggbb".
    #[serde(default)]
    pub colors: Vec<String>,
    /// Animation speed 0 (slow) ..= 4 (fast).
    #[serde(default = "default_rgb_speed")]
    pub speed: u8,
    /// 0 (dim) ..= 4 (bright).
    #[serde(default = "default_rgb_brightness")]
    pub brightness: u8,
    /// LEDs within the zone: all; top/bottom ring (TL fans); inner/outer ring (pump).
    #[serde(default)]
    pub scope: RgbScopeCfg,
    /// clockwise, counter_clockwise, up, down, spread, gather (animated modes).
    #[serde(default)]
    pub direction: Option<String>,
}

fn default_rgb_speed() -> u8 {
    2
}
fn default_rgb_brightness() -> u8 {
    4
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum RgbTarget {
    /// The fans on one TL controller port (1..=3).
    TlPort { port: u8 },
    /// Every TL port without its own entry for the same scope.
    AllTl,
    /// The ring on the AIO pump head.
    AioPump,
    /// Fans plugged into the AIO's own header (the radiator fans).
    AioFans,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RgbScopeCfg {
    #[default]
    All,
    Top,
    Bottom,
    Inner,
    Outer,
}

/// "#rrggbb" or "rrggbb" → [r, g, b].
pub fn parse_color(s: &str) -> Result<[u8; 3]> {
    let h = s.strip_prefix('#').unwrap_or(s);
    if h.len() != 6 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("colour '{s}' is not #rrggbb");
    }
    let b = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap();
    Ok([b(0), b(2), b(4)])
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenCfg {
    pub target: ScreenTarget,
    /// An image file, or a directory of them (jpg/png/webp) for a slideshow.
    pub images: PathBuf,
    /// Seconds per image when `images` is a directory.
    #[serde(default = "default_rotate")]
    pub rotate_s: u64,
    /// Values printed as lines over the image: sensor names, or
    /// `<output>_rpm` / `<output>_pct`.
    #[serde(default)]
    pub overlay: Vec<String>,
    /// Look of the overlay: big number, ring, clock, position, size, colours.
    #[serde(default, skip_serializing_if = "crate::hud::Hud::is_default")]
    pub hud: crate::hud::Hud,
    /// LCD brightness 0..=100 (unset: leave as is).
    #[serde(default)]
    pub brightness: Option<u8>,
}

fn default_rotate() -> u64 {
    300
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum ScreenTarget {
    /// The AIO pump-head screen.
    AioLcd,
    /// One fan screen, as `kaze identify` numbers it (fan is 1-based).
    FanLcd { port: u8, fan: u8 },
    /// Every fan screen not given its own entry; each shows a different image.
    AllFanLcds,
}

fn default_interval() -> u64 {
    1000
}
fn default_exit() -> f32 {
    70.0
}

// No deny_unknown_fields here: serde does not support it together with `flatten`.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SensorCfg {
    #[serde(flatten)]
    pub source: SensorSource,
    /// EMA time constant in seconds (0 = raw).
    #[serde(default)]
    pub smoothing_s: f32,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case", tag = "source")]
pub enum SensorSource {
    /// Linux hwmon, resolved by chip name + label (hwmonN numbering is unstable).
    Hwmon { chip: String, label: String },
    /// NVIDIA GPU core temperature via NVML.
    Nvml {
        #[serde(default)]
        index: u32,
    },
    /// Coolant temperature reported by the AIO.
    AioCoolant,
    /// A file holding a temperature in °C (e.g. written by your own script).
    File { path: std::path::PathBuf },
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CurveCfg {
    pub sensor: String,
    /// `[temp °C, percent]` pairs.
    pub points: Vec<[f32; 2]>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OutputCfg {
    pub name: String,
    pub target: Target,
    /// Output follows the highest of these curves.
    pub curves: Vec<String>,
    #[serde(default = "default_hyst")]
    pub hysteresis_c: f32,
    #[serde(default = "default_up")]
    pub ramp_up: f32,
    #[serde(default = "default_down")]
    pub ramp_down: f32,
    #[serde(default = "default_min")]
    pub min_percent: f32,
    #[serde(default = "default_max")]
    pub max_percent: f32,
}

fn default_hyst() -> f32 {
    2.0
}
fn default_up() -> f32 {
    10.0
}
fn default_down() -> f32 {
    3.0
}
fn default_min() -> f32 {
    20.0
}
fn default_max() -> f32 {
    100.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Target {
    /// One port of the UNI FAN TL controller (all fans on it).
    TlPort { port: u8 },
    /// The fan header on the AIO pump head.
    AioFan,
    /// AIO pump, percent of its RPM range (Galahad II Vision: 800–3600).
    AioPump,
}

impl Config {
    pub fn default_path() -> PathBuf {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("kaze").join("config.toml")
    }

    pub fn load(path: &std::path::Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading {}", path.display()))?;
        let cfg: Config =
            toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// Profile names, sorted.
    pub fn profile_names(&self) -> Vec<String> {
        self.profiles.keys().cloned().collect()
    }

    /// The profile to start in: `wanted` if it exists, else `default_profile`,
    /// else none (base curves).
    pub fn pick_profile(&self, wanted: Option<&str>) -> Option<String> {
        wanted
            .filter(|w| self.profiles.contains_key(*w))
            .map(str::to_owned)
            .or_else(|| self.default_profile.clone())
    }

    /// This config with `profile`'s curve points swapped in.
    pub fn with_profile(&self, profile: Option<&str>) -> Result<Config> {
        let mut cfg = self.clone();
        if let Some(name) = profile {
            let p = self.profiles.get(name).with_context(|| format!("no profile '{name}'"))?;
            for (curve, points) in &p.curves {
                cfg.curves.get_mut(curve).with_context(|| format!("profile '{name}': no curve '{curve}'"))?.points =
                    points.clone();
            }
        }
        Ok(cfg)
    }

    /// Effective curves of every profile (or of the base config when there
    /// are no profiles), for the app's curve editor.
    pub fn curves_info(&self) -> Result<crate::ipc::CurvesInfo> {
        let names: Vec<Option<String>> = if self.profiles.is_empty() {
            vec![None]
        } else {
            self.profile_names().into_iter().map(Some).collect()
        };
        let mut profiles = Vec::new();
        for name in names {
            let cfg = self.with_profile(name.as_deref())?;
            let curves = cfg
                .curves
                .iter()
                .map(|(c, def)| crate::ipc::CurveInfo {
                    name: c.clone(),
                    sensor: def.sensor.clone(),
                    points: def.points.clone(),
                    outputs: cfg.outputs.iter().filter(|o| o.curves.contains(c)).map(|o| o.name.clone()).collect(),
                })
                .collect();
            profiles.push(crate::ipc::ProfileCurves { name, curves });
        }
        Ok(crate::ipc::CurvesInfo { profiles })
    }

    pub fn parsed_curves(&self) -> Result<BTreeMap<String, Curve>> {
        self.curves
            .iter()
            .map(|(name, c)| {
                let pts = c.points.iter().map(|p| (p[0], p[1])).collect();
                Curve::new(pts)
                    .map(|curve| (name.clone(), curve))
                    .map_err(|e| anyhow::anyhow!("curve '{name}': {e}"))
            })
            .collect()
    }

    pub fn validate(&self) -> Result<()> {
        if !(100..=10_000).contains(&self.interval_ms) {
            bail!("interval_ms must be 100..=10000");
        }
        if !(0.0..=100.0).contains(&self.on_exit_percent) {
            bail!("on_exit_percent must be 0..=100");
        }
        self.parsed_curves()?;
        for (name, c) in &self.curves {
            if !self.sensors.contains_key(&c.sensor) {
                bail!("curve '{name}' uses unknown sensor '{}'", c.sensor);
            }
        }
        let mut seen = std::collections::HashSet::new();
        for o in &self.outputs {
            if o.curves.is_empty() {
                bail!("output '{}' has no curves", o.name);
            }
            for c in &o.curves {
                if !self.curves.contains_key(c) {
                    bail!("output '{}' uses unknown curve '{c}'", o.name);
                }
            }
            if !seen.insert(o.target) {
                bail!("output '{}': target {:?} is driven twice", o.name, o.target);
            }
            if let Target::TlPort { port } = o.target {
                if port > 3 {
                    bail!("output '{}': TL port {port} out of range 0..=3", o.name);
                }
            }
            if !(0.0..=100.0).contains(&o.min_percent)
                || !(0.0..=100.0).contains(&o.max_percent)
                || o.min_percent > o.max_percent
            {
                bail!("output '{}': need 0 <= min_percent <= max_percent <= 100", o.name);
            }
            if o.ramp_up <= 0.0 || o.ramp_down <= 0.0 || o.hysteresis_c < 0.0 {
                bail!("output '{}': ramps must be > 0 and hysteresis >= 0", o.name);
            }
        }
        let mut targets = std::collections::HashSet::new();
        for s in &self.screens {
            if !targets.insert(s.target) {
                bail!("screen {:?} is configured twice", s.target);
            }
            if s.rotate_s < 10 {
                bail!("screen {:?}: rotate_s must be >= 10", s.target);
            }
            if s.brightness.is_some_and(|b| b > 100) {
                bail!("screen {:?}: brightness must be 0..=100", s.target);
            }
            let h = &s.hud;
            for name in s.overlay.iter().chain(&h.big).chain(&h.ring).chain(h.labels.keys()).chain(h.colors.keys()).chain(h.levels.keys()) {
                if crate::hud::kind(self, name).is_none() {
                    bail!(
                        "screen {:?}: unknown value '{name}' (a sensor, or <output>_rpm / <output>_pct)",
                        s.target
                    );
                }
            }
            for (name, c) in &h.colors {
                if !crate::hud::valid_color(c) {
                    bail!("screen {:?}: colour '{c}' for '{name}' is not #rrggbb", s.target);
                }
            }
            for (name, [warn, crit]) in &h.levels {
                if crit <= warn {
                    bail!("screen {:?}: levels for '{name}' must be [warn, crit] with crit above warn", s.target);
                }
            }
            if let Some(lc) = &h.level_colors {
                if lc.len() != 3 || !lc.iter().all(|c| crate::hud::valid_color(c)) {
                    bail!("screen {:?}: level_colors must be three #rrggbb colours (ok, warn, crit)", s.target);
                }
            }
            for (what, c) in [
                ("text_color", &h.text_color),
                ("label_color", &h.label_color),
                ("value_color", &h.value_color),
                ("ring_color", &h.ring_color),
                ("accent", &h.accent),
            ] {
                if let Some(c) = c {
                    if !crate::hud::valid_color(c) {
                        bail!("screen {:?}: {what} '{c}' is not #rrggbb", s.target);
                    }
                }
            }
            if h.font.as_deref().is_some_and(|f| f.trim().is_empty()) {
                bail!("screen {:?}: font is empty", s.target);
            }
            if let (Some(lo), Some(hi)) = (h.ring_min, h.ring_max) {
                if hi <= lo {
                    bail!("screen {:?}: ring_max must be above ring_min", s.target);
                }
            }
            if let ScreenTarget::FanLcd { port, fan } = s.target {
                if port > 3 || fan == 0 {
                    bail!("screen fan_lcd port {port} fan {fan}: port 0..=3, fan from 1");
                }
            }
        }
        for (name, p) in &self.profiles {
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                bail!("profile '{name}': use letters, digits, - or _");
            }
            for (curve, points) in &p.curves {
                if !self.curves.contains_key(curve) {
                    bail!("profile '{name}': unknown curve '{curve}'");
                }
                Curve::new(points.iter().map(|p| (p[0], p[1])).collect())
                    .map_err(|e| anyhow::anyhow!("profile '{name}' curve '{curve}': {e}"))?;
            }
        }
        if let Some(d) = &self.default_profile {
            if !self.profiles.contains_key(d) {
                bail!("default_profile '{d}' is not defined");
            }
        }
        let mut zones = std::collections::HashSet::new();
        for r in &self.rgb {
            let what = format!("rgb {:?} {:?}", r.target, r.scope);
            if !zones.insert((r.target, r.scope)) {
                bail!("{what} is configured twice");
            }
            if let RgbTarget::TlPort { port } = r.target {
                if !(1..=3).contains(&port) {
                    bail!("{what}: port must be 1..=3");
                }
            }
            let scope_ok = match r.scope {
                RgbScopeCfg::All => true,
                RgbScopeCfg::Top | RgbScopeCfg::Bottom => {
                    matches!(r.target, RgbTarget::TlPort { .. } | RgbTarget::AllTl)
                }
                RgbScopeCfg::Inner | RgbScopeCfg::Outer => r.target == RgbTarget::AioPump,
            };
            if !scope_ok {
                bail!("{what}: top/bottom are for TL fans, inner/outer for aio_pump");
            }
            if crate::rgb::mode(&r.mode).is_none() {
                bail!("{what}: unknown mode '{}'", r.mode);
            }
            if r.speed > 4 || r.brightness > 4 {
                bail!("{what}: speed and brightness are 0..=4");
            }
            if r.colors.len() > 4 {
                bail!("{what}: at most 4 colours");
            }
            for c in &r.colors {
                parse_color(c).with_context(|| what.clone())?;
            }
            if let Some(d) = &r.direction {
                if crate::rgb::direction(d).is_none() {
                    bail!("{what}: unknown direction '{d}'");
                }
            }
        }
        Ok(())
    }
}

/// Starting config for this machine: Galahad II Vision + UNI FAN TL
/// (radiator on one port, bottom pair and rear on the others).
/// Rewrite one curve's points in config `text`, keeping comments and
/// layout. With `profile`, the points go into `[profile.<p>.curves]`
/// (created if missing); otherwise into `[curves.<curve>].points`. The
/// result is parsed and validated before it is returned.
pub fn edit_curve(text: &str, profile: Option<&str>, curve: &str, points: &[[f32; 2]]) -> Result<String> {
    use toml_edit::{Array, DocumentMut, Item, Table, Value};
    let mut doc: DocumentMut = text.parse().context("parsing config")?;
    let num = |v: f32| -> Value {
        if v.fract() == 0.0 && v.abs() < 1e6 {
            Value::from(v as i64)
        } else {
            Value::from((v as f64 * 10.0).round() / 10.0)
        }
    };
    let mut arr = Array::new();
    for p in points {
        let mut pair = Array::new();
        pair.push(num(p[0]));
        pair.push(num(p[1]));
        arr.push(Value::Array(pair));
    }
    for (i, v) in arr.iter_mut().enumerate() {
        v.decor_mut().set_prefix(if i == 0 { "" } else { " " });
    }
    if doc.get("curves").and_then(|c| c.get(curve)).is_none() {
        bail!("no curve '{curve}' in [curves]");
    }
    match profile {
        Some(p) => {
            let profiles = doc.entry("profile").or_insert_with(|| {
                let mut t = Table::new();
                t.set_implicit(true);
                Item::Table(t)
            });
            let profiles = profiles.as_table_mut().context("[profile] is not a table")?;
            let prof = profiles.entry(p).or_insert_with(|| Item::Table(Table::new()));
            let prof = prof.as_table_mut().with_context(|| format!("[profile.{p}] is not a table"))?;
            let curves = prof.entry("curves").or_insert_with(|| Item::Table(Table::new()));
            let curves = curves.as_table_mut().with_context(|| format!("[profile.{p}.curves] is not a table"))?;
            curves[curve] = Item::Value(Value::Array(arr));
        }
        None => {
            let c = doc["curves"][curve].as_table_mut().with_context(|| format!("[curves.{curve}] is not a table"))?;
            c["points"] = Item::Value(Value::Array(arr));
        }
    }
    let out = doc.to_string();
    let cfg: Config = toml::from_str(&out).context("edited config does not parse")?;
    cfg.validate()?;
    Ok(out)
}

/// Replace one `[[screen]]` entry (matched by target) in config `text`,
/// keeping comments and layout; append it if there is none. The result is
/// parsed and validated before it is returned.
pub fn edit_screen(text: &str, screen: &ScreenCfg) -> Result<String> {
    use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, Table, Value};
    let mut doc: DocumentMut = text.parse().context("parsing config")?;
    if doc.get("screen").is_none() {
        doc.insert("screen", Item::ArrayOfTables(ArrayOfTables::new()));
    }
    let screens = doc["screen"].as_array_of_tables_mut().context("'screen' is not an array of [[screen]] tables")?;
    let target_of = |t: &Table| -> Option<ScreenTarget> {
        let v = t.get("target")?.as_value()?.to_string();
        toml::from_str::<std::collections::BTreeMap<String, ScreenTarget>>(&format!("t = {v}")).ok()?.remove("t")
    };
    let idx = screens.iter().position(|t| target_of(t) == Some(screen.target));
    if idx.is_none() {
        let mut t = Table::new();
        let mut target = InlineTable::new();
        match screen.target {
            ScreenTarget::AioLcd => {
                target.insert("kind", "aio_lcd".into());
            }
            ScreenTarget::AllFanLcds => {
                target.insert("kind", "all_fan_lcds".into());
            }
            ScreenTarget::FanLcd { port, fan } => {
                target.insert("kind", "fan_lcd".into());
                target.insert("port", (port as i64).into());
                target.insert("fan", (fan as i64).into());
            }
        }
        t.insert("target", Item::Value(Value::InlineTable(target)));
        screens.push(t);
    }
    let i = idx.unwrap_or(screens.len() - 1);
    let t = screens.get_mut(i).context("screen entry vanished")?;
    t["images"] = toml_edit::value(screen.images.to_string_lossy().into_owned());
    t["rotate_s"] = toml_edit::value(screen.rotate_s as i64);
    if screen.overlay.is_empty() {
        t.remove("overlay");
    } else {
        let mut a = Array::new();
        for n in &screen.overlay {
            a.push(n.as_str());
        }
        t["overlay"] = toml_edit::value(a);
    }
    match screen.brightness {
        Some(b) => t["brightness"] = toml_edit::value(b as i64),
        None => {
            t.remove("brightness");
        }
    }
    if screen.hud.is_default() {
        t.remove("hud");
    } else {
        // Serialize through toml so the inline table matches the struct.
        let s = toml::to_string(&screen.hud).context("writing hud")?;
        let parsed: DocumentMut = s.parse().context("re-reading hud")?;
        let mut inline = InlineTable::new();
        for (k, v) in parsed.iter() {
            if let Some(v) = v.as_value() {
                inline.insert(k, v.clone());
            } else if let Some(tbl) = v.as_table() {
                inline.insert(k, Value::InlineTable(tbl.clone().into_inline_table()));
            }
        }
        inline.fmt();
        t["hud"] = Item::Value(Value::InlineTable(inline));
    }
    let out = doc.to_string();
    let cfg: Config = toml::from_str(&out).context("edited config does not parse")?;
    cfg.validate()?;
    Ok(out)
}

/// Replace the `[[rgb]]` entry with the same target and scope (or append
/// one), keeping comments. Validates the result.
pub fn edit_rgb(text: &str, rgb: &RgbCfg) -> Result<String> {
    use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, Table, Value};
    let mut doc: DocumentMut = text.parse().context("parsing config")?;
    if doc.get("rgb").is_none() {
        doc.insert("rgb", Item::ArrayOfTables(ArrayOfTables::new()));
    }
    let entries = doc["rgb"].as_array_of_tables_mut().context("'rgb' is not an array of [[rgb]] tables")?;
    let key_of = |t: &Table| -> Option<(RgbTarget, RgbScopeCfg)> {
        let v = t.get("target")?.as_value()?.to_string();
        let target = toml::from_str::<BTreeMap<String, RgbTarget>>(&format!("t = {v}")).ok()?.remove("t")?;
        let scope = match t.get("scope").and_then(|s| s.as_str()) {
            None => RgbScopeCfg::All,
            Some(s) => toml::from_str::<BTreeMap<String, RgbScopeCfg>>(&format!("s = \"{s}\"")).ok()?.remove("s")?,
        };
        Some((target, scope))
    };
    let idx = entries.iter().position(|t| key_of(t) == Some((rgb.target, rgb.scope)));
    if idx.is_none() {
        let mut t = Table::new();
        let mut target = InlineTable::new();
        match rgb.target {
            RgbTarget::TlPort { port } => {
                target.insert("kind", "tl_port".into());
                target.insert("port", (port as i64).into());
            }
            RgbTarget::AllTl => {
                target.insert("kind", "all_tl".into());
            }
            RgbTarget::AioPump => {
                target.insert("kind", "aio_pump".into());
            }
            RgbTarget::AioFans => {
                target.insert("kind", "aio_fans".into());
            }
        }
        t.insert("target", Item::Value(Value::InlineTable(target)));
        if rgb.scope != RgbScopeCfg::All {
            let s = serde_json::to_value(rgb.scope)?.as_str().unwrap_or("all").to_string();
            t.insert("scope", toml_edit::value(s));
        }
        entries.push(t);
    }
    let i = idx.unwrap_or(entries.len() - 1);
    let t = entries.get_mut(i).context("rgb entry vanished")?;
    t["mode"] = toml_edit::value(rgb.mode.clone());
    let mut colors = Array::new();
    for c in &rgb.colors {
        colors.push(c.as_str());
    }
    t["colors"] = toml_edit::value(colors);
    t["speed"] = toml_edit::value(rgb.speed as i64);
    t["brightness"] = toml_edit::value(rgb.brightness as i64);
    match &rgb.direction {
        Some(d) => t["direction"] = toml_edit::value(d.clone()),
        None => {
            t.remove("direction");
        }
    }
    let out = doc.to_string();
    let cfg: Config = toml::from_str(&out).context("edited config does not parse")?;
    cfg.validate()?;
    Ok(out)
}

/// Remove the `[[screen]]` entry for `target` (a fan then follows
/// `all_fan_lcds` again). Comments elsewhere are kept.
pub fn remove_screen(text: &str, target: ScreenTarget) -> Result<String> {
    use toml_edit::{DocumentMut, Table};
    let mut doc: DocumentMut = text.parse().context("parsing config")?;
    let screens = doc
        .get_mut("screen")
        .and_then(|s| s.as_array_of_tables_mut())
        .context("no [[screen]] entries")?;
    let target_of = |t: &Table| -> Option<ScreenTarget> {
        let v = t.get("target")?.as_value()?.to_string();
        toml::from_str::<std::collections::BTreeMap<String, ScreenTarget>>(&format!("t = {v}")).ok()?.remove("t")
    };
    let idx = screens
        .iter()
        .position(|t| target_of(t) == Some(target))
        .with_context(|| format!("no screen entry for {target:?}"))?;
    screens.remove(idx);
    let out = doc.to_string();
    let cfg: Config = toml::from_str(&out).context("edited config does not parse")?;
    cfg.validate()?;
    Ok(out)
}

pub const DEFAULT_CONFIG: &str = r##"# kaze configuration
interval_ms = 1000
# Every output goes here when the daemon stops (Ctrl-C, systemctl stop).
on_exit_percent = 70
# Profile used until you pick one with `kaze profile <name>` (the pick is remembered).
default_profile = "balance"

# ── Sensors ────────────────────────────────────────────────────────────
[sensors.coolant]
source = "aio_coolant"
smoothing_s = 2

[sensors.cpu]
source = "hwmon"
chip = "k10temp"
label = "Tctl"
smoothing_s = 4        # Tctl on X3D is spiky; smooth it

[sensors.gpu]
source = "nvml"
index = 0
smoothing_s = 3

# ── Curves: [temp °C, percent] ─────────────────────────────────────────
[curves.radiator]
sensor = "coolant"
points = [[26, 25], [30, 35], [33, 50], [36, 70], [40, 100]]

# Pump percent maps onto 800–3600 RPM. Above ~2500 RPM gains are small
# and noise is not, so stay moderate until the coolant is really warm.
[curves.pump]
sensor = "coolant"
points = [[28, 40], [33, 50], [37, 65], [41, 100]]

[curves.case_gpu]
sensor = "gpu"
points = [[40, 25], [55, 35], [65, 55], [75, 80], [83, 100]]

[curves.case_cpu]
sensor = "cpu"
points = [[50, 25], [65, 35], [75, 55], [85, 85], [90, 100]]

# ── Outputs ────────────────────────────────────────────────────────────
# TL controller ports as `kaze probe` lists them (this hub uses 1..=3).
# `kaze identify` shows "port-fan" on each fan's LCD.
# The 3 radiator fans have no LCD: they hang off the AIO's own fan header.
[[output]]
name = "radiator"
target = { kind = "aio_fan" }
curves = ["radiator"]

[[output]]
name = "front"
target = { kind = "tl_port", port = 2 }   # 3 LCD fans
curves = ["case_gpu", "case_cpu"]

[[output]]
name = "bottom"
target = { kind = "tl_port", port = 3 }   # 2 LCD fans
curves = ["case_gpu", "case_cpu"]

[[output]]
name = "rear"
target = { kind = "tl_port", port = 1 }   # 1 LCD fan
curves = ["case_gpu", "case_cpu"]

[[output]]
name = "pump"
target = { kind = "aio_pump" }
curves = ["pump"]
min_percent = 40
ramp_down = 2

# ── Screens (optional) ─────────────────────────────────────────────────
# Copy images (jpg/png/webp) into /var/lib/kaze/images — no sudo needed
# for members of group kaze — then `kaze reload`.
#
# [[screen]]
# target = { kind = "aio_lcd" }
# images = "/var/lib/kaze/images"
# rotate_s = 300
# overlay = ["coolant", "cpu"]        # neon temperatures over the image
# # Optional look; values are sensors or <output>_rpm / <output>_pct:
# hud = { big = "coolant", ring = "coolant", clock = true, size = "medium",
#         position = "bottom", band = true, labels = { cpu = "CPU" },
#         colors = { cpu = "#ff3cc8" }, font = "Hack", label_color = "#c9fbff",
#         value_color = "#ffffff", levels = { coolant = [35, 40] } }
# # The ring turns green / orange / red at the levels (ring_mode = "levels",
# # or "gradient", or "accent" with ring_color = "#00f0ff").
#
# [[screen]]
# target = { kind = "all_fan_lcds" }   # each fan gets a different image
# images = "/var/lib/kaze/images"
# rotate_s = 300
#
# [[screen]]                           # override one fan (see `kaze identify`)
# target = { kind = "fan_lcd", port = 2, fan = 1 }
# images = "/var/lib/kaze/images/neon-sign.jpg"

# ── Profiles ───────────────────────────────────────────────────────────
# `kaze profile silent|balance|performance`. A profile replaces the points
# of the curves it lists; balance uses the curves above as written. Output
# min/max limits (e.g. pump min 40%) still apply.
[profile.balance]

[profile.silent.curves]
radiator = [[28, 20], [32, 30], [35, 45], [38, 65], [42, 100]]
pump     = [[30, 40], [35, 45], [39, 60], [43, 100]]
case_gpu = [[45, 20], [60, 30], [70, 50], [78, 75], [85, 100]]
case_cpu = [[55, 20], [70, 30], [80, 50], [88, 80], [92, 100]]

[profile.performance.curves]
radiator = [[24, 35], [28, 50], [31, 65], [34, 85], [37, 100]]
pump     = [[26, 55], [31, 65], [35, 80], [38, 100]]
case_gpu = [[35, 35], [50, 50], [60, 70], [70, 90], [78, 100]]
case_cpu = [[45, 35], [60, 50], [70, 70], [80, 95], [85, 100]]

# --- Lighting (optional) ----------------------------------------------------
# Effects run in the controllers' firmware and are re-sent after boot,
# resume and USB resets. Targets: tl_port {port}, all_tl, aio_pump, aio_fans.
# scope: all (default), top/bottom (TL fan rings), inner/outer (pump ring).
# speed and brightness: 0..=4. Up to 4 colours.
#
# [[rgb]]
# target = { kind = "all_tl" }
# scope = "top"
# mode = "static"
# colors = ["#ff0028"]
#
# [[rgb]]
# target = { kind = "all_tl" }
# scope = "bottom"
# mode = "static"
# colors = ["#8a00ff"]
#
# [[rgb]]
# target = { kind = "aio_pump" }
# mode = "breathing"
# colors = ["#ff0028", "#8a00ff"]
# speed = 1
"##;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_curve_keeps_comments_and_validates() {
        let pts = [[30.0, 25.0], [35.0, 50.5], [41.0, 100.0]];
        // Into a profile override that already exists.
        let out = edit_curve(DEFAULT_CONFIG, Some("silent"), "radiator", &pts).unwrap();
        assert!(out.contains("# lianctl configuration") || out.contains("configuration"));
        assert!(out.contains("radiator = [[30, 25], [35, 50.5], [41, 100]]"), "{out}");
        let cfg: Config = toml::from_str(&out).unwrap();
        assert_eq!(cfg.profiles["silent"].curves["radiator"], pts.to_vec());
        // Into a profile with no overrides yet (balance is empty).
        let out = edit_curve(DEFAULT_CONFIG, Some("balance"), "pump", &pts).unwrap();
        let cfg: Config = toml::from_str(&out).unwrap();
        assert_eq!(cfg.profiles["balance"].curves["pump"], pts.to_vec());
        assert_eq!(out.matches("[profile.balance]").count(), 1);
        // Base curve.
        let out = edit_curve(DEFAULT_CONFIG, None, "case_cpu", &pts).unwrap();
        let cfg: Config = toml::from_str(&out).unwrap();
        assert_eq!(cfg.curves["case_cpu"].points, pts.to_vec());
        // Refused: unknown curve, invalid points (validation runs).
        assert!(edit_curve(DEFAULT_CONFIG, None, "nope", &pts).is_err());
        assert!(edit_curve(DEFAULT_CONFIG, Some("silent"), "radiator", &[[30.0, 150.0]]).is_err());
        assert!(edit_curve(DEFAULT_CONFIG, Some("silent"), "radiator", &[[30.0, 10.0], [30.0, 20.0]]).is_err());
    }

    #[test]
    fn edit_screen_replaces_or_appends() {
        let base = format!(
            "{DEFAULT_CONFIG}\n# my screens\n[[screen]]\ntarget = {{ kind = \"aio_lcd\" }}  # pump\nimages = \"/x\"\nbrightness = 50\n"
        );
        let mut s = ScreenCfg {
            target: ScreenTarget::AioLcd,
            images: "/var/lib/kaze/images/a.jpg".into(),
            rotate_s: 60,
            overlay: vec!["cpu".into()],
            hud: Default::default(),
            brightness: None,
        };
        let out = edit_screen(&base, &s).unwrap();
        assert!(out.contains("# my screens") && out.contains("# pump"), "{out}");
        let cfg: Config = toml::from_str(&out).unwrap();
        assert_eq!(cfg.screens, vec![s.clone()]);
        // A new target is appended.
        s.target = ScreenTarget::FanLcd { port: 1, fan: 2 };
        s.overlay.clear();
        s.brightness = Some(30);
        let out = edit_screen(&out, &s).unwrap();
        let cfg: Config = toml::from_str(&out).unwrap();
        assert_eq!(cfg.screens.len(), 2);
        assert_eq!(cfg.screens[1], s);
        // Validation runs.
        s.overlay = vec!["nope".into()];
        assert!(edit_screen(&out, &s).is_err());
        s.overlay.clear();
        s.rotate_s = 1;
        assert!(edit_screen(&out, &s).is_err());
        s.rotate_s = 60;
        // The overlay look round-trips, as an inline table.
        s.overlay = vec!["cpu".into(), "pump_rpm".into()];
        s.hud.big = Some("coolant".into());
        s.hud.ring = Some("coolant".into());
        s.hud.clock = true;
        s.hud.size = crate::hud::HudSize::Large;
        s.hud.colors.insert("cpu".into(), "#ff3cc8".into());
        let out = edit_screen(&out, &s).unwrap();
        assert!(out.contains("\nhud = {"), "{out}");
        let cfg: Config = toml::from_str(&out).unwrap();
        assert_eq!(cfg.screens[1], s);
        // Back to defaults removes it.
        s.hud = Default::default();
        let out = edit_screen(&out, &s).unwrap();
        assert!(!out.contains("\nhud ="), "{out}");
        // Unknown values and bad colours are refused.
        s.hud.ring = Some("pumpp_rpm".into());
        assert!(edit_screen(&out, &s).is_err());
        s.hud.ring = None;
        s.hud.colors.insert("cpu".into(), "red".into());
        assert!(edit_screen(&out, &s).is_err());
    }

    #[test]
    fn edit_rgb_replaces_or_appends() {
        let base = format!(
            "{DEFAULT_CONFIG}\n# light\n[[rgb]]\ntarget = {{ kind = \"all_tl\" }}  # fans\nmode = \"runway\"\ncolors = [\"#ff0028\"]\nspeed = 1\ndirection = \"clockwise\"\n"
        );
        let mut r = RgbCfg {
            target: RgbTarget::AllTl,
            mode: "static".into(),
            colors: vec!["#00ff00".into()],
            speed: 3,
            brightness: 2,
            scope: RgbScopeCfg::All,
            direction: None,
        };
        let out = edit_rgb(&base, &r).unwrap();
        assert!(out.contains("# light") && out.contains("# fans"), "{out}");
        let cfg: Config = toml::from_str(&out).unwrap();
        assert_eq!(cfg.rgb, vec![r.clone()]);
        r.target = RgbTarget::AioPump;
        r.scope = RgbScopeCfg::Inner;
        let out = edit_rgb(&out, &r).unwrap();
        let cfg: Config = toml::from_str(&out).unwrap();
        assert_eq!(cfg.rgb.len(), 2);
        assert_eq!(cfg.rgb[1], r);
        r.mode = "nope".into();
        assert!(edit_rgb(&out, &r).is_err());
    }

    #[test]
    fn remove_screen_drops_only_that_entry() {
        let base = format!(
            "{DEFAULT_CONFIG}\n# mine\n[[screen]]\ntarget = {{ kind = \"all_fan_lcds\" }}\nimages = \"/x\"\n\n[[screen]]\ntarget = {{ kind = \"fan_lcd\", port = 2, fan = 1 }}\nimages = \"/y.jpg\"\n"
        );
        let out = remove_screen(&base, ScreenTarget::FanLcd { port: 2, fan: 1 }).unwrap();
        let cfg: Config = toml::from_str(&out).unwrap();
        assert_eq!(cfg.screens.len(), 1);
        assert_eq!(cfg.screens[0].target, ScreenTarget::AllFanLcds);
        assert!(out.contains("# mine"));
        assert!(remove_screen(&out, ScreenTarget::FanLcd { port: 2, fan: 1 }).is_err());
    }

    #[test]
    fn curves_info_lists_effective_curves() {
        let cfg: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
        let info = cfg.curves_info().unwrap();
        assert_eq!(info.profiles.len(), 3);
        let silent = info.profiles.iter().find(|p| p.name.as_deref() == Some("silent")).unwrap();
        let rad = silent.curves.iter().find(|c| c.name == "radiator").unwrap();
        assert_eq!(rad.points, cfg.profiles["silent"].curves["radiator"]);
        assert_eq!(rad.sensor, "coolant");
        assert_eq!(rad.outputs, ["radiator"]);
        let cpu = silent.curves.iter().find(|c| c.name == "case_cpu").unwrap();
        assert_eq!(cpu.outputs, ["front", "bottom", "rear"]);
    }

    #[test]
    fn profiles_swap_curve_points() {
        let cfg: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
        cfg.validate().unwrap();
        assert_eq!(cfg.profile_names(), ["balance", "performance", "silent"]);
        assert_eq!(cfg.pick_profile(None).as_deref(), Some("balance"));
        assert_eq!(cfg.pick_profile(Some("silent")).as_deref(), Some("silent"));
        assert_eq!(cfg.pick_profile(Some("gone")).as_deref(), Some("balance"));

        let bal = cfg.with_profile(Some("balance")).unwrap();
        assert_eq!(bal.curves["radiator"].points, cfg.curves["radiator"].points);
        let perf = cfg.with_profile(Some("performance")).unwrap();
        let at = |c: &Config, curve: &str, t: f32| c.parsed_curves().unwrap()[curve].eval(t);
        assert!(at(&perf, "radiator", 32.0) > at(&bal, "radiator", 32.0));
        let silent = cfg.with_profile(Some("silent")).unwrap();
        assert!(at(&silent, "radiator", 32.0) < at(&bal, "radiator", 32.0));
        assert_eq!(silent.curves["radiator"].sensor, "coolant"); // only points change
        assert!(cfg.with_profile(Some("nope")).is_err());

        let mut bad = cfg.clone();
        bad.default_profile = Some("nope".into());
        assert!(bad.validate().is_err());
        let mut bad = cfg.clone();
        bad.profiles.get_mut("silent").unwrap().curves.insert("ghost".into(), vec![[30.0, 50.0]]);
        assert!(bad.validate().is_err());
        let mut bad = cfg.clone();
        bad.profiles.get_mut("silent").unwrap().curves.insert("pump".into(), vec![[30.0, 150.0]]);
        assert!(bad.validate().is_err());
    }

    #[test]
    fn rgb_parse_and_validate() {
        let mut text = DEFAULT_CONFIG.to_string();
        text.push_str(
            r##"
[[rgb]]
target = { kind = "all_tl" }
scope = "top"
mode = "static"
colors = ["#ff0028"]

[[rgb]]
target = { kind = "tl_port", port = 2 }
scope = "top"
mode = "color_cycle"
colors = ["ff0028", "#8A00FF"]
direction = "counter_clockwise"

[[rgb]]
target = { kind = "aio_pump" }
scope = "inner"
mode = "breathing"
"##,
        );
        let cfg: Config = toml::from_str(&text).unwrap();
        cfg.validate().unwrap();
        assert_eq!(cfg.rgb.len(), 3);
        assert_eq!(cfg.rgb[2].brightness, 4);
        assert_eq!(parse_color("#8A00FF").unwrap(), [0x8a, 0, 0xff]);

        let bad = |f: &dyn Fn(&mut Config)| {
            let mut c = cfg.clone();
            f(&mut c);
            c.validate().is_err()
        };
        assert!(bad(&|c| c.rgb[1].target = RgbTarget::AllTl)); // all_tl+top twice
        assert!(bad(&|c| c.rgb[0].mode = "not_a_mode".into()));
        assert!(bad(&|c| c.rgb[0].mode = "direct".into()));
        assert!(bad(&|c| c.rgb[0].colors = vec!["#12345".into()]));
        assert!(bad(&|c| c.rgb[0].speed = 5));
        assert!(bad(&|c| c.rgb[2].scope = RgbScopeCfg::Top)); // top on pump
        assert!(bad(&|c| c.rgb[1].target = RgbTarget::TlPort { port: 0 }));
        assert!(bad(&|c| c.rgb[1].direction = Some("sideways".into())));
    }

    #[test]
    fn default_config_is_valid() {
        let cfg: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
        cfg.validate().unwrap();
        assert_eq!(cfg.outputs.len(), 5);
    }

    #[test]
    fn screens_parse_and_validate() {
        let mut text = DEFAULT_CONFIG.to_string();
        text.push_str(
            r#"
[[screen]]
target = { kind = "aio_lcd" }
images = "/x"
overlay = ["coolant"]
[[screen]]
target = { kind = "fan_lcd", port = 2, fan = 1 }
images = "/x/a.jpg"
"#,
        );
        let cfg: Config = toml::from_str(&text).unwrap();
        cfg.validate().unwrap();
        assert_eq!(cfg.screens.len(), 2);
        assert_eq!(cfg.screens[0].rotate_s, 300);

        let mut bad = cfg.clone();
        bad.screens[0].overlay = vec!["nope".into()];
        assert!(bad.validate().is_err());
        let mut bad = cfg.clone();
        bad.screens[1].target = bad.screens[0].target;
        assert!(bad.validate().is_err());
    }

    #[test]
    fn rejects_unknown_curve_and_duplicate_target() {
        let mut cfg: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
        cfg.outputs[0].curves = vec!["nope".into()];
        assert!(cfg.validate().is_err());

        let mut cfg: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
        cfg.outputs[1].target = cfg.outputs[0].target;
        assert!(cfg.validate().is_err());
    }
}
