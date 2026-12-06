//! Daemon ⇄ CLI protocol: one JSON request line, one JSON response line,
//! over a Unix socket in `$XDG_RUNTIME_DIR` (mode 0600).

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::Target;

/// Socket of the system-wide daemon (systemd `RuntimeDirectory=lianctl`).
pub const SYSTEM_SOCKET: &str = "/run/lianctl/lianctl.sock";

/// Per-user daemon socket (the default when `lianctld` runs as a user service).
pub fn socket_path() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) => PathBuf::from(dir).join("lianctl.sock"),
        // SAFETY: getuid has no preconditions.
        None => PathBuf::from(format!("/tmp/lianctl-{}.sock", unsafe { libc::getuid() })),
    }
}

/// Where a client looks, in order: `$LIANCTL_SOCKET`, the user socket, the system socket.
pub fn client_candidates() -> Vec<PathBuf> {
    if let Some(p) = std::env::var_os("LIANCTL_SOCKET") {
        return vec![PathBuf::from(p)];
    }
    vec![socket_path(), PathBuf::from(SYSTEM_SOCKET)]
}

fn connect() -> Result<UnixStream> {
    let mut errors = Vec::new();
    for path in client_candidates() {
        match UnixStream::connect(&path) {
            Ok(s) => return Ok(s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => anyhow::bail!(
                "no permission for {} — add yourself to the `lianctl` group and log in again",
                path.display()
            ),
            Err(e) => errors.push(format!("{}: {e}", path.display())),
        }
    }
    if errors.is_empty() {
        anyhow::bail!("lianctld is not running (no socket found)");
    }
    anyhow::bail!("lianctld not reachable: {}", errors.join("; "))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    Status,
    /// Re-read the config file and apply it without restarting.
    Reload,
    /// Switch curve profile (remembered across restarts).
    Profile { name: String },
    /// Every output to 100% for `seconds`, then back to the profile. 0 cancels.
    Boost { seconds: u64 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Status(Status),
    Ok { message: String },
    Error { message: String },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Status {
    pub version: String,
    /// "starting", "running", or "reopening <device>".
    #[serde(default)]
    pub phase: String,
    pub uptime_s: u64,
    pub config: String,
    pub dry_run: bool,
    /// Suspend/resume cycles seen.
    #[serde(default)]
    pub resumes: u32,
    /// Times the devices had to be reopened.
    #[serde(default)]
    pub reopens: u32,
    pub sensors: Vec<SensorStatus>,
    pub outputs: Vec<OutputStatus>,
    /// Active profile (None: curves as written, no profiles defined).
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub profiles: Vec<String>,
    /// Seconds of boost left.
    #[serde(default)]
    pub boost_left_s: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SensorStatus {
    pub name: String,
    pub source: String,
    /// Smoothed value the curves use.
    pub celsius: Option<f32>,
    /// Last raw reading.
    pub raw: Option<f32>,
    pub lost: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputStatus {
    pub name: String,
    pub target: Target,
    /// Percent being sent (after hysteresis/ramps).
    pub percent: Option<f32>,
    /// What each curve asks for right now; the output follows the max.
    pub curves: Vec<CurveDemand>,
    pub rpm: Vec<u16>,
    pub write_failures: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CurveDemand {
    pub name: String,
    pub sensor: String,
    pub percent: f32,
}

/// Send one request to the running daemon.
pub fn request(req: &Request) -> Result<Response> {
    let mut stream = connect()?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut line = serde_json::to_string(req)?;
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    let mut resp = String::new();
    BufReader::new(stream).read_line(&mut resp).context("reading daemon reply")?;
    serde_json::from_str(&resp).context("parsing daemon reply")
}

/// True if a daemon answers on the socket.
pub fn daemon_running() -> bool {
    client_candidates().iter().any(|p| UnixStream::connect(p).is_ok() || p.exists() && is_live(p))
}

/// A socket we can't open (permissions) still means a daemon owns the devices.
fn is_live(p: &std::path::Path) -> bool {
    matches!(UnixStream::connect(p), Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_format_is_stable() {
        assert_eq!(serde_json::to_string(&Request::Reload).unwrap(), r#"{"cmd":"reload"}"#);
        assert_eq!(
            serde_json::to_string(&Request::Profile { name: "silent".into() }).unwrap(),
            r#"{"cmd":"profile","name":"silent"}"#
        );
        assert_eq!(serde_json::to_string(&Request::Boost { seconds: 600 }).unwrap(), r#"{"cmd":"boost","seconds":600}"#);
        let r: Response = serde_json::from_str(r#"{"type":"ok","message":"hi"}"#).unwrap();
        assert!(matches!(r, Response::Ok { .. }));
        let s = serde_json::to_string(&Response::Status(Status::default())).unwrap();
        assert!(s.starts_with(r#"{"type":"status","#));
        let back: Response = serde_json::from_str(&s).unwrap();
        assert!(matches!(back, Response::Status(_)));
    }
}
