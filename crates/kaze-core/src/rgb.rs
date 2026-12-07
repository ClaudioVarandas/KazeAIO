//! Hardware lighting: our config → upstream effects, applied to the right
//! RGB handle. Effects run in the controllers' firmware; nothing is streamed.

use anyhow::{bail, Context, Result};
use lianli_shared::rgb::{RgbDirection, RgbEffect, RgbMode, RgbScope};

use crate::config::{parse_color, RgbCfg, RgbScopeCfg, RgbTarget};
use crate::Device;

/// snake_case → PascalCase, for upstream's serde names.
fn pascal(name: &str) -> String {
    name.split('_')
        .map(|w| {
            let mut c = w.chars();
            c.next().map_or(String::new(), |f| f.to_ascii_uppercase().to_string() + c.as_str())
        })
        .collect()
}

/// snake_case of an upstream mode, for listing.
pub fn mode_name(m: RgbMode) -> String {
    let s = serde_json::to_value(m).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// A hardware effect mode by its config name (`static`, `color_cycle`, …).
pub fn mode(name: &str) -> Option<RgbMode> {
    let m: RgbMode = serde_json::from_value(serde_json::Value::String(pascal(name))).ok()?;
    // Direct is per-LED streaming, not a firmware effect.
    (m != RgbMode::Direct).then_some(m)
}

pub fn direction(name: &str) -> Option<RgbDirection> {
    serde_json::from_value(serde_json::Value::String(pascal(name))).ok()
}

fn effect(cfg: &RgbCfg) -> Result<RgbEffect> {
    let mode = mode(&cfg.mode).with_context(|| format!("unknown mode '{}'", cfg.mode))?;
    let mut colors = cfg.colors.iter().map(|c| parse_color(c)).collect::<Result<Vec<_>>>()?;
    if colors.is_empty() {
        colors.push([255, 255, 255]);
    }
    Ok(RgbEffect {
        mode,
        colors,
        speed: cfg.speed,
        brightness: cfg.brightness,
        direction: cfg.direction.as_deref().and_then(direction).unwrap_or_default(),
        scope: match cfg.scope {
            RgbScopeCfg::All => RgbScope::All,
            RgbScopeCfg::Top => RgbScope::Top,
            RgbScopeCfg::Bottom => RgbScope::Bottom,
            RgbScopeCfg::Inner => RgbScope::Inner,
            RgbScopeCfg::Outer => RgbScope::Outer,
        },
        disabled: false,
    })
}

impl Device {
    /// Port numbers (1..=3) of a TL controller that have fans with RGB.
    pub fn rgb_tl_ports(&self) -> Vec<u8> {
        self.inner
            .rgb
            .iter()
            .filter_map(|(name, _)| name.strip_prefix("port")?.parse().ok())
            .collect()
    }

    /// Modes a zone of this device supports, by config name.
    pub fn rgb_modes(&self) -> Vec<(String, Vec<String>)> {
        self.inner
            .rgb
            .iter()
            .map(|(name, dev)| {
                let label = if name.is_empty() { dev.device_name() } else { name.clone() };
                (label, dev.supported_modes().into_iter().filter(|&m| m != RgbMode::Direct).map(mode_name).collect())
            })
            .collect()
    }

    /// Apply one configured effect. `port` picks the TL port for `tl_port` /
    /// `all_tl` (the caller expands `all_tl`); ignored for AIO targets.
    pub fn set_rgb(&self, cfg: &RgbCfg, port: Option<u8>) -> Result<()> {
        let fx = effect(cfg)?;
        let (dev, zone) = match cfg.target {
            RgbTarget::TlPort { .. } | RgbTarget::AllTl => {
                let p = port.context("TL effect without a port")?;
                let name = format!("port{p}");
                let Some((_, dev)) = self.inner.rgb.iter().find(|(n, _)| *n == name) else {
                    bail!("TL port {p} has no RGB fans (have: {:?})", self.rgb_tl_ports());
                };
                (dev, None)
            }
            RgbTarget::AioPump | RgbTarget::AioFans => {
                let Some((_, dev)) = self.inner.rgb.first() else {
                    bail!("{} has no RGB", self.info.name);
                };
                (dev, Some(if cfg.target == RgbTarget::AioPump { 0 } else { 1 }))
            }
        };
        let modes = dev.supported_modes();
        if !modes.contains(&fx.mode) {
            let names: Vec<String> = modes.into_iter().filter(|&m| m != RgbMode::Direct).map(mode_name).collect();
            bail!("{}: mode '{}' not supported here (supported: {})", dev.device_name(), cfg.mode, names.join(", "));
        }
        match zone {
            None => dev.set_all_effects(&fx),
            Some(z) => dev.set_zone_effect(z, &fx),
        }
        .with_context(|| format!("{}: setting {}", dev.device_name(), cfg.mode))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        assert_eq!(mode("static"), Some(RgbMode::Static));
        assert_eq!(mode("color_cycle"), Some(RgbMode::ColorCycle));
        assert_eq!(mode("direct"), None);
        assert_eq!(mode("nope"), None);
        assert_eq!(mode_name(RgbMode::ColorCycle), "color_cycle");
        assert_eq!(direction("counter_clockwise"), Some(RgbDirection::CounterClockwise));
    }
}
