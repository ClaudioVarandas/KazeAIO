//! Render overlay samples to PNG files: `cargo run --example hudshot -- <image> <outdir>`.
use std::collections::BTreeMap;

use kaze_core::{config::ScreenCfg, hud, render};

const BASE: &str = r#"overlay = ["cpu", "gpu", "pump_rpm", "pump_pct"]
hud = { big = "coolant", ring = "coolant""#;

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
    // The user's pump setup, then font and colour variations.
    let samples = [
        ("now", "}"),
        ("hack", ", font = \"Hack\" }"),
        ("cantarell-cyan", ", font = \"Cantarell\", ring_color = \"#00f0ff\", colors = { coolant = \"#00f0ff\", cpu = \"#00f0ff\", gpu = \"#00f0ff\", pump_rpm = \"#00f0ff\", pump_pct = \"#00f0ff\" } }"),
        ("liberation-pink", ", font = \"Liberation Sans\", text_color = \"#ffe6f6\", ring_color = \"#ff28c8\", colors = { coolant = \"#ff28c8\" } }"),
        ("missing-font", ", font = \"Orbitron\" }"),
    ];
    for (name, extra) in samples {
        let cfg: ScreenCfg = toml::from_str(&format!(
            "target = {{ kind = \"aio_lcd\" }}\nimages = \"/x\"\n{BASE}{extra}"
        ))?;
        let mut img = render::load_square(std::path::Path::new(&args[1]), 480)?;
        let t = std::time::Instant::now();
        render::draw_overlay(&mut img, &font, &hud::build(&cfg, &values, "21:07"));
        println!("{name}: {:?}", t.elapsed());
        img.save(format!("{}/{name}.png", args[2]))?;
    }
    Ok(())
}
