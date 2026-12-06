//! Temperature sources: hwmon (by chip + label), NVML, AIO coolant.

use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;

use anyhow::{anyhow, Context, Result};
use lianctl_core::config::SensorSource;
use lianctl_core::Device;
use nvml_wrapper::enum_wrappers::device::TemperatureSensor;
use nvml_wrapper::Nvml;

pub struct Sensor {
    source: SensorSource,
    /// Cached `.../tempN_input`, re-resolved after a read failure.
    hwmon_path: Option<PathBuf>,
}

impl Sensor {
    pub fn new(source: SensorSource) -> Self {
        Self { source, hwmon_path: None }
    }

    pub fn describe(&self) -> String {
        match &self.source {
            SensorSource::Hwmon { chip, label } => format!("hwmon {chip}/{label}"),
            SensorSource::Nvml { index } => format!("nvml gpu{index}"),
            SensorSource::AioCoolant => "aio coolant".into(),
            SensorSource::File { path } => format!("file {}", path.display()),
        }
    }

    pub fn read(&mut self, aio: Option<&Device>) -> Result<f32> {
        match &self.source {
            SensorSource::Hwmon { chip, label } => {
                if self.hwmon_path.is_none() {
                    self.hwmon_path = Some(find_hwmon(chip, label)?);
                }
                let path = self.hwmon_path.as_ref().unwrap();
                match read_millideg(path) {
                    Ok(v) => Ok(v),
                    Err(e) => {
                        self.hwmon_path = None; // driver reload may renumber hwmonN
                        Err(e)
                    }
                }
            }
            SensorSource::Nvml { index } => {
                let nvml = nvml()?;
                let dev = nvml.device_by_index(*index).context("NVML device")?;
                Ok(dev.temperature(TemperatureSensor::Gpu).context("NVML temperature")? as f32)
            }
            SensorSource::File { path } => {
                let s = fs::read_to_string(path)
                    .with_context(|| format!("reading {}", path.display()))?;
                let v: f32 = s
                    .trim()
                    .parse()
                    .with_context(|| format!("{}: not a number", path.display()))?;
                anyhow::ensure!(v.is_finite() && (-50.0..=200.0).contains(&v), "{v} °C out of range");
                Ok(v)
            }
            SensorSource::AioCoolant => aio
                .ok_or_else(|| anyhow!("no AIO opened"))?
                .coolant_c()
                .ok_or_else(|| anyhow!("AIO coolant reading missing or stale")),
        }
    }
}

fn nvml() -> Result<&'static Nvml> {
    static NVML: OnceLock<std::result::Result<Nvml, String>> = OnceLock::new();
    NVML.get_or_init(|| Nvml::init().map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| anyhow!("NVML init failed: {e}"))
}

fn read_millideg(path: &PathBuf) -> Result<f32> {
    let s = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let v: i64 = s.trim().parse().with_context(|| format!("parsing {}", path.display()))?;
    Ok(v as f32 / 1000.0)
}

fn find_hwmon(chip: &str, label: &str) -> Result<PathBuf> {
    for entry in fs::read_dir("/sys/class/hwmon")? {
        let dir = entry?.path();
        if !fs::read_to_string(dir.join("name")).is_ok_and(|n| n.trim() == chip) {
            continue;
        }
        for f in fs::read_dir(&dir)? {
            let f = f?.path();
            let Some(name) = f.file_name().and_then(|n| n.to_str()) else { continue };
            let Some(prefix) = name.strip_suffix("_label") else { continue };
            if prefix.starts_with("temp")
                && fs::read_to_string(&f).is_ok_and(|l| l.trim() == label)
            {
                return Ok(dir.join(format!("{prefix}_input")));
            }
        }
    }
    Err(anyhow!("hwmon sensor {chip}/{label} not found"))
}
