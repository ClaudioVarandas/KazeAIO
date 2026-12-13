//! Render overlay samples to PNG files: `cargo run --example hudshot -- <image> <outdir>`.
use std::collections::BTreeMap;

use kaze_core::{config::ScreenCfg, hud, render};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let font = render::load_font()?;
    let values: BTreeMap<String, Option<f32>> = [
        ("coolant", 31.0),
        ("cpu", 61.0),
        ("gpu", 42.0),
        ("pump_rpm", 2134.0),
        ("pump_pct", 44.0),
        ("radiator_rpm", 1380.0),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), Some(v)))
    .collect();
    let samples = [
        ("classic", r#"overlay = ["coolant", "cpu", "gpu"]"#),
        ("gauge", r#"overlay = ["cpu", "gpu"]
hud = { big = "coolant", ring = "coolant", clock = true }"#),
        ("gauge-rpm", r#"overlay = ["cpu", "gpu", "pump_rpm", "radiator_rpm"]
hud = { big = "coolant", ring = "cpu", size = "large" }"#),
        ("top-small", r#"overlay = ["coolant", "pump_rpm"]
hud = { position = "top", size = "small", clock = true, band = false }"#),
    ];
    for (name, extra) in samples {
        let cfg: ScreenCfg = toml::from_str(&format!("target = {{ kind = \"aio_lcd\" }}\nimages = \"/x\"\n{extra}"))?;
        let mut img = render::load_square(std::path::Path::new(&args[1]), 480)?;
        let t = std::time::Instant::now();
        render::draw_overlay(&mut img, &font, &hud::build(&cfg, &values, "21:07"));
        println!("{name}: {:?}", t.elapsed());
        img.save(format!("{}/{name}.png", args[2]))?;
    }
    Ok(())
}
