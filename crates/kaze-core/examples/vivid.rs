//! Print the neon colours found in images: `cargo run --example vivid -- <image>...`.
use kaze_core::{hud, render};

fn main() -> anyhow::Result<()> {
    for p in std::env::args().skip(1) {
        let img = render::load_square(std::path::Path::new(&p), 480)?;
        println!("{p}\t{}", hud::vivid_colors(&img, 6).join(" "));
    }
    Ok(())
}
