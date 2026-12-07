//! Curves page: edits live on the UI thread until saved through kazed.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::thread;

use kaze_core::curve::Curve;
use kaze_core::ipc::{self, CurvesInfo, Request, Response};
use slint::{ComponentHandle, Weak};

use crate::{model, profile_label, sensor_label, strings, AppWindow, CurveItem, CurvePoint, Tick};

const MIN_POINTS: usize = 2;
const MAX_POINTS: usize = 10;
/// Grab radius around a point, in pixels.
const HIT_PX: f32 = 14.0;

type Key = (Option<String>, String);

#[derive(Default)]
struct Editor {
    info: Option<CurvesInfo>,
    /// Unsaved points per (profile, curve).
    edits: BTreeMap<Key, Vec<[f32; 2]>>,
    profile: Option<String>,
    curve: String,
    /// Fixed while editing so the axis does not move under the mouse.
    range: (f32, f32),
    active_profile: Option<String>,
    temps: HashMap<String, f32>,
    saving: bool,
    message: (String, bool),
    /// The user picked a profile tab; until then, follow the active one.
    picked: bool,
}

thread_local! {
    static ED: RefCell<Editor> = RefCell::new(Editor::default());
}

impl Editor {
    fn profiles(&self) -> Vec<Option<String>> {
        self.info.as_ref().map_or(Vec::new(), |i| i.profiles.iter().map(|p| p.name.clone()).collect())
    }

    fn saved(&self, profile: &Option<String>, curve: &str) -> Option<&kaze_core::ipc::CurveInfo> {
        self.info.as_ref()?.profiles.iter().find(|p| &p.name == profile)?.curves.iter().find(|c| c.name == curve)
    }

    fn current(&self) -> Option<&kaze_core::ipc::CurveInfo> {
        self.saved(&self.profile, &self.curve)
    }

    fn points(&self) -> Vec<[f32; 2]> {
        let key = (self.profile.clone(), self.curve.clone());
        match self.edits.get(&key) {
            Some(p) => p.clone(),
            None => self.current().map_or(Vec::new(), |c| c.points.clone()),
        }
    }

    fn set_points(&mut self, pts: Vec<[f32; 2]>) {
        let key = (self.profile.clone(), self.curve.clone());
        let unchanged = self.current().is_some_and(|c| c.points == pts);
        if unchanged {
            self.edits.remove(&key);
        } else {
            self.edits.insert(key, pts);
        }
        self.message = (String::new(), false);
    }

    /// x range for the selected curve: by sensor, widened to fit every
    /// profile's points for it, in steps of 5 °C.
    fn fit_range(&mut self) {
        let Some(c) = self.current() else { return };
        let (mut lo, mut hi) = if c.sensor == "coolant" { (20.0f32, 50.0f32) } else { (20.0, 100.0) };
        let mut all: Vec<f32> = self.points().iter().map(|p| p[0]).collect();
        if let Some(info) = &self.info {
            for p in &info.profiles {
                all.extend(p.curves.iter().filter(|x| x.name == self.curve).flat_map(|x| x.points.iter().map(|p| p[0])));
            }
        }
        for t in all {
            lo = lo.min(((t - 3.0) / 5.0).floor() * 5.0);
            hi = hi.max(((t + 3.0) / 5.0).ceil() * 5.0);
        }
        self.range = (lo, hi);
    }

    fn select_curve(&mut self, name: &str) {
        self.curve = name.to_string();
        self.fit_range();
    }
}

