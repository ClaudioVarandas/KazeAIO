//! Unix-socket server. Status is served from the last published snapshot;
//! commands that change state are forwarded to the control loop.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use kaze_core::ipc::{CurvesInfo, History, Request, Response, Status};
use tracing::{debug, info, warn};

/// Work for the control loop; the reply carries Ok(message) or Err(message).
pub type Reply = Sender<Result<String, String>>;

/// Requests the control loop must handle (they touch its state).
pub enum Command {
    Reload(Reply),
    Profile(String, Reply),
    Boost(u64, Reply),
    Curves(Sender<Result<CurvesInfo, String>>),
    SetCurve { profile: Option<String>, curve: String, points: Vec<[f32; 2]>, reply: Reply },
    Screens(Sender<Result<Vec<kaze_core::config::ScreenCfg>, String>>),
    SetScreen(Box<kaze_core::config::ScreenCfg>, Reply),
    RemoveScreen(kaze_core::config::ScreenTarget, Reply),
    Rgb(Sender<Result<Vec<kaze_core::config::RgbCfg>, String>>),
    SetRgb(kaze_core::config::RgbCfg, Reply),
    IdentifyScreens(u64, Reply),
}

/// Removes the socket file when dropped (normal daemon exit).
pub struct SocketGuard(PathBuf);

impl Drop for SocketGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub fn serve(
    path: &Path,
    status: Arc<Mutex<Status>>,
    history: Arc<Mutex<History>>,
    commands: Sender<Command>,
) -> Result<SocketGuard> {
    if path.exists() {
        if UnixStream::connect(path).is_ok() {
            bail!("another kazed is already running ({})", path.display());
        }
        std::fs::remove_file(path).context("removing stale socket")?;
    }
    let listener =
        UnixListener::bind(path).with_context(|| format!("binding {}", path.display()))?;
    // 0660: owner + group. User mode sits in the 0700 XDG runtime dir; the
    // system service's /run/kaze is group `kaze`, so members can query.
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660))?;
    info!("listening on {}", path.display());

    std::thread::Builder::new().name("ipc".into()).spawn(move || {
        for conn in listener.incoming() {
            match conn {
                Ok(stream) => {
                    if let Err(e) = handle(stream, &status, &history, &commands) {
                        debug!("ipc client: {e:#}");
                    }
                }
                Err(e) => warn!("ipc accept: {e}"),
            }
        }
    })?;
    Ok(SocketGuard(path.to_path_buf()))
}

fn handle(
    stream: UnixStream,
    status: &Mutex<Status>,
    history: &Mutex<History>,
    commands: &Sender<Command>,
) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut line = String::new();
    BufReader::new(&stream).take(64 * 1024).read_line(&mut line)?;

    let resp = match serde_json::from_str::<Request>(&line) {
        Err(e) => Response::Error { message: format!("bad request: {e}") },
        Ok(Request::Status) => Response::Status(status.lock().unwrap().clone()),
        Ok(Request::History) => Response::History(history.lock().unwrap().clone()),
        Ok(Request::Reload) => ask(commands, Command::Reload),
        Ok(Request::Profile { name }) => ask(commands, |tx| Command::Profile(name, tx)),
        Ok(Request::Boost { seconds }) => ask(commands, |tx| Command::Boost(seconds, tx)),
        Ok(Request::SetCurve { profile, curve, points }) => {
            ask(commands, |reply| Command::SetCurve { profile, curve, points, reply })
        }
        Ok(Request::IdentifyScreens { seconds }) => ask(commands, |tx| Command::IdentifyScreens(seconds, tx)),
        Ok(Request::SetScreen { screen }) => ask(commands, |reply| Command::SetScreen(screen, reply)),
        Ok(Request::RemoveScreen { target }) => ask(commands, |reply| Command::RemoveScreen(target, reply)),
        Ok(Request::SetRgb { rgb }) => ask(commands, |reply| Command::SetRgb(rgb, reply)),
        Ok(Request::Rgb) => match fetch(commands, Command::Rgb) {
            Ok(rgb) => Response::Rgb { rgb },
            Err(message) => Response::Error { message },
        },
        Ok(Request::Screens) => match fetch(commands, Command::Screens) {
            Ok(screens) => Response::Screens { screens },
            Err(message) => Response::Error { message },
        },
        Ok(Request::Curves) => {
            let (tx, rx) = mpsc::channel();
            if commands.send(Command::Curves(tx)).is_err() {
                Response::Error { message: "control loop is not running".into() }
            } else {
                match rx.recv_timeout(Duration::from_secs(8)) {
                    Ok(Ok(info)) => Response::Curves(info),
                    Ok(Err(message)) => Response::Error { message },
                    Err(_) => Response::Error { message: "daemon did not answer in time".into() },
                }
            }
        }
    };
    let mut out = serde_json::to_string(&resp)?;
    out.push('\n');
    (&stream).write_all(out.as_bytes())?;
    Ok(())
}

/// Ask the control loop for data.
fn fetch<T>(commands: &Sender<Command>, make: impl FnOnce(Sender<Result<T, String>>) -> Command) -> Result<T, String> {
    let (tx, rx) = mpsc::channel();
    commands.send(make(tx)).map_err(|_| "control loop is not running".to_string())?;
    rx.recv_timeout(Duration::from_secs(8)).map_err(|_| "daemon did not answer in time".to_string())?
}

/// Hand a request to the control loop and wait for its answer.
fn ask(commands: &Sender<Command>, make: impl FnOnce(Reply) -> Command) -> Response {
    let (tx, rx) = mpsc::channel();
    if commands.send(make(tx)).is_err() {
        return Response::Error { message: "control loop is not running".into() };
    }
    match rx.recv_timeout(Duration::from_secs(8)) {
        Ok(Ok(message)) => Response::Ok { message },
        Ok(Err(message)) => Response::Error { message },
        Err(_) => Response::Error { message: "daemon did not answer in time".into() },
    }
}
