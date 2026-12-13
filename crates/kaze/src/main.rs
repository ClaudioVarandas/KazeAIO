mod images;

use std::time::Duration;

use anyhow::Result;
use clap::{Parser, Subcommand};
use kaze_core::{self as core, Kind};

#[derive(Parser)]
#[command(name = "kaze", version, about = "Lian Li cooling/RGB/LCD control for Linux")]
struct Cli {
    /// Print JSON instead of a table.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Manage screen images (/var/lib/kaze/images).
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
    /// Show the active fan profile, or switch to another (remembered).
    Profile { name: Option<String> },
    /// Every fan and the pump at 100% for a while (e.g. 10m, 90s, 1h), then
    /// back to the profile. `off` cancels.
    Boost { duration: String },
    /// Last 30 min of sensor readings (one sample every 5 s), as JSON.
    History,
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
        /// Don't keep a copy of the original in /var/lib/kaze/originals.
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
    // Die quietly on a closed pipe (`kaze status | head`) instead of panicking.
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
    if matches!(cli.cmd, Cmd::Probe | Cmd::Identify { save: Some(_) }) && core::ipc::daemon_running() {
        anyhow::bail!(
            "kazed is running and owns the devices. Use `kaze status`, or stop it first: \
             systemctl --user stop kazed"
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
        Cmd::Profile { name: None } => profile_show(),
        Cmd::History => match core::ipc::request(&core::ipc::Request::History)? {
            core::ipc::Response::History(h) => {
                println!("{}", serde_json::to_string(&h)?);
                Ok(())
            }
            core::ipc::Response::Error { message } => anyhow::bail!("{message}"),
            _ => anyhow::bail!("unexpected reply"),
        },
        Cmd::Profile { name: Some(name) } => send(&core::ipc::Request::Profile { name }),
        Cmd::Boost { duration } => send(&core::ipc::Request::Boost { seconds: parse_duration(&duration)? }),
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
    // kazed owns the screens while it runs: ask it, instead of fighting it.
    if save.is_none() {
        match core::ipc::request(&core::ipc::Request::IdentifyScreens { seconds: 30 }) {
            Ok(core::ipc::Response::Ok { message }) => {
                println!("✓ {message}: each screen shows \"port-fan\" on its port's colour");
                return Ok(());
            }
            Ok(core::ipc::Response::Error { message }) => anyhow::bail!("{message}"),
            _ => {} // no daemon: drive the screens directly
        }
    }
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
        Response::History(_) | Response::Curves(_) | Response::Screens { .. } | Response::Rgb { .. } => {
            anyhow::bail!("unexpected reply")
        }
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&st)?);
        return Ok(());
    }
    let up = st.uptime_s;
    println!(
        "kazed {} · {} · up {}h{:02}m · {}{}",
        st.version,
        if st.phase.is_empty() { "running" } else { &st.phase },
        up / 3600,
        up % 3600 / 60,
        st.config,
        if st.dry_run { " · DRY RUN" } else { "" }
    );
    if let Some(p) = &st.profile {
        let boost = st.boost_left_s.map(|l| format!(" · BOOST {} left", fmt_left(l))).unwrap_or_default();
        println!("profile: {p}{boost}");
    } else if let Some(l) = st.boost_left_s {
        println!("BOOST {} left", fmt_left(l));
    }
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
    send(&core::ipc::Request::Reload)
}

/// Send a state-changing request; print the daemon's answer.
fn send(req: &core::ipc::Request) -> Result<()> {
    use core::ipc::Response;
    match core::ipc::request(req)? {
        Response::Ok { message } => {
            println!("✓ {message}");
            Ok(())
        }
        Response::Error { message } => anyhow::bail!("{message}"),
        Response::Status(_) | Response::History(_) | Response::Curves(_) | Response::Screens { .. } | Response::Rgb { .. } => {
            anyhow::bail!("unexpected reply")
        }
    }
}

fn profile_show() -> Result<()> {
    use core::ipc::{Request, Response};
    let Response::Status(st) = core::ipc::request(&Request::Status)? else {
        anyhow::bail!("unexpected reply");
    };
    if st.profiles.is_empty() {
        println!("no profiles defined in {}", st.config);
        return Ok(());
    }
    for p in &st.profiles {
        let mark = if st.profile.as_deref() == Some(p.as_str()) { "●" } else { " " };
        println!("{mark} {p}");
    }
    if let Some(left) = st.boost_left_s {
        println!("\nboost: {} left", fmt_left(left));
    }
    Ok(())
}

fn fmt_left(s: u64) -> String {
    if s >= 60 { format!("{}m{:02}s", s / 60, s % 60) } else { format!("{s}s") }
}

/// "10m", "90s", "1h", "2h30m", "45" (seconds), "off".
fn parse_duration(s: &str) -> Result<u64> {
    let s = s.trim().to_ascii_lowercase();
    if matches!(s.as_str(), "off" | "stop" | "cancel" | "0") {
        return Ok(0);
    }
    if let Ok(n) = s.parse::<u64>() {
        return Ok(n);
    }
    let (mut total, mut num) = (0u64, String::new());
    for c in s.chars() {
        if c.is_ascii_digit() {
            num.push(c);
            continue;
        }
        let n: u64 = num.parse().map_err(|_| anyhow::anyhow!("bad duration '{s}' (try 10m, 90s, 1h)"))?;
        num.clear();
        total += n * match c {
            'h' => 3600,
            'm' => 60,
            's' => 1,
            _ => anyhow::bail!("bad duration '{s}' (try 10m, 90s, 1h)"),
        };
    }
    anyhow::ensure!(num.is_empty() && total > 0, "bad duration '{s}' (try 10m, 90s, 1h)");
    Ok(total)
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

#[cfg(test)]
mod tests {
    use super::parse_duration;

    #[test]
    fn durations() {
        assert_eq!(parse_duration("10m").unwrap(), 600);
        assert_eq!(parse_duration("90s").unwrap(), 90);
        assert_eq!(parse_duration("1h").unwrap(), 3600);
        assert_eq!(parse_duration("2h30m").unwrap(), 9000);
        assert_eq!(parse_duration("45").unwrap(), 45);
        assert_eq!(parse_duration("off").unwrap(), 0);
        assert!(parse_duration("10x").is_err());
        assert!(parse_duration("m").is_err());
        assert!(parse_duration("10m5").is_err());
    }
}