/// Wire the page's callbacks.
pub fn init(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_c_pick_profile(move |p| {
        edit(&w, |e| {
            e.profile = Some(p.to_string());
            e.picked = true;
            e.fit_range();
        })
    });
    let w = ui.as_weak();
    ui.on_c_pick_curve(move |c| edit(&w, |e| e.select_curve(&c)));
    let w = ui.as_weak();
    ui.on_c_moved(move |i, t, p| {
        edit(&w, |e| {
            let mut pts = e.points();
            let i = i as usize;
            if i >= pts.len() {
                return;
            }
            let lo = if i == 0 { e.range.0 } else { pts[i - 1][0] + 1.0 };
            let hi = if i + 1 == pts.len() { e.range.1 } else { pts[i + 1][0] - 1.0 };
            pts[i] = [t.round().clamp(lo, hi.max(lo)), p.round().clamp(0.0, 100.0)];
            e.set_points(pts);
        })
    });
    let w = ui.as_weak();
    ui.on_c_add(move |t, p| {
        edit(&w, |e| {
            let mut pts = e.points();
            let t = t.round();
            if pts.len() >= MAX_POINTS {
                e.message = (format!("no máximo {MAX_POINTS} pontos"), true);
                return;
            }
            if pts.iter().any(|q| (q[0] - t).abs() < 1.0) {
                return;
            }
            pts.push([t, p.round().clamp(0.0, 100.0)]);
            pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
            e.set_points(pts);
        })
    });
    let w = ui.as_weak();
    ui.on_c_remove(move |i| {
        edit(&w, |e| {
            let mut pts = e.points();
            if i < 0 || i as usize >= pts.len() {
                return;
            }
            if pts.len() <= MIN_POINTS {
                e.message = (format!("uma curva precisa de pelo menos {MIN_POINTS} pontos"), true);
                return;
            }
            pts.remove(i as usize);
            e.set_points(pts);
        })
    });
    ui.on_c_hit(|x, y, w, h| {
        ED.with_borrow(|e| {
            let (lo, hi) = e.range;
            let mut best = (-1, HIT_PX);
            for (i, p) in e.points().iter().enumerate() {
                let px = (p[0] - lo) / (hi - lo) * w;
                let py = (1.0 - p[1] / 100.0) * h;
                let d = ((px - x).powi(2) + (py - y).powi(2)).sqrt();
                if d <= best.1 {
                    best = (i as i32, d);
                }
            }
            best.0
        })
    });
    let w = ui.as_weak();
    ui.on_c_revert(move || {
        edit(&w, |e| {
            e.edits.clear();
            e.message = ("alterações descartadas".into(), false);
            e.fit_range();
        })
    });
    let w = ui.as_weak();
    ui.on_c_save(move || {
        let edits: Vec<(Key, Vec<[f32; 2]>)> = ED.with_borrow_mut(|e| {
            e.saving = true;
            e.edits.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
        });
        if let Some(ui) = w.upgrade() {
            refresh(&ui);
        }
        let w = w.clone();
        thread::spawn(move || save(w, edits));
    });
}

/// Send every pending edit, then reload the daemon's view of the curves.
fn save(w: Weak<AppWindow>, edits: Vec<(Key, Vec<[f32; 2]>)>) {
    let mut done = Vec::new();
    let mut error = None;
    for ((profile, curve), points) in edits {
        let req = Request::SetCurve { profile: profile.clone(), curve: curve.clone(), points };
        match ipc::request(&req) {
            Ok(Response::Ok { .. }) => done.push((profile, curve)),
            Ok(Response::Error { message }) => {
                error = Some(message);
                break;
            }
            Ok(_) => {
                error = Some("resposta inesperada do kazed".into());
                break;
            }
            Err(e) => {
                error = Some(format!("{e:#}"));
                break;
            }
        }
    }
    let info = fetch().ok();
    let _ = w.upgrade_in_event_loop(move |ui| {
        ED.with_borrow_mut(|e| {
            e.saving = false;
            for k in &done {
                e.edits.remove(k);
            }
            if let Some(info) = info {
                e.info = Some(info);
            }
            e.message = match error {
                Some(m) => (format!("não guardado: {m}"), true),
                None => (format!("guardado e aplicado ({} curva{})", done.len(), if done.len() == 1 { "" } else { "s" }), false),
            };
        });
        refresh(&ui);
    });
}

pub fn fetch() -> Result<CurvesInfo, String> {
    match ipc::request(&Request::Curves) {
        Ok(Response::Curves(c)) => Ok(c),
        Ok(Response::Error { message }) => Err(message),
        Ok(_) => Err("resposta inesperada do kazed".into()),
        Err(e) => Err(format!("{e:#}")),
    }
}

/// New curve list from the daemon (start-up, reconnect). Pending edits are
/// kept.
pub fn set_info(ui: &AppWindow, info: CurvesInfo) {
    ED.with_borrow_mut(|e| {
        let first = e.info.is_none();
        e.info = Some(info);
        let profiles = e.profiles();
        if first || !profiles.contains(&e.profile) {
            e.profile = e.active_profile.clone().filter(|p| profiles.contains(&Some(p.clone())));
            if e.profile.is_none() {
                e.profile = profiles.first().cloned().flatten();
            }
        }
        if e.current().is_none() {
            let first = e.info.as_ref().and_then(|i| i.profiles.iter().find(|p| p.name == e.profile));
            if let Some(c) = first.and_then(|p| p.curves.iter().min_by_key(|c| (curve_rank(&c.name), c.name.clone()))) {
                e.curve = c.name.clone();
            }
        }
        e.fit_range();
    });
    refresh(ui);
}

/// Live values from the status poll: the marker on the curve.
pub fn set_live(ui: &AppWindow, active_profile: Option<String>, temps: HashMap<String, f32>) {
    ED.with_borrow_mut(|e| {
        if !e.picked && e.info.is_some() && active_profile.is_some() && e.profile != active_profile {
            let known = e.profiles().contains(&active_profile);
            if known {
                e.profile = active_profile.clone();
                e.fit_range();
            }
        }
        e.active_profile = active_profile;
        e.temps = temps;
    });
    refresh(ui);
}

