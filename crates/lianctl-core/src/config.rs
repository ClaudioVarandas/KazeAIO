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
    /// Sensor names to print over the image (neon HUD).
    #[serde(default)]
    pub overlay: Vec<String>,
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
    /// One fan screen, as `lianctl identify` numbers it (fan is 1-based).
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
        base.join("lianctl").join("config.toml")
    }

    pub fn load(path: &std::path::Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading {}", path.display()))?;
        let cfg: Config =
            toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        cfg.validate()?;
        Ok(cfg)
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
            for name in &s.overlay {
                if !self.sensors.contains_key(name) {
                    bail!("screen {:?}: overlay uses unknown sensor '{name}'", s.target);
                }
            }
            if let ScreenTarget::FanLcd { port, fan } = s.target {
                if port > 3 || fan == 0 {
                    bail!("screen fan_lcd port {port} fan {fan}: port 0..=3, fan from 1");
                }
            }
        }
        Ok(())
    }
}

/// Starting config for this machine: Galahad II Vision + UNI FAN TL
/// (radiator on one port, bottom pair and rear on the others).
pub const DEFAULT_CONFIG: &str = r#"# lianctl configuration
interval_ms = 1000
# Every output goes here when the daemon stops (Ctrl-C, systemctl stop).
on_exit_percent = 70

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
# TL controller ports as `lianctl probe` lists them (this hub uses 1..=3).
# `lianctl identify` shows "port-fan" on each fan's LCD.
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
# Copy images (jpg/png/webp) into /var/lib/lianctl/images — no sudo needed
# for members of group lianctl — then `lianctl reload`.
#
# [[screen]]
# target = { kind = "aio_lcd" }
# images = "/var/lib/lianctl/images"
# rotate_s = 300
# overlay = ["coolant", "cpu"]        # neon temperatures over the image
#
# [[screen]]
# target = { kind = "all_fan_lcds" }   # each fan gets a different image
# images = "/var/lib/lianctl/images"
# rotate_s = 300
#
# [[screen]]                           # override one fan (see `lianctl identify`)
# target = { kind = "fan_lcd", port = 2, fan = 1 }
# images = "/var/lib/lianctl/images/neon-sign.jpg"
"#;

#[cfg(test)]
mod tests {
    use super::*;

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
