mod images;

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
    /// Manage screen images (/var/lib/lianctl/images).
    Images {
        #[command(subcommand)]
        cmd: ImagesCmd,
    },
    /// List supported devices on the bus (does not open them).
    List,
    /// Open every device, read identity and telemetry. Changes no settings.
    Probe,
    /// Render what a screen would show into a JPEG file (no device access).
    Preview {
        /// Source image.
        image: std::path::PathBuf,
        /// Output JPEG.
        #[arg(short, long, default_value = "preview.jpg")]
        out: std::path::PathBuf,
        /// Screen side in pixels (AIO 480, fan 400).
        #[arg(long, default_value_t = 480)]
        size: u32,
        /// HUD line as LABEL=VALUE (repeatable), e.g. --hud "LIQ=32.1°".
        #[arg(long)]
        hud: Vec<String>,
    },
    /// Live temperatures, speeds and RPM from the running daemon.
    Status,
    /// Make the daemon re-read its config file (no restart, no speed jumps).
    Reload,
    /// Show "port-fan" numbers on every fan LCD to map them physically.
    Identify {
        /// Also save the rendered cards as JPEGs in this directory.
        #[arg(long)]
        save: Option<std::path::PathBuf>,
    },
}

#[derive(Subcommand)]
enum ImagesCmd {
    /// Prepare images for the screens (480×480) and add them.
    Add {
        files: Vec<std::path::PathBuf>,
        /// Part of the photo kept by the square crop.
        #[arg(long, value_enum, default_value_t = AlignArg::Center)]
        align: AlignArg,
        /// Don't keep a copy of the original in /var/lib/lianctl/originals.
        #[arg(long)]
        no_original: bool,
    },
    /// List the images the screens rotate through.
    List,
    /// Remove images (and their saved originals) by file name.
    Rm { names: Vec<String> },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum AlignArg {
    Center,
    Top,
    Bottom,
    Left,
    Right,
}

impl From<AlignArg> for core::render::Align {
    fn from(a: AlignArg) -> Self {
        use core::render::Align;
        match a {
            AlignArg::Center => Align::Center,
            AlignArg::Top => Align::Top,
            AlignArg::Bottom => Align::Bottom,
            AlignArg::Left => Align::Left,
            AlignArg::Right => Align::Right,
        }
    }
}

fn main() -> Result<()> {
    // Die quietly on a closed pipe (`lianctl status | head`) instead of panicking.
    // SAFETY: restoring the default disposition before any threads exist.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "warn".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    if matches!(cli.cmd, Cmd::Probe | Cmd::Identify { .. }) && core::ipc::daemon_running() {
        anyhow::bail!(
            "lianctld is running and owns the devices. Use `lianctl status`, or stop it first: \
             systemctl --user stop lianctld"
        );
    }
    match cli.cmd {
        Cmd::Preview { image, out, size, hud } => preview(&image, &out, size, &hud),
        Cmd::Images { cmd } => match cmd {
            ImagesCmd::Add { files, align, no_original } => {
                anyhow::ensure!(!files.is_empty(), "give one or more image files");
                images::add(&files, align.into(), !no_original)
            }
            ImagesCmd::List => images::list(),
            ImagesCmd::Rm { names } => images::rm(&names),
        },
        Cmd::Status => status(cli.json),
        Cmd::Reload => reload(),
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
    let font = core::render::load_font()?;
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
        let jpeg = core::render::identify_card(size, &font, port, fan)?;
        if let Some(dir) = &save {
            std::fs::write(dir.join(format!("port{port}-fan{fan}.jpg")), &jpeg)?;
        }
        dev.show_jpeg(&jpeg)?;
        println!("✓ porta {port}, fan {fan}  →  ecrã [{path}] mostra \"{port}-{fan}\"");
    }
    Ok(())
}

fn status(json: bool) -> Result<()> {
    use core::ipc::{Request, Response};
    let st = match core::ipc::request(&Request::Status)? {
        Response::Status(s) => s,
        Response::Error { message } => anyhow::bail!("{message}"),
        Response::Ok { message } => anyhow::bail!("unexpected reply: {message}"),
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&st)?);
        return Ok(());
    }
    let up = st.uptime_s;
    println!(
        "lianctld {} · {} · up {}h{:02}m · {}{}",
        st.version,
        if st.phase.is_empty() { "running" } else { &st.phase },
        up / 3600,
        up % 3600 / 60,
        st.config,
        if st.dry_run { " · DRY RUN" } else { "" }
    );
    if st.resumes + st.reopens > 0 {
        println!("resumes: {} · device reopens: {}", st.resumes, st.reopens);
    }
    println!("\nSENSORS");
    for s in &st.sensors {
        let v = match s.celsius {
            Some(c) => format!("{c:5.1} °C"),
            None => "   lost ".into(),
        };
        let raw = s.raw.map(|r| format!("raw {r:.1}")).unwrap_or_default();
        println!("  {:<10} {v}  {:<9} {}", s.name, raw, s.source);
    }
    println!("\nOUTPUTS");
    println!("  {:<10} {:<9} {:>5}  {:<18} {}", "NAME", "TARGET", "%", "RPM", "CURVES (* = in control)");
    for o in &st.outputs {
        let target = match o.target {
            core::config::Target::TlPort { port } => format!("tl:{port}"),
            core::config::Target::AioFan => "aio-fan".into(),
            core::config::Target::AioPump => "aio-pump".into(),
        };
        let pct = o.percent.map(|p| format!("{p:.0}%")).unwrap_or_else(|| "-".into());
        let rpm = o.rpm.iter().map(u16::to_string).collect::<Vec<_>>().join(" ");
        let top = o.curves.iter().map(|c| c.percent).fold(f32::MIN, f32::max);
        let curves = o
            .curves
            .iter()
            .map(|c| {
                let mark = if o.curves.len() > 1 && c.percent == top { "*" } else { "" };
                format!("{}{mark} {:.0}% ({})", c.name, c.percent, c.sensor)
            })
            .collect::<Vec<_>>()
            .join(" · ");
        let fail = if o.write_failures > 0 {
            format!("  ⚠ {} write failures", o.write_failures)
        } else {
            String::new()
        };
        println!("  {:<10} {:<9} {:>5}  {:<18} {curves}{fail}", o.name, target, pct, rpm);
    }
    Ok(())
}

fn reload() -> Result<()> {
    use core::ipc::{Request, Response};
    match core::ipc::request(&Request::Reload)? {
        Response::Ok { message } => {
            println!("✓ {message}");
            Ok(())
        }
        Response::Error { message } => anyhow::bail!("reload failed: {message}"),
        Response::Status(_) => anyhow::bail!("unexpected reply"),
    }
}

fn preview(image: &std::path::Path, out: &std::path::Path, size: u32, hud: &[String]) -> Result<()> {
    let mut img = core::render::load_square(image, size)?;
    let lines: Vec<(String, String)> = hud
        .iter()
        .map(|h| match h.split_once('=') {
            Some((l, v)) => (l.to_string(), v.to_string()),
            None => (String::new(), h.clone()),
        })
        .collect();
    if !lines.is_empty() {
        core::render::draw_hud(&mut img, &core::render::load_font()?, &lines);
    }
    let (q, limit) = if size >= 480 {
        (85, core::render::AIO_LCD_MAX_BYTES)
    } else {
        (90, core::render::FAN_LCD_MAX_BYTES)
    };
    std::fs::write(out, core::render::encode_for_screen(&img, q, limit)?)?;
    println!("wrote {} ({size}x{size})", out.display());
    Ok(())
}
