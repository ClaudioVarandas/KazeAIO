//! Thin adapter over the `lian-li-linux` device core.
//!
//! Everything upstream (`lianli_devices`, `lianli_transport`, `lianli_shared`)
//! stays behind this crate. The rest of kaze only sees the types defined
//! here, so an upstream API change — or vendoring the few drivers we use —
//! touches this file and nothing else.

pub mod config;
pub mod images;
pub mod curve;
pub mod hud;
pub mod ipc;
pub mod render;
pub mod rgb;

use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use lianli_devices::detect::{self, DetectedDevice};
use lianli_devices::registry::{self, OpenContext, OpenedDevice, SharedHid};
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
    /// Supported upstream, but not a role kaze models yet.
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
    /// `(port, fan count)` for multi-port controllers.
    pub fan_ports: Vec<(u8, u8)>,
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
/// Attempts per frame when an LCD answers with a stale ack.
const STALE_ACK_RETRIES: u32 = 3;

fn is_stale_ack(e: &anyhow::Error) -> bool {
    format!("{e:#}").contains("ack mismatch")
}

pub struct Device {
    pub info: DeviceInfo,
    inner: OpenedDevice,
    /// The TL LCD's own HID handle, kept so stale replies can be drained.
    tl_hid: Option<SharedHid>,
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
    if d.family == DeviceFamily::TlLcd {
        return open_tl_lcd(info, &ctx);
    }
    let inner = registry::open_device(d.family, &ctx)
        .with_context(|| format!("no upstream driver for {:?}", d.family))?
        .with_context(|| format!("opening {} ({})", info.name, info.usb_path))?;
    Ok(Device { info, inner, tl_hid: None })
}

/// Same as upstream's `TlLcdDriver::open`, but keeps a handle to the HID
/// transport: upstream ignores the late reply to its "show JPEG" command, and
/// left in the input buffer it shifts every later packet ack by one.
fn open_tl_lcd(info: DeviceInfo, ctx: &OpenContext) -> Result<Device> {
    use lianli_devices::traits::LcdDevice;
    let hid = detect::open_shared_hid(
        &ctx.device,
        ctx.hid_usage_page,
        ctx.vid,
        ctx.pid,
        ctx.bus,
        &ctx.device.port_numbers().unwrap_or_default(),
        ctx.hid_backend,
    )
    .with_context(|| format!("opening {} ({})", info.name, info.usb_path))?;
    hid.lock().read_flush();
    let mut lcd = lianli_devices::tl_lcd::TlLcdDevice::new(hid.clone());
    lcd.initialize().with_context(|| format!("initialising {} ({})", info.name, info.usb_path))?;
    let inner = OpenedDevice {
        sensors: None,
        id: ctx.device_id(),
        family: DeviceFamily::TlLcd,
        capabilities: DeviceFamily::TlLcd.capabilities(),
        transport_kind: lianli_shared::device_id::TransportKind::Hid,
        model_name: "UNI FAN TL LCD".to_string(),
        firmware: None,
        fan: None,
        lcd: Some(Box::new(lcd)),
        rgb: Vec::new(),
        aio: None,
        shared_hid: None,
        shared_usb: None,
    };
    Ok(Device { info, inner, tl_hid: Some(hid) })
}

/// One 512-byte TL LCD HID packet (same layout as upstream's `build_packet`).
fn tl_packet(cmd: u8, total: u32, num: u32, payload: &[u8]) -> [u8; 512] {
    let mut p = [0u8; 512];
    let len = payload.len().min(501);
    p[0] = 0x02;
    p[1] = cmd;
    p[2..6].copy_from_slice(&total.to_be_bytes());
    p[6..9].copy_from_slice(&num.to_be_bytes()[1..]);
    p[9..11].copy_from_slice(&(len as u16).to_be_bytes());
    p[11..11 + len].copy_from_slice(&payload[..len]);
    p
}

