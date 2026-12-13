//! Kaze desktop app. Polls kazed over its socket (status every second,
//! history every 5 s) and sends profile/boost requests.

slint::include_modules!();

mod curves;
mod i18n;
mod lights;
mod screens;

use std::collections::HashMap;
use std::thread;
use std::time::{Duration, Instant};

use i18n::{tr, trf};
use kaze_core::ipc::{self, History, Request, Response, Status};
use slint::{Color, ModelRc, SharedString, VecModel, Weak};

const PROFILE_ORDER: [&str; 3] = ["silent", "balance", "performance"];

fn main() -> anyhow::Result<()> {
    // Pick the backend first: the Wayland app id (= desktop file name, so the
    // window gets the Kaze icon) can only be set on an initialised platform,
    // and must be set before the window exists.
    slint::BackendSelector::new().select()?;
    slint::set_xdg_app_id("kaze")?;
    let ui = AppWindow::new()?;
    i18n::init();
    ui.set_lang_pt(i18n::is_pt());
    // Optional start page or tab: kaze-app [overview|curves|screens|overlay|text|gauge|lights]
    // (the Portuguese page names work too).
    if let Some(page) = std::env::args().nth(1) {
        ui.set_s_tab(match page.as_str() {
            "overlay" => 1,
            "style" | "text" => 2,
            "gauge" => 3,
            _ => 0,
        });
        ui.set_page(match page.as_str() {
            "curvas" | "curves" => 1,
            "ecras" | "ecrãs" | "screens" | "overlay" | "style" | "text" | "gauge" => 2,
            "luzes" | "lights" => 3,
            _ => 0,
        });
    }

    let weak = ui.as_weak();
    ui.on_pick_profile(move |name| {
        let weak = weak.clone();
        let name = name.to_string();
        thread::spawn(move || command(weak, Request::Profile { name }));
    });

    let weak = ui.as_weak();
    ui.on_boost(move || {
        let boosting = weak.upgrade().is_some_and(|u| u.get_boosting());
        let weak = weak.clone();
        let seconds = if boosting { 0 } else { 600 };
        thread::spawn(move || command(weak, Request::Boost { seconds }));
    });

    let w = ui.as_weak();
    ui.on_set_lang(move |pt| {
        i18n::set(pt);
        if let Some(ui) = w.upgrade() {
            ui.set_lang_pt(pt);
            curves::refresh(&ui);
            screens::refresh(&ui);
            lights::refresh(&ui);
        }
    });

    curves::init(&ui);
    screens::init(&ui);
    lights::init(&ui);

    let weak = ui.as_weak();
    thread::spawn(move || poll(weak));

    ui.run()?;
    Ok(())
}

/// Send a state-changing request; show its error, if any.
fn command(weak: Weak<AppWindow>, req: Request) {
    let error = match ipc::request(&req) {
        Ok(Response::Ok { .. }) => String::new(),
        Ok(Response::Error { message }) => message,
        Ok(_) => tr("unexpected reply from kazed"),
        Err(e) => format!("{e:#}"),
    };
    let _ = weak.upgrade_in_event_loop(move |ui| ui.set_error(error.into()));
}

fn poll(weak: Weak<AppWindow>) {
    let mut history = History::default();
    let mut last_history: Option<Instant> = None;
    let mut need_curves = true;
    let mut need_screens = true;
    let mut need_lights = true;
    let mut last_scan: Option<Instant> = None;
    loop {
        if last_scan.is_none_or(|t| t.elapsed() >= Duration::from_secs(5)) {
            last_scan = Some(Instant::now());
            screens::rescan(&weak, false);
        }
        let status = match ipc::request(&Request::Status) {
            Ok(Response::Status(s)) => Ok(s),
            Ok(Response::Error { message }) => Err(message),
            Ok(_) => Err(tr("unexpected reply from kazed")),
            Err(e) => Err(format!("{e:#}")),
        };
        if status.is_ok() && last_history.is_none_or(|t| t.elapsed() >= Duration::from_secs(5)) {
            if let Ok(Response::History(h)) = ipc::request(&Request::History) {
                history = h;
                last_history = Some(Instant::now());
            }
        }
        if status.is_err() {
            need_screens = true;
        } else if need_screens {
            if let Ok(list) = screens::fetch() {
                need_screens = false;
                let _ = weak.upgrade_in_event_loop(move |ui| screens::set_saved(&ui, list));
            }
        }
        if status.is_err() {
            need_lights = true;
        } else if need_lights {
            if let Ok(rgb) = lights::fetch() {
                need_lights = false;
                let _ = weak.upgrade_in_event_loop(move |ui| lights::set_saved(&ui, rgb));
            }
        }
        if status.is_err() {
            need_curves = true;
        } else if need_curves {
            if let Ok(info) = curves::fetch() {
                need_curves = false;
                let _ = weak.upgrade_in_event_loop(move |ui| curves::set_info(&ui, info));
            }
        }
        let view = status.map(|s| View::new(&s, &history));
        if weak.upgrade_in_event_loop(move |ui| apply(&ui, view)).is_err() {
            return; // window closed
        }
        thread::sleep(Duration::from_secs(1));
    }
}

