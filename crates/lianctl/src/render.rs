//! Still images for the fan LCDs.

use std::io::Cursor;
use std::process::Command;

use ab_glyph::{FontVec, PxScale};
use anyhow::{anyhow, Context, Result};
use image::{codecs::jpeg::JpegEncoder, Rgb, RgbImage};
use imageproc::drawing::{draw_filled_circle_mut, draw_text_mut, text_size};

/// A bold sans font: ask fontconfig, then try common paths.
pub fn load_font() -> Result<FontVec> {
    let mut candidates = Vec::new();
    if let Ok(out) = Command::new("fc-match").args(["-f", "%{file}", "sans:bold"]).output() {
        if out.status.success() {
            candidates.push(String::from_utf8_lossy(&out.stdout).into_owned());
        }
    }
    candidates.extend(
        [
            "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/noto/NotoSans-Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        ]
        .map(String::from),
    );
    for path in candidates {
        if let Ok(bytes) = std::fs::read(&path) {
            if let Ok(font) = FontVec::try_from_vec(bytes) {
                return Ok(font);
            }
        }
    }
    Err(anyhow!("no usable bold font found (install ttf-dejavu)"))
}

/// Distinct, high-contrast colour per controller port.
fn port_color(port: u8) -> Rgb<u8> {
    match port {
        0 => Rgb([230, 160, 20]),
        1 => Rgb([220, 50, 60]),
        2 => Rgb([40, 170, 90]),
        3 => Rgb([40, 110, 230]),
        _ => Rgb([140, 140, 140]),
    }
}

fn centered(img: &mut RgbImage, font: &FontVec, px: f32, y: i32, text: &str, color: Rgb<u8>) {
    let scale = PxScale::from(px);
    let (w, _) = text_size(scale, font, text);
    let x = (img.width() as i32 - w as i32) / 2;
    draw_text_mut(img, color, x, y, scale, font, text);
}

/// Identification card: big "port-fan" label on the port's colour.
/// `fan` is 1-based for humans.
pub fn identify_card(size: (u32, u32), font: &FontVec, port: u8, fan: u8) -> Result<Vec<u8>> {
    let (w, h) = size;
    let mut img = RgbImage::from_pixel(w, h, Rgb([10, 10, 14]));
    let r = (w.min(h) / 2) as i32 - 6;
    draw_filled_circle_mut(&mut img, (w as i32 / 2, h as i32 / 2), r, port_color(port));

    let white = Rgb([255, 255, 255]);
    let s = h as f32;
    centered(&mut img, font, s * 0.40, (s * 0.20) as i32, &format!("{port}-{fan}"), white);
    centered(&mut img, font, s * 0.09, (s * 0.64) as i32, &format!("PORTA {port}"), white);
    centered(&mut img, font, s * 0.09, (s * 0.74) as i32, &format!("FAN {fan}"), white);
    encode(&img)
}

pub fn encode(img: &RgbImage) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(img)
        .context("JPEG encode")?;
    Ok(out.into_inner())
}