/// Wait up to `wait_ms` for one pending reply, then drop anything else queued.
fn drain(hid: &SharedHid, wait_ms: i32) {
    let mut dev = hid.lock();
    let mut buf = [0u8; 64];
    if wait_ms > 0 {
        if let Ok(n) = dev.read_timeout(&mut buf, wait_ms) {
            if n > 1 {
                tracing::debug!("TL LCD late reply 0x{:02x}", buf[1]);
            }
        }
    }
    dev.read_flush();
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
            if fan.fan_slot_count() > 1 {
                t.fan_ports = fan.fan_port_info();
            }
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

    /// RPM per controller port (`fan_rpm` is ordered port by port).
    pub fn port_rpms(&self) -> Vec<(u8, Vec<u16>)> {
        let Some(fan) = &self.inner.fan else { return Vec::new() };
        let rpms = fan.read_fan_rpm().unwrap_or_default();
        let mut out = Vec::new();
        let mut i = 0;
        for (port, count) in fan.fan_port_info() {
            let n = count as usize;
            out.push((port, rpms.get(i..i + n).map(<[u16]>::to_vec).unwrap_or_default()));
            i += n;
        }
        out
    }

    /// `(fan rpm, pump rpm)` from the AIO's latest handshake.
    pub fn aio_rpms(&self) -> Option<(u16, u16)> {
        let fan = self.inner.fan.as_ref()?;
        let f = fan.read_fan_rpm().ok()?.first().copied()?;
        Some((f, fan.read_pump_rpm()?))
    }

    // ── LCD ────────────────────────────────────────────────────────────

    /// Screen size, if the device has one.
    pub fn lcd_size(&self) -> Option<(u32, u32)> {
        let s = self.inner.lcd.as_ref()?.screen_info();
        Some((s.width, s.height))
    }

    /// LCD brightness, 0..=100.
    pub fn set_lcd_brightness(&self, brightness: u8) -> Result<()> {
        self.inner
            .lcd
            .as_ref()
            .with_context(|| format!("{} has no LCD", self.info.name))?
            .set_brightness(brightness.min(100))
    }

    /// Show a still JPEG (sized to [`Device::lcd_size`]) until replaced.
    /// One streaming frame (the firmware's sync/video path, no ack per
    /// packet). The only path TL fan LCDs display (firmware V1.01.06).
    pub fn stream_jpeg(&mut self, jpeg: &[u8]) -> Result<()> {
        let name = self.info.name.clone();
        let lcd = self.inner.lcd.as_mut().with_context(|| format!("{name} has no LCD"))?;
        lcd.send_jpeg_frame(jpeg)
    }

    /// Store `jpeg` as the TL LCD's startup image (shown at power-on, before
    /// any host sends frames). Writes device flash: call only when the image
    /// changed, and never retry automatically.
    ///
    /// Own transfer instead of upstream's `upload_startup_image`: that one
    /// reads acks into 64 bytes and rejects the wired TL LCD's ack, whose
    /// length field is larger ("Truncated TL startup acknowledgement"),
    /// aborting after the first packet.
    pub fn write_startup_image(&mut self, jpeg: &[u8]) -> Result<()> {
        const CMD_WRITE_BOOT_JPG: u8 = 0x48;
        const CHUNK: usize = 501;
        anyhow::ensure!(!jpeg.is_empty() && jpeg.len() <= 101_888, "startup JPEG too large");
        let name = self.info.name.clone();
        let hid = self.tl_hid.as_ref().with_context(|| format!("{name}: not a TL LCD"))?;
        let mut dev = hid.lock();
        dev.read_flush();
        let mut ack = [0u8; 512];
        for (i, chunk) in jpeg.chunks(CHUNK).enumerate() {
            let pkt = tl_packet(CMD_WRITE_BOOT_JPG, jpeg.len() as u32, i as u32, chunk);
            dev.write(&pkt).map_err(|e| anyhow::anyhow!("{name}: startup packet {i}: {e}"))?;
            let n = dev
                .read_timeout(&mut ack, 1000)
                .map_err(|e| anyhow::anyhow!("{name}: startup ack {i}: {e}"))?;
            if i == 0 {
                tracing::debug!("{name}: startup ack {:02x?}", &ack[..n.min(16)]);
            }
            anyhow::ensure!(
                n >= 2 && ack[0] == 0x02 && ack[1] == CMD_WRITE_BOOT_JPG,
                "{name}: unexpected startup ack {i}: {:02x?}",
                &ack[..n.min(16)]
            );
        }
        Ok(())
    }

    /// Diagnostic: TL LCD_CONTROL (cmd 64) with `mode` (1 show JPEG, 3 AVI,
    /// 4 app sync, 5 settings, 6 test). Returns the reply, if any.
    pub fn tl_lcd_control(&mut self, mode: u8, brightness: u8) -> Result<Vec<u8>> {
        let hid = self.tl_hid.as_ref().context("not a TL LCD")?;
        let mut payload = [0u8; 11];
        payload[0] = mode;
        payload[4] = brightness;
        payload[5] = 30;
        let mut pkt = [0u8; 512];
        pkt[0] = 0x02;
        pkt[1] = 64;
        pkt[5] = payload.len() as u8;
        pkt[10] = payload.len() as u8;
        pkt[11..22].copy_from_slice(&payload);
        let mut dev = hid.lock();
        dev.read_flush();
        dev.write(&pkt).map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut buf = [0u8; 64];
        let n = dev.read_timeout(&mut buf, 1000).unwrap_or(0);
        Ok(buf[..n].to_vec())
    }

    /// Diagnostic: current TL mode from the handshake (cmd 60).
    pub fn tl_mode(&mut self) -> Result<Vec<u8>> {
        let hid = self.tl_hid.as_ref().context("not a TL LCD")?;
        let mut pkt = [0u8; 512];
        pkt[0] = 0x02;
        pkt[1] = 60;
        let mut dev = hid.lock();
        dev.read_flush();
        dev.write(&pkt).map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut buf = [0u8; 64];
        let n = dev.read_timeout(&mut buf, 1000).unwrap_or(0);
        Ok(buf[..n.min(16)].to_vec())
    }

    pub fn show_jpeg(&mut self, jpeg: &[u8]) -> Result<()> {
        let name = self.info.name.clone();
        let lcd = self.inner.lcd.as_mut().with_context(|| format!("{name} has no LCD"))?;
        if let Some(hid) = &self.tl_hid {
            drain(hid, 0);
        }
        let mut attempt = 1;
        loop {
            let result = lcd.send_static_frame(jpeg);
            if let Some(hid) = &self.tl_hid {
                // Collect the "show JPEG" reply upstream stopped waiting for.
                drain(hid, 1000);
            }
            match result {
                // Upstream ignores a late reply to its "show JPEG" command; it then
                // sits in the HID buffer and the next frame reads it as its first
                // ack ("ack mismatch, expected 0x41 got 0x40"). That failed read
                // consumed the stale reply, so an immediate retry succeeds.
                Err(e) if attempt < STALE_ACK_RETRIES && is_stale_ack(&e) => {
                    tracing::info!("{name}: stale LCD ack, retrying frame ({attempt})");
                    attempt += 1;
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                other => return other,
            }
        }
    }

    // ── Control ────────────────────────────────────────────────────────

    fn fan(&self) -> Result<&dyn lianli_devices::traits::FanDevice> {
        self.inner
            .fan
            .as_deref()
            .with_context(|| format!("{} has no fan control", self.info.name))
    }

    pub fn is_ready(&self) -> bool {
        self.inner.fan.as_ref().is_none_or(|f| f.is_ready_for_control())
    }

    /// Coolant temperature, if fresh (< 5 s old).
    pub fn coolant_c(&self) -> Option<f32> {
        self.inner.fan.as_ref()?.poll_coolant_temp()
    }

    /// Hand speed control to software (disables the hub's motherboard-PWM
    /// follow mode on `port`). Call once before driving a port.
    pub fn take_port(&self, port: u8) -> Result<()> {
        let fan = self.fan()?;
        if fan.supports_mb_sync() {
            fan.set_mb_rpm_sync(port, false)?;
        }
        Ok(())
    }

    /// Give a port back to motherboard-PWM follow mode.
    pub fn release_port(&self, port: u8) -> Result<()> {
        let fan = self.fan()?;
        if fan.supports_mb_sync() {
            fan.set_mb_rpm_sync(port, true)?;
        }
        Ok(())
    }

    /// Tell an AIO that software owns cooling (stops its own fallback logic).
    pub fn set_software_cooling(&self, active: bool) -> Result<()> {
        self.fan()?.set_software_cooling_active(active);
        Ok(())
    }

    /// Set every fan on a controller port. `percent` 0..=100.
    pub fn set_port_percent(&self, port: u8, percent: f32) -> Result<()> {
        let fan = self.fan()?;
        fan.set_fan_speed(port, to_duty(percent, fan.stop_pwm()))
    }

    /// Set the AIO's own fan header. `percent` 0..=100.
    pub fn set_aio_fan_percent(&self, percent: f32) -> Result<()> {
        let fan = self.fan()?;
        fan.set_fan_speed(0, to_duty(percent, fan.stop_pwm()))
    }

    /// Set the pump as percent of its RPM range (vendor RPM→PWM mapping).
    pub fn set_pump_percent(&self, percent: f32) -> Result<()> {
        let fan = self.fan()?;
        if !fan.has_pump_control() {
            anyhow::bail!("{} has no pump control", self.info.name);
        }
        fan.set_pump_curve_percent(0, percent.clamp(0.0, 100.0))
    }
}

/// Percent → upstream duty byte (0..=255). Rounds up so the firmware's
/// `duty*100/255` lands back on the requested percent. 0 maps to the
/// device's "stop" PWM, as upstream's daemon does.
fn to_duty(percent: f32, stop_pwm: u8) -> u8 {
    let p = percent.clamp(0.0, 100.0);
    if p <= 0.0 {
        return stop_pwm;
    }
    (p * 255.0 / 100.0).ceil().min(255.0) as u8
}

#[cfg(test)]
mod tests {
    #[test]
    fn duty_round_trips_through_firmware_percent() {
        for p in 1..=100u32 {
            let d = super::to_duty(p as f32, 1) as u32;
            assert_eq!(d * 100 / 255, p, "percent {p}");
        }
        assert_eq!(super::to_duty(0.0, 1), 1);
    }
}

#[cfg(test)]
mod tl_packet_tests {
    #[test]
    fn matches_upstream_layout() {
        let p = super::tl_packet(0x48, 0x10000, 0x0102, &[0xab; 501]);
        assert_eq!(&p[..11], &[2, 0x48, 0, 1, 0, 0, 0, 1, 2, 1, 245]);
        assert_eq!(&p[11..], &[0xab; 501]);
    }
}
