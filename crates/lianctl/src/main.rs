mod render;

use std::time::Duration;

use anyhow::Result;
use clap::{Parser, Subcommand};
use lianctl_core::{self as core, Kind};

#[derive(Parser)]
#[command(name = "lianctl", version, about = "Lian Li cooling/RGB/LCD control for Linux")]
struct Cli {
    /// Print JSON instead of a table.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List supported devices on the bus (does not open them).
    List,
    /// Open every device, read identity and telemetry. Changes no settings.
    Probe,
    /// Show "port-fan" numbers on every fan LCD to map them physically.
    Identify {
        /// Also save the rendered cards as JPEGs in this directory.
        #[arg(long)]
        save: Option<std::path::PathBuf>,
    },
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "warn".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    match cli.cmd {
        Cmd::List => list(cli.json),
        Cmd::Probe => probe(cli.json),
        Cmd::Identify { save } => identify(save),
    }
}

fn kind_label(k: Kind) -> &'static str {
    match k {
        Kind::Aio => "AIO",
        Kind::FanController => "fan-ctrl",
        Kind::FanLcd => "fan-lcd",
        Kind::Other => "other",
    }
}

fn list(json: bool) -> Result<()> {
    let devices = core::discover()?;
    if json {
        println!("{}", serde_json::to_string_pretty(&devices)?);
        return Ok(());
    }
    println!("{:<9} {:<10} {:<14} {}", "KIND", "VID:PID", "USB PATH", "NAME");
    for d in &devices {
        println!(
            "{:<9} {:04x}:{:04x}  {:<14} {}",
            kind_label(d.kind), d.vid, d.pid, d.usb_path, d.name
        );
    }
    println!("\n{} device(s)", devices.len());
    Ok(())
}

fn probe(json: bool) -> Result<()> {
    let mut devices = core::discover()?;
    core::identify_fan_lcds(&mut devices);

    let mut report = Vec::new();
    for info in devices {
        let label = format!("{} [{}]", info.name, info.usb_path);
        match core::open(info) {
            Ok(dev) => {
                let ready = dev.wait_ready(Duration::from_secs(25));
                let t = dev.telemetry();
                if !json {
                    print_device(&dev, ready, &t);
                }
                report.push(serde_json::json!({
                    "device": dev.info, "model": dev.model_name(),
                    "ready": ready, "telemetry": t,
                }));
            }
            Err(e) => {
                if !json {
                    println!("✗ {label}\n    error: {e:#}\n");
                }
                report.push(serde_json::json!({ "device": label, "error": format!("{e:#}") }));
            }
        }
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    }
    Ok(())
}

fn print_device(dev: &core::Device, ready: bool, t: &core::Telemetry) {
    let i = &dev.info;
    println!(
        "✓ {} — {} [{}]{}",
        kind_label(i.kind),
        dev.model_name(),
        i.usb_path,
        if ready { "" } else { "  (init not finished)" }
    );
    if let Some(fw) = &t.firmware {
        println!("    firmware : {fw}");
    }
    if let Some((port, idx)) = i.chain_slot {
        println!("    chain    : port {port}, index {idx}");
    }
    if !t.fan_rpm.is_empty() {
        println!("    fan rpm  : {:?}", t.fan_rpm);
    }
    if let Some(p) = t.pump_rpm {
        println!("    pump rpm : {p}");
    }
    if let Some(c) = t.coolant_c {
        println!("    coolant  : {c:.1} °C");
    }
    if let Some(l) = &t.lcd {
        println!("    lcd      : {}x{} @ {} fps max", l.width, l.height, l.max_fps);
    }
    if !t.fan_ports.is_empty() {
        let p: Vec<String> = t.fan_ports.iter().map(|(p, n)| format!("port {p}: {n} fan(s)")).collect();
        println!("    ports    : {}", p.join(", "));
    }
    if !t.rgb_zones.is_empty() {
        println!("    rgb zones: {}", t.rgb_zones.len());
    }
    println!();
}

fn identify(save: Option<std::path::PathBuf>) -> Result<()> {
    let font = render::load_font()?;
    let mut devices = core::discover()?;
    core::identify_fan_lcds(&mut devices);
    let mut lcds: Vec<_> = devices.into_iter().filter(|d| d.kind == Kind::FanLcd).collect();
    lcds.sort_by_key(|d| d.chain_slot);
    if lcds.is_empty() {
        anyhow::bail!("no fan LCDs found");
    }
    if let Some(dir) = &save {
        std::fs::create_dir_all(dir)?;
    }
    for info in lcds {
        let Some((port, index)) = info.chain_slot else {
            println!("? {} [{}]: chain position unknown, skipped", info.name, info.usb_path);
            continue;
        };
        let fan = index + 1;
        let path = info.usb_path.clone();
        let mut dev = core::open(info)?;
        let size = dev.lcd_size().unwrap_or((400, 400));
        let jpeg = render::identify_card(size, &font, port, fan)?;
        if let Some(dir) = &save {
            std::fs::write(dir.join(format!("port{port}-fan{fan}.jpg")), &jpeg)?;
        }
        dev.show_jpeg(&jpeg)?;
        println!("✓ porta {port}, fan {fan}  →  ecrã [{path}] mostra \"{port}-{fan}\"");
    }
    Ok(())
}