/// Everything the UI shows, built off the UI thread (models are not Send).
struct View {
    profile: String,
    profiles: Vec<String>,
    temps: HashMap<String, f32>,
    sensor_list: Vec<(String, Option<f32>)>,
    metrics: std::collections::BTreeMap<String, Option<f32>>,
    sensors: Vec<(String, String, Color, bool)>,
    outputs: Vec<(String, f32, String, String)>,
    lines: Vec<(Color, String)>,
    axis: (String, String, String),
    boost_left: Option<u64>,
    state: (String, Color),
}

impl View {
    fn new(s: &Status, h: &History) -> Self {
        let lost: Vec<&str> = s.sensors.iter().filter(|x| x.lost).map(|x| x.name.as_str()).collect();
        let phase = if s.phase.is_empty() { "running" } else { s.phase.as_str() };
        let state = if !lost.is_empty() {
            (trf("sensor lost: {}", &[&lost.iter().map(|n| sensor_label(n)).collect::<Vec<_>>().join(", ")]), rgb(0xf87171))
        } else if phase != "running" {
            let text = match phase.strip_prefix("reopening ") {
                Some(what) => trf("reopening {}", &[&what]),
                None => tr(phase),
            };
            (text, rgb(0xfbbf24))
        } else if let Some(left) = s.boost_left_s {
            (format!("boost · {}", mmss(left)), rgb(0xfbbf24))
        } else {
            (tr("normal"), rgb(0x4ade80))
        };

        let profiles = order_profiles(&s.profiles);

        let (lines, axis) = chart(h);
        View {
            profile: s.profile.clone().unwrap_or_default(),
            profiles,
            sensor_list: s.sensors.iter().map(|x| (x.name.clone(), x.celsius)).collect(),
            metrics: kaze_core::hud::metrics(s),
            temps: s.sensors.iter().filter_map(|x| Some((x.name.clone(), x.celsius?))).collect(),
            sensors: s
                .sensors
                .iter()
                .map(|x| {
                    let v = x.celsius.map_or("--".into(), |c| format!("{c:.0}°"));
                    (sensor_label(&x.name), v, sensor_color(&x.name), x.lost)
                })
                .collect(),
            outputs: s
                .outputs
                .iter()
                .map(|o| {
                    let pct = o.percent.unwrap_or(0.0);
                    let rpm = if o.rpm.is_empty() {
                        String::new()
                    } else {
                        let avg = o.rpm.iter().map(|&r| r as u32).sum::<u32>() / o.rpm.len() as u32;
                        format!("{avg} rpm")
                    };
                    (output_label(&o.name), pct / 100.0, format!("{pct:.0}%"), rpm)
                })
                .collect(),
            lines,
            axis,
            boost_left: s.boost_left_s,
            state,
        }
    }
}

fn apply(ui: &AppWindow, view: Result<View, String>) {
    let v = match view {
        Ok(v) => v,
        Err(reason) => {
            ui.set_online(false);
            ui.set_offline_reason(reason.clone().into());
            ui.set_state_text(tr("kazed stopped").into());
            ui.set_state_color(rgb(0xf87171));
            curves::set_offline(ui, &reason);
            return;
        }
    };
    ui.set_online(true);
    curves::set_live(ui, Some(v.profile.clone()).filter(|p| !p.is_empty()), v.temps);
    screens::set_live(ui, v.sensor_list, v.metrics);
    ui.set_profile(v.profile.into());
    ui.set_profile_labels(strings(v.profiles.iter().map(|p| profile_label(p))));
    ui.set_profiles(strings(v.profiles.into_iter()));
    ui.set_sensors(model(
        v.sensors
            .into_iter()
            .map(|(label, value, tint, lost)| SensorRow { label: label.into(), value: value.into(), tint, lost }),
    ));
    ui.set_outputs(model(v.outputs.into_iter().map(|(label, fraction, pct, rpm)| OutputRow {
        label: label.into(),
        fraction,
        pct: pct.into(),
        rpm: rpm.into(),
    })));
    ui.set_lines(model(v.lines.into_iter().map(|(tint, commands)| ChartLine { tint, commands: commands.into() })));
    ui.set_y_max(v.axis.0.into());
    ui.set_y_mid(v.axis.1.into());
    ui.set_y_min(v.axis.2.into());
    ui.set_boosting(v.boost_left.is_some());
    ui.set_boost_text(match v.boost_left {
        Some(left) => trf("Stop boost · {}", &[&mmss(left)]).into(),
        None => tr("Boost 10 min").into(),
    });
    ui.set_state_text(v.state.0.into());
    ui.set_state_color(v.state.1);
}

