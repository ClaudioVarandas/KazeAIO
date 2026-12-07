//! Still images for the fan LCDs.

use std::process::Command;

use ab_glyph::{FontVec, PxScale};
use anyhow::{anyhow, Context, Result};
use image::{Rgb, RgbImage};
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

/// JPEG for a device screen: baseline, 4:2:0 chroma subsampling (what the
/// LCD firmware decodes — 4:4:4 shows up as garbage), and no larger than
/// `max_bytes` (fan LCDs: 65 535), lowering quality until it fits.
pub fn encode_for_screen(img: &RgbImage, quality: u8, max_bytes: usize) -> Result<Vec<u8>> {
    let tj = turbojpeg::Image {
        pixels: img.as_raw().as_slice(),
        width: img.width() as usize,
        pitch: img.width() as usize * 3,
        height: img.height() as usize,
        format: turbojpeg::PixelFormat::RGB,
    };
    let mut q = quality.clamp(1, 100) as i32;
    loop {
        let buf = turbojpeg::compress(tj, q, turbojpeg::Subsamp::Sub2x2).context("JPEG encode")?;
        if buf.len() <= max_bytes {
            return Ok(buf.to_vec());
        }
        anyhow::ensure!(q > 30, "frame still {} bytes at quality {q} (limit {max_bytes})", buf.len());
        q -= 5;
    }
}

/// Fan LCD defaults (also fine for previews).
pub fn encode(img: &RgbImage) -> Result<Vec<u8>> {
    encode_for_screen(img, 90, FAN_LCD_MAX_BYTES)
}

/// Firmware limits per frame (from the upstream screen table).
pub const FAN_LCD_MAX_BYTES: usize = 65_535;
pub const AIO_LCD_MAX_BYTES: usize = 153_600;

// ── Photos for the screens ────────────────────────────────────────────

/// Largest source image we will decode (guards against huge files).
const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;

/// Decode an image file, centre-crop it to a square and scale it to `side`.
/// Round fan screens show the inscribed circle; the corners are simply unseen.
pub fn load_square(path: &std::path::Path, side: u32) -> Result<RgbImage> {
    load_square_aligned(path, side, Align::Center)
}

/// Which part of a non-square image survives the square crop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Center,
    Top,
    Bottom,
    Left,
    Right,
}

/// Like [`load_square`], keeping the `align` side of the image. Honours the
/// EXIF orientation (phone photos).
pub fn load_square_aligned(path: &std::path::Path, side: u32, align: Align) -> Result<RgbImage> {
    use image::ImageDecoder;
    let len = std::fs::metadata(path).with_context(|| format!("{}", path.display()))?.len();
    anyhow::ensure!(len <= MAX_SOURCE_BYTES, "{}: file too large", path.display());
    let mut decoder = image::ImageReader::open(path)
        .with_context(|| format!("opening {}", path.display()))?
        .with_guessed_format()?
        .into_decoder()
        .with_context(|| format!("{}: not a supported image", path.display()))?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(decoder)
        .with_context(|| format!("decoding {}", path.display()))?;
    img.apply_orientation(orientation);
    let (w, h) = (img.width(), img.height());
    let s = w.min(h);
    let (x, y) = match align {
        Align::Center => ((w - s) / 2, (h - s) / 2),
        Align::Top => ((w - s) / 2, 0),
        Align::Bottom => ((w - s) / 2, h - s),
        Align::Left => (0, (h - s) / 2),
        Align::Right => (w - s, (h - s) / 2),
    };
    let cropped = img.crop_imm(x, y, s, s);
    Ok(cropped
        .resize_exact(side, side, image::imageops::FilterType::Lanczos3)
        .to_rgb8())
}

/// Image files in `dir` (or `dir` itself if it is a file), sorted by name.
pub fn list_images(path: &std::path::Path) -> Vec<std::path::PathBuf> {
    if path.is_file() {
        return vec![path.to_path_buf()];
    }
    let mut out: Vec<_> = std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "png" | "webp"))
        })
        .collect();
    out.sort();
    out
}

