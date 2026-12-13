//! kazed — drives Lian Li fans and pump from temperature curves.

mod control;
mod ipc;
mod screens;
mod sensors;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};

use anyhow::{bail, Context, Result};
use clap::Parser;
use kaze_core::config::{Config, DEFAULT_CONFIG};
use kaze_core::ipc::Status;
use tracing::{error, info};

use control::{Controller, Hardware};

#[derive(Parser)]
#[command(name = "kazed", version, about = "Lian Li fan/pump curve daemon")]
struct Args {
    /// Config file (default: $XDG_CONFIG_HOME/kaze/config.toml).
    #[arg(long)]
    config: Option<PathBuf>,
    /// Control socket (default: $XDG_RUNTIME_DIR/kaze.sock; the system
    /// service uses /run/kaze/kaze.sock).
    #[arg(long)]
    socket: Option<PathBuf>,
    /// Read sensors and compute speeds, but never write to the hardware.
    #[arg(long)]
    dry_run: bool,
    /// Like --dry-run, and never open any device (safe next to a running
    /// daemon). AIO-based sensors then read as lost.
    #[arg(long)]
    offline: bool,
    /// Write the default config if none exists, then exit.
    #[arg(long)]
    init: bool,
    /// Print the default config to stdout and exit.
    #[arg(long)]
    print_default_config: bool,
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,lianli_devices=warn,lianli_transport=error".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    if let Err(e) = run(Args::parse()) {
        error!("{e:#}");
        std::process::exit(1);
    }
}

fn run(args: Args) -> Result<()> {
    if args.print_default_config {
        print!("{DEFAULT_CONFIG}");
        return Ok(());
    }
    let path = args.config.clone().unwrap_or_else(Config::default_path);
    if args.init {
        if path.exists() {
            bail!("{} already exists, not overwriting", path.display());
        }
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(&path, DEFAULT_CONFIG)?;
        println!("wrote {}", path.display());
        return Ok(());
    }
    let cfg = Config::load(&path).with_context(|| {
        "no usable config (create one with `kazed --init`)".to_string()
    })?;
    let mode = if args.offline { " — OFFLINE" } else if args.dry_run { " — DRY RUN" } else { "" };
    info!("config {}{mode}", path.display());

    let stop = install_signal_thread()?;

    // Claim the socket first: refuses to start next to a running daemon,
    // before touching any device.
    let status = Arc::new(Mutex::new(Status {
        version: env!("CARGO_PKG_VERSION").into(),
        phase: "starting".into(),
        config: path.display().to_string(),
        dry_run: args.dry_run || args.offline,
        ..Default::default()
    }));
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let socket = args.socket.clone().unwrap_or_else(kaze_core::ipc::socket_path);
    let history = Arc::new(Mutex::new(kaze_core::ipc::History::default()));
    let _socket = ipc::serve(&socket, Arc::clone(&status), Arc::clone(&history), cmd_tx)?;
    let status_for_screens = Arc::clone(&status);

    let dry_run = args.dry_run || args.offline;
    let hw = if args.offline {
        info!("offline: not opening any device");
        Hardware::offline()
    } else {
        Hardware::open(&cfg, &stop)?
    };
    let config_path = path.display().to_string();
    // systemd sets STATE_DIRECTORY (StateDirectory=kaze); otherwise keep
    // the state next to the config.
    let state_dir = std::env::var_os("STATE_DIRECTORY")
        .map(PathBuf::from)
        .or_else(|| path.parent().map(|p| p.to_path_buf()))
        .unwrap_or_default();
    let state_path =
        state_dir.join(if std::env::var_os("STATE_DIRECTORY").is_some() { "state.json" } else { "kaze-state.json" });
    let mut ctl = Controller::new(&cfg, hw, dry_run, config_path, state_path, status)?;
    ctl.attach_history(history);
    ctl.start()?;
    // Always started (idle without screens) so `reload` can add some later.
    if !dry_run {
        let (aio_tx, aio_rx) = mpsc::channel();
        let (scr_tx, scr_rx) = mpsc::channel();
        let startup_path = state_dir.join("startup-images.json");
        screens::spawn(cfg.screens.clone(), startup_path, Arc::clone(&status_for_screens), aio_tx, scr_rx, Arc::clone(&stop))?;
        ctl.attach_screens(aio_rx, scr_tx);
    }
    let result = ctl.run(&stop, &cmd_rx);
    ctl.shutdown();
    result
}

/// Block SIGINT/SIGTERM in every thread (driver I/O threads inherit the
/// mask, so a signal can't interrupt a USB read with EINTR) and take them
/// synchronously on one dedicated thread instead. Must run before any
/// device is opened.
fn install_signal_thread() -> Result<Arc<AtomicBool>> {
    // SAFETY: plain libc signal-set manipulation on local storage.
    let set = unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGTERM);
        let rc = libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        if rc != 0 {
            bail!("pthread_sigmask failed: {rc}");
        }
        set
    };
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    std::thread::Builder::new().name("signals".into()).spawn(move || loop {
        let mut sig = 0;
        // SAFETY: `set` is a valid, initialised sigset owned by this closure.
        if unsafe { libc::sigwait(&set, &mut sig) } == 0 {
            info!("received signal {sig}");
            flag.store(true, Ordering::Relaxed);
        }
    })?;
    Ok(stop)
}
