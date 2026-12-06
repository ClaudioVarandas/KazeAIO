//! Thin adapter over the `lian-li-linux` device core.
//!
//! Everything upstream (`lianli_devices`, `lianli_transport`, `lianli_shared`)
//! stays behind this crate. The rest of lianctl only sees the types defined
//! here, so an upstream API change — or vendoring the few drivers we use —
//! touches this file and nothing else.

use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use lianli_devices::detect::{self, DetectedDevice};
use lianli_devices::registry::{self, OpenContext, OpenedDevice};
use lianli_devices::traits::AioDevice;
use lianli_shared::config::HidBackend;
use lianli_shared::device_id::DeviceFamily;
use serde::Serialize;

/// What role a device plays in the cooling setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// AIO pump head (pump + radiator fans + LCD + coolant sensor).
    Aio,
    /// Fan/RGB controller (e.g. UNI FAN TL hub).
    FanController,
    /// Per-fan LCD screen (e.g. UNI FAN TL LCD).
    FanLcd,
    /// Supported upstream, but not a role lianctl models yet.
    Other,
}

fn kind_of(family: DeviceFamily) -> Kind {
    match family {
        DeviceFamily::Galahad2Lcd | DeviceFamily::HydroShiftLcd => Kind::Aio,
        DeviceFamily::TlFan => Kind::FanController,
        DeviceFamily::TlLcd => Kind::FanLcd,
        _ => Kind::Other,
    }
}

/// A device seen on the bus. Discovery does not open or talk to it.
#[derive(Debug, Serialize)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub family: String,
    pub vid: u16,
    pub pid: u16,
    pub bus: u8,
    pub address: u8,
    pub usb_path: String,
    /// TL LCD daisy-chain position `(port, index)`, filled by [`identify_fan_lcds`].
    pub chain_slot: Option<(u8, u8)>,
    #[serde(skip)]
    raw: DetectedDevice,
}

/// List every supported Lian Li device on the bus without opening any.
pub fn discover() -> Result<Vec<DeviceInfo>> {
    let found = detect::enumerate_devices().context("USB enumeration failed")?;
    Ok(found
        .into_iter()
        .map(|d| {
            let ports = d.device.port_numbers().unwrap_or_default();
            let usb_path = std::iter::once(d.bus.to_string())
                .chain(std::iter::once(
                    ports.iter().map(u8::to_string).collect::<Vec<_>>().join("."),
                ))
                .collect::<Vec<_>>()
                .join("-");
            DeviceInfo {
                id: d.device_id(),
                name: d.name.to_string(),
                kind: kind_of(d.family),
                family: format!("{:?}", d.family),
                vid: d.vid,
                pid: d.pid,
                bus: d.bus,
                address: d.address,
                usb_path,
                chain_slot: None,
                raw: d,
            }
        })
        .collect())
}

/// TL LCDs share one serial string, so they are told apart by reading each
/// one's `(port, index)` identity record. This opens every fan LCD briefly.
pub fn identify_fan_lcds(devices: &mut [DeviceInfo]) {
    // Upstream wants &[DetectedDevice]; ours live inside DeviceInfo, so probe
    // each one through a single-element slice.
    let mut slots = std::collections::HashMap::new();
    for d in devices.iter().filter(|d| d.raw.family == DeviceFamily::TlLcd) {
        let one = std::slice::from_ref(&d.raw);
        slots.extend(detect::probe_tl_lcd_port_indices(one, HidBackend::default()));
    }
    for d in devices.iter_mut() {
        d.chain_slot = slots.get(&d.id).copied();
    }
}

/// Live readings from an opened device. Fields a device lacks stay empty.
#[derive(Debug, Default, Serialize)]
pub struct Telemetry {
    pub firmware: Option<String>,
    pub fan_rpm: Vec<u16>,
    pub pump_rpm: Option<u16>,
    pub coolant_c: Option<f32>,
    pub lcd: Option<LcdInfo>,
    pub rgb_zones: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct LcdInfo {
    pub width: u32,
    pub height: u32,
    pub max_fps: u32,
}

/// An opened, initialised device.
pub struct Device {
    pub info: DeviceInfo,
    inner: OpenedDevice,
}

/// Open and initialise a device (handshake + firmware read, like upstream's daemon).
/// Does not change fan, pump or RGB settings.
pub fn open(info: DeviceInfo) -> Result<Device> {
    let d = &info.raw;
    let ctx = OpenContext {
        device: d.device.clone(),
        family: d.family,
        vid: d.vid,
        pid: d.pid,
        bus: d.bus,
        address: d.address,
        serial: d.serial.clone(),
        hid_usage_page: d.hid_usage_page,
        hid_backend: HidBackend::default(),
    };
    let inner = registry::open_device(d.family, &ctx)
        .with_context(|| format!("no upstream driver for {:?}", d.family))?
        .with_context(|| format!("opening {} ({})", info.name, info.usb_path))?;
    Ok(Device { info, inner })
}

impl Device {
    /// Wait (bounded) for deferred initialisation, e.g. the AIO's init thread.
    pub fn wait_ready(&self, timeout: Duration) -> bool {
        let Some(fan) = &self.inner.fan else { return true };
        let start = Instant::now();
        while !fan.is_ready_for_control() {
            if start.elapsed() >= timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        true
    }

    pub fn model_name(&self) -> &str {
        &self.inner.model_name
    }

    pub fn telemetry(&self) -> Telemetry {
        let mut t = Telemetry {
            firmware: self.inner.firmware.clone(),
            rgb_zones: self.inner.rgb.iter().map(|(z, _)| z.clone()).collect(),
            ..Default::default()
        };
        if let Some(fan) = &self.inner.fan {
            t.fan_rpm = fan.read_fan_rpm().unwrap_or_default();
            t.pump_rpm = fan.read_pump_rpm();
            t.coolant_c = fan.poll_coolant_temp();
        }
        if let Some(aio) = &self.inner.aio {
            t.pump_rpm = AioDevice::read_pump_rpm(aio.as_ref()).ok().or(t.pump_rpm);
            if t.coolant_c.is_none() {
                t.coolant_c = aio.read_coolant_temp().ok().filter(|c| *c > 1.0);
            }
        }
        if let Some(lcd) = &self.inner.lcd {
            if t.firmware.is_none() {
                t.firmware = lcd.firmware_version_str().map(str::to_string);
            }
            let s = lcd.screen_info();
            t.lcd = Some(LcdInfo { width: s.width, height: s.height, max_fps: s.max_fps });
        }
        t
    }
}