/// One SVG path per sensor in a 1000 × 100 box, newest sample at the right
/// edge; shared y range rounded to 5 °C (at least 10 °C tall).
fn chart(h: &History) -> (Vec<(Color, String)>, (String, String, String)) {
    let all: Vec<f32> = h.series.iter().flat_map(|s| s.celsius.iter().flatten().copied()).collect();
    if all.is_empty() {
        return (Vec::new(), (String::new(), String::new(), String::new()));
    }
    let min = all.iter().copied().fold(f32::INFINITY, f32::min);
    let max = all.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut lo = (min / 5.0).floor() * 5.0;
    let mut hi = (max / 5.0).ceil() * 5.0;
    if hi - lo < 10.0 {
        let mid = ((lo + hi) / 2.0 / 5.0).round() * 5.0;
        lo = mid - 5.0;
        hi = mid + 5.0;
    }
    let step = 1000.0 / (History::LEN as f32 - 1.0);
    let lines = h
        .series
        .iter()
        .map(|s| {
            let x0 = 1000.0 - (s.celsius.len() as f32 - 1.0) * step;
            let mut cmd = String::new();
            let mut pen_down = false;
            for (i, v) in s.celsius.iter().enumerate() {
                match v {
                    Some(t) => {
                        let x = x0 + i as f32 * step;
                        let y = 100.0 - (t - lo) / (hi - lo) * 100.0;
                        cmd.push_str(&format!("{}{x:.1} {y:.1} ", if pen_down { "L" } else { "M" }));
                        pen_down = true;
                    }
                    None => pen_down = false,
                }
            }
            (sensor_color(&s.name), cmd.trim_end().to_string())
        })
        .collect();
    (lines, (format!("{hi:.0}°"), format!("{:.0}°", (hi + lo) / 2.0), format!("{lo:.0}°")))
}

/// Known profiles in calm-to-loud order, then any others.
fn order_profiles(names: &[String]) -> Vec<String> {
    let mut out: Vec<String> =
        PROFILE_ORDER.iter().filter(|p| names.iter().any(|x| x == *p)).map(|p| p.to_string()).collect();
    out.extend(names.iter().filter(|p| !PROFILE_ORDER.contains(&p.as_str())).cloned());
    out
}

fn sensor_label(n: &str) -> String {
    match n {
        "coolant" => tr("Coolant"),
        "cpu" => "CPU".into(),
        "gpu" => "GPU".into(),
        other => other.into(),
    }
}

fn sensor_color(n: &str) -> Color {
    match n {
        "coolant" => rgb(0x38d9f5),
        "cpu" => rgb(0xff5c8a),
        "gpu" => rgb(0xffb347),
        _ => rgb(0xb8b0c6),
    }
}

pub fn output_label(n: &str) -> String {
    match n {
        "radiator" => tr("Radiator"),
        "front" => tr("Side"),
        "bottom" => tr("Bottom"),
        "rear" => tr("Rear"),
        "pump" => tr("Pump"),
        other => other.into(),
    }
}

fn profile_label(p: &str) -> String {
    match p {
        "silent" => "Silent".into(),
        "balance" => "Balance".into(),
        "performance" => "Performance".into(),
        other => {
            let mut c = other.chars();
            c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
        }
    }
}

/// A status line under a page: text and tone.
#[derive(Clone, Default)]
pub struct Msg {
    pub text: String,
    /// 0 info, 1 done, 2 problem.
    pub kind: i32,
}

impl Msg {
    pub fn info(t: impl Into<String>) -> Self {
        Msg { text: t.into(), kind: 0 }
    }
    pub fn ok(t: impl Into<String>) -> Self {
        Msg { text: t.into(), kind: 1 }
    }
    pub fn bad(t: impl Into<String>) -> Self {
        Msg { text: t.into(), kind: 2 }
    }
}

fn mmss(s: u64) -> String {
    format!("{}:{:02}", s / 60, s % 60)
}

fn rgb(hex: u32) -> Color {
    Color::from_rgb_u8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub fn strings(items: impl Iterator<Item = String>) -> ModelRc<SharedString> {
    model(items.map(SharedString::from))
}

fn model<T: Clone + 'static>(items: impl Iterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items.collect::<Vec<_>>()))
}