pub fn set_offline(ui: &AppWindow, reason: &str) {
    ED.with_borrow_mut(|e| {
        if e.info.is_none() {
            e.message = (reason.to_string(), true);
        }
    });
    refresh(ui);
}

fn edit(w: &Weak<AppWindow>, f: impl FnOnce(&mut Editor)) {
    ED.with_borrow_mut(f);
    if let Some(ui) = w.upgrade() {
        refresh(&ui);
    }
}

fn refresh(ui: &AppWindow) {
    ED.with_borrow(|e| {
        ui.set_c_loaded(e.info.is_some());
        ui.set_c_message(e.message.0.clone().into());
        ui.set_c_message_bad(e.message.1);
        ui.set_c_saving(e.saving);
        ui.set_c_dirty_count(e.edits.len() as i32);
        let Some(info) = &e.info else { return };

        let names: Vec<String> = info.profiles.iter().filter_map(|p| p.name.clone()).collect();
        let names = crate::order_profiles(&names);
        ui.set_c_profile_labels(strings(names.iter().map(|p| profile_label(p))));
        ui.set_c_profiles(strings(names.into_iter()));
        ui.set_c_edit_profile(e.profile.clone().unwrap_or_default().into());
        ui.set_c_active_label(e.active_profile.as_deref().map(profile_label).unwrap_or_default().into());

        let mut list: Vec<&kaze_core::ipc::CurveInfo> =
            info.profiles.iter().find(|p| p.name == e.profile).map_or(Vec::new(), |p| p.curves.iter().collect());
        list.sort_by_key(|c| (curve_rank(&c.name), c.name.clone()));
        ui.set_c_curves(model(list.iter().map(|c| {
            let now = e.temps.get(&c.sensor).map_or(String::new(), |t| format!("{} · {t:.0}°", sensor_label(&c.sensor)));
            CurveItem {
                name: c.name.clone().into(),
                label: curve_label(&c.name).into(),
                detail: now.into(),
                outputs: c.outputs.iter().map(|o| crate::output_label(o)).collect::<Vec<_>>().join(", ").into(),
                dirty: e.edits.contains_key(&(e.profile.clone(), c.name.clone())),
            }
        })));
        ui.set_c_curve(e.curve.clone().into());

        let pts = e.points();
        let (lo, hi) = e.range;
        ui.set_c_t_min(lo);
        ui.set_c_t_max(hi);
        ui.set_c_points(model(pts.iter().map(|p| CurvePoint { t: p[0], p: p[1] })));
        let step = if hi - lo > 50.0 { 10.0 } else { 5.0 };
        let mut ticks = Vec::new();
        let mut t = (lo / step).ceil() * step;
        while t <= hi {
            ticks.push(Tick { pos: (t - lo) / (hi - lo), label: format!("{t:.0}°").into() });
            t += step;
        }
        ui.set_c_x_ticks(model(ticks.into_iter()));

        // Flat before the first point and after the last, like the daemon.
        let xy = |t: f32, p: f32| ((t - lo) / (hi - lo) * 1000.0, (1.0 - p / 100.0) * 1000.0);
        let (mut line, mut fill) = (String::new(), String::new());
        if let (Some(first), Some(last)) = (pts.first(), pts.last()) {
            let mut v = vec![xy(lo, first[1])];
            v.extend(pts.iter().map(|p| xy(p[0], p[1])));
            v.push(xy(hi, last[1]));
            for (i, (x, y)) in v.iter().enumerate() {
                line.push_str(&format!("{}{x:.1} {y:.1} ", if i == 0 { "M" } else { "L" }));
            }
            fill = format!("M0 1000 {}L1000 1000 Z", line.replacen('M', "L", 1));
        }
        ui.set_c_line_path(line.trim_end().into());
        ui.set_c_fill_path(fill.into());

        let sensor = e.current().map(|c| c.sensor.clone());
        let now = sensor.as_ref().and_then(|s| e.temps.get(s)).copied();
        let curve = Curve::new(pts.iter().map(|p| (p[0], p[1])).collect()).ok();
        match (now, curve) {
            (Some(t), Some(c)) => {
                let p = c.eval(t);
                ui.set_c_has_now(true);
                ui.set_c_now_t(t.clamp(lo, hi));
                ui.set_c_now_p(p);
                ui.set_c_now_label(format!("agora {t:.0}° → {p:.0}%").into());
            }
            _ => ui.set_c_has_now(false),
        }
    });
}

fn curve_rank(n: &str) -> usize {
    ["radiator", "pump", "case_cpu", "case_gpu"].iter().position(|x| *x == n).unwrap_or(99)
}

fn curve_label(n: &str) -> String {
    match n {
        "radiator" => "Radiador".into(),
        "pump" => "Bomba".into(),
        "case_gpu" => "Caixa · GPU".into(),
        "case_cpu" => "Caixa · CPU".into(),
        other => other.into(),
    }
}
