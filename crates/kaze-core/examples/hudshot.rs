//! Render overlay samples to PNG files: `cargo run --example hudshot -- <image> <outdir>`.
use std::collections::BTreeMap;

use kaze_core::{config::ScreenCfg, hud, render};

const BASE: &str = r#"overlay = ["cpu", "gpu", "pump_rpm", "pump_pct"]
hud = { big = "coolant", ring = "coolant""#;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let font = render::load_font()?;
    let vals = |coolant: f32, cpu: f32| -> BTreeMap<String, Option<f32>> {
        [
            ("coolant", coolant),
            ("cpu", cpu),
            ("gpu", 42.0),
            ("pump_rpm", 2134.0),
            ("pump_pct", 44.0),
            ("radiator_rpm", 1380.0),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), Some(v)))
        .collect()
    };
    // The user's pump setup at three coolant temperatures, then colour ideas.
    let cyan_pink = r##", label_color = "#ff28c8", value_color = "#c9fbff", accent = "#00f0ff""##;
    let samples: Vec<(String, String, f32, f32)> = vec![
        ("1-ok-31".into(), String::new(), 31.0, 61.0),
        ("2-warn-37".into(), String::new(), 37.0, 74.0),
        ("3-crit-42".into(), String::new(), 42.0, 88.0),
        ("4-labels-pink-values-ice".into(), cyan_pink.into(), 37.0, 61.0),
        ("5-labels-yellow-hack".into(), r##", font = "Hack", label_color = "#ffd400", value_color = "#ffffff", accent = "#a855f7""##.into(), 31.0, 61.0),
        ("6-gradient-old".into(), r##", ring_mode = "gradient""##.into(), 37.0, 61.0),
    ];
    for (name, extra, coolant, cpu) in samples {
        let cfg: ScreenCfg = toml::from_str(&format!(
            "target = {{ kind = \"aio_lcd\" }}\nimages = \"/x\"\n{BASE}{extra} }}"
        ))?;
        let mut img = render::load_square(std::path::Path::new(&args[1]), 480)?;
        let t = std::time::Instant::now();
        render::draw_overlay(&mut img, &font, &hud::build(&cfg, &vals(coolant, cpu), "21:07"));
        println!("{name}: {:?}", t.elapsed());
        img.save(format!("{}/{name}.png", args[2]))?;
    }
    Ok(())
}
