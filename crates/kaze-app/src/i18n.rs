//! UI language: English (the source strings) or European Portuguese.
//!
//! One catalogue for both sides: Slint's `@tr()` strings are bundled from
//! `ui/translations/pt_PT/LC_MESSAGES/kaze-app.po` at build time, and the
//! strings made in Rust are looked up in the same file here.

use std::collections::HashMap;
use std::fmt::Display;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

const PO: &str = include_str!("../ui/translations/pt_PT/LC_MESSAGES/kaze-app.po");

static PT: AtomicBool = AtomicBool::new(false);

/// msgid → msgstr, for single-line entries (all of ours).
fn catalogue() -> &'static HashMap<String, String> {
    static MAP: OnceLock<HashMap<String, String>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut map = HashMap::new();
        let mut id: Option<String> = None;
        for line in PO.lines() {
            if let Some(rest) = line.strip_prefix("msgid ") {
                id = Some(unquote(rest));
            } else if let Some(rest) = line.strip_prefix("msgstr ") {
                if let Some(k) = id.take() {
                    let v = unquote(rest);
                    if !k.is_empty() && !v.is_empty() {
                        map.insert(k, v);
                    }
                }
            }
        }
        map
    })
}

fn unquote(s: &str) -> String {
    let s = s.trim().trim_start_matches('"').trim_end_matches('"');
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some(o) => out.push(o),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn is_pt() -> bool {
    PT.load(Ordering::Relaxed)
}

/// The string in the current language.
pub fn tr(en: &str) -> String {
    if is_pt() {
        if let Some(pt) = catalogue().get(en) {
            return pt.clone();
        }
    }
    en.to_string()
}

/// [`tr`], then each `{}` replaced by the next argument (like Slint's `@tr`).
pub fn trf(en: &str, args: &[&dyn Display]) -> String {
    let t = tr(en);
    let mut out = String::new();
    let mut args = args.iter();
    let mut rest = t.as_str();
    while let Some(i) = rest.find("{}") {
        out.push_str(&rest[..i]);
        match args.next() {
            Some(a) => out.push_str(&a.to_string()),
            None => out.push_str("{}"),
        }
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}

fn settings_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("kaze").join("app-lang"))
}

/// The saved choice, else the system locale (Portuguese if it starts with "pt").
/// Call after the first window exists: the bundled translations register then.
pub fn init() {
    let saved = settings_path().and_then(|p| std::fs::read_to_string(p).ok());
    let pt = match saved.as_deref().map(str::trim) {
        Some("pt") => true,
        Some("en") => false,
        _ => ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty()))
            .is_some_and(|l| l.starts_with("pt")),
    };
    apply(pt);
}

/// Switch language (and remember it).
pub fn set(pt: bool) {
    apply(pt);
    if let Some(p) = settings_path() {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, if pt { "pt\n" } else { "en\n" });
    }
}

fn apply(pt: bool) {
    PT.store(pt, Ordering::Relaxed);
    let _ = slint::select_bundled_translation(if pt { "pt_PT" } else { "en" });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_parses_and_formats() {
        assert!(catalogue().len() > 50);
        PT.store(true, Ordering::Relaxed);
        assert_eq!(tr("Save"), "Guardar");
        assert_eq!(trf("not saved: {}", &[&"x"]), "não guardado: x");
        PT.store(false, Ordering::Relaxed);
        assert_eq!(trf("not saved: {}", &[&"x"]), "not saved: x");
    }
}