/// Short HUD label for a sensor name.
pub fn hud_label(name: &str) -> String {
    match name {
        "coolant" => "LIQ".into(),
        n => n.chars().take(4).collect::<String>().to_uppercase(),
    }
}

const NEON_CYAN: Rgb<u8> = Rgb([0, 240, 255]);
const NEON_PINK: Rgb<u8> = Rgb([255, 40, 200]);

/// Neon HUD lines (label, value) drawn over the lower part of the image,
/// kept inside the inscribed circle so round screens show all of it.
pub fn draw_hud(img: &mut RgbImage, font: &FontVec, lines: &[(String, String)]) {
    if lines.is_empty() {
        return;
    }
    let (w, h) = (img.width(), img.height());
    let s = h as f32;
    let line_h = (s * 0.13) as i32;
    let total = line_h * lines.len() as i32;
    let top = (s * 0.80) as i32 - total;

    // Darken a band behind the text for legibility.
    let band_top = (top - line_h / 4).max(0) as u32;
    let band_bot = ((top + total + line_h / 4) as u32).min(h);
    for y in band_top..band_bot {
        for x in 0..w {
            let p = img.get_pixel_mut(x, y);
            for c in &mut p.0 {
                *c = (*c as u16 * 2 / 5) as u8;
            }
        }
    }

    // Glow: text on a black layer, blurred, added onto the image; then crisp text.
    let mut glow = RgbImage::new(w, h);
    let place = |i: usize, value: &str| {
        let scale = PxScale::from(s * 0.11);
        let (tw, _) = text_size(scale, font, value);
        ((w as i32 - tw as i32) / 2, top + i as i32 * line_h, scale)
    };
    for (i, (label, value)) in lines.iter().enumerate() {
        let text = format!("{label} {value}");
        let (x, y, scale) = place(i, &text);
        let color = if i % 2 == 0 { NEON_CYAN } else { NEON_PINK };
        draw_text_mut(&mut glow, color, x, y, scale, font, &text);
    }
    let blurred = imageproc::filter::gaussian_blur_f32(&glow, s * 0.012);
    for (p, g) in img.pixels_mut().zip(blurred.pixels()) {
        for (c, gc) in p.0.iter_mut().zip(g.0) {
            *c = c.saturating_add(gc);
        }
    }
    for (i, (label, value)) in lines.iter().enumerate() {
        let text = format!("{label} {value}");
        let (x, y, scale) = place(i, &text);
        let color = if i % 2 == 0 { NEON_CYAN } else { NEON_PINK };
        draw_text_mut(img, Rgb([255, 255, 255]), x, y, scale, font, &text);
        // thin coloured edge
        draw_text_mut(img, color, x + 1, y + 1, scale, font, &text);
        draw_text_mut(img, Rgb([255, 255, 255]), x, y, scale, font, &text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Worst case for JPEG size: per-pixel noise.
    fn noise(side: u32) -> RgbImage {
        let mut s: u32 = 12345;
        RgbImage::from_fn(side, side, |_, _| {
            s = s.wrapping_mul(1_103_515_245).wrapping_add(12345);
            Rgb([(s >> 16) as u8, (s >> 8) as u8, s as u8])
        })
    }

    #[test]
    fn screen_jpeg_fits_limit_and_is_420() {
        let jpeg = encode_for_screen(&noise(400), 90, FAN_LCD_MAX_BYTES).unwrap();
        assert!(jpeg.len() <= FAN_LCD_MAX_BYTES, "{} bytes", jpeg.len());
        let header = turbojpeg::read_header(&jpeg).unwrap();
        assert_eq!(header.subsamp, turbojpeg::Subsamp::Sub2x2);
        assert_eq!((header.width, header.height), (400, 400));
    }
}
