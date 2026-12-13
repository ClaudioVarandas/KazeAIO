//! Daemon ⇄ CLI protocol: one JSON request line, one JSON response line,
//! over a Unix socket in `$XDG_RUNTIME_DIR` (mode 0600).

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::Target;

/// Socket of the system-wide daemon (systemd `RuntimeDirectory=kaze`).
pub const SYSTEM_SOCKET: &str = "/run/kaze/kaze.sock";

/// Per-user daemon socket (the default when `kazed` runs as a user service).
pub fn socket_path() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) => PathBuf::from(dir).join("kaze.sock"),
        // SAFETY: getuid has no preconditions.
        None => PathBuf::from(format!("/tmp/kaze-{}.sock", unsafe { libc::getuid() })),
    }
}

/// Where a client looks, in order: `$KAZE_SOCKET`, the user socket, the system socket.
pub fn client_candidates() -> Vec<PathBuf> {
    if let Some(p) = std::env::var_os("KAZE_SOCKET") {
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
                "no permission for {} — add yourself to the `kaze` group and log in again",
                path.display()
            ),
            Err(e) => errors.push(format!("{}: {e}", path.display())),
        }
    }
    if errors.is_empty() {
        anyhow::bail!("kazed is not running (no socket found)");
    }
    anyhow::bail!("kazed not reachable: {}", errors.join("; "))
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
    /// Recent sensor history (for charts).
    History,
    /// Every profile's effective curves.
    Curves,
    /// Save a curve's points to the config file and apply it. With a
    /// profile, it goes into that profile's overrides.
    SetCurve { profile: Option<String>, curve: String, points: Vec<[f32; 2]> },
    /// The configured screens.
    Screens,
    /// Save one screen's settings (matched by target) and apply them.
    SetScreen { screen: Box<crate::config::ScreenCfg> },
    /// Delete one screen's entry (a fan then follows `all_fan_lcds`).
    RemoveScreen { target: crate::config::ScreenTarget },
    /// The configured lighting effects.
    Rgb,
    /// Save one lighting effect (matched by target and scope) and apply it.
    SetRgb { rgb: crate::config::RgbCfg },
    /// Show "port-fan" cards on every fan screen for `seconds`, then resume.
    IdentifyScreens { seconds: u64 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Status(Status),
    History(History),
    Curves(CurvesInfo),
    Screens { screens: Vec<crate::config::ScreenCfg> },
    Rgb { rgb: Vec<crate::config::RgbCfg> },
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CurvesInfo {
    /// One entry per profile; a single entry with `name: None` when the
    /// config defines no profiles.
    pub profiles: Vec<ProfileCurves>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileCurves {
    pub name: Option<String>,
    pub curves: Vec<CurveInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CurveInfo {
    pub name: String,
    pub sensor: String,
    pub points: Vec<[f32; 2]>,
    /// Outputs this curve feeds.
    pub outputs: Vec<String>,
}

/// Smoothed sensor values, oldest first, one sample every `step_s`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct History {
    pub step_s: u32,
    pub series: Vec<Series>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Series {
    pub name: String,
    pub celsius: Vec<Option<f32>>,
}

impl History {
    pub const STEP_S: u32 = 5;
    /// 30 minutes.
    pub const LEN: usize = 360;

    /// Append one sample per sensor; sensors new to the history are
    /// back-filled with gaps so every series has the same length.
    pub fn push(&mut self, samples: &[(String, Option<f32>)]) {
        self.step_s = Self::STEP_S;
        let len = self.series.first().map_or(0, |s| s.celsius.len());
        for (name, v) in samples {
            let idx = match self.series.iter().position(|s| &s.name == name) {
                Some(i) => i,
                None => {
                    self.series.push(Series { name: name.clone(), celsius: vec![None; len] });
                    self.series.len() - 1
                }
            };
            self.series[idx].celsius.push(*v);
        }
        // Sensors that went away get a gap too.
        for s in &mut self.series {
            if s.celsius.len() == len {
                s.celsius.push(None);
            }
            if s.celsius.len() > Self::LEN {
                s.celsius.drain(..s.celsius.len() - Self::LEN);
            }
        }
    }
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

    #[test]
    fn history_keeps_series_aligned_and_bounded() {
        let mut h = History::default();
        h.push(&[("cpu".into(), Some(40.0))]);
        h.push(&[("cpu".into(), Some(41.0)), ("gpu".into(), Some(30.0))]);
        h.push(&[("gpu".into(), Some(31.0))]);
        let cpu = &h.series[0].celsius;
        let gpu = &h.series[1].celsius;
        assert_eq!(cpu, &[Some(40.0), Some(41.0), None]);
        assert_eq!(gpu, &[None, Some(30.0), Some(31.0)]);
        for i in 0..History::LEN + 10 {
            h.push(&[("cpu".into(), Some(i as f32)), ("gpu".into(), None)]);
        }
        assert!(h.series.iter().all(|s| s.celsius.len() == History::LEN));
        assert_eq!(h.series[0].celsius.last(), Some(&Some((History::LEN + 9) as f32)));
        assert_eq!(h.step_s, 5);
    }
}
