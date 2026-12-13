//! Still images for the fan LCDs.

use std::process::Command;

use ab_glyph::{FontVec, PxScale};
use anyhow::{anyhow, Context, Result};
use image::{Rgb, RgbImage};
use imageproc::drawing::{draw_filled_circle_mut, draw_text_mut, text_size};

use crate::hud::{HudPos, HudSize, Line, Overlay, Ring};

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

/// A font by fontconfig family ("Hack", "Noto Sans:bold"), bold unless a
/// style is given. Cached; None (and a warning once) if it is not installed.
pub fn named_font(family: &str) -> Option<std::sync::Arc<FontVec>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    static CACHE: Mutex<Option<HashMap<String, Option<Arc<FontVec>>>>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap();
    let cache = cache.get_or_insert_with(HashMap::new);
    if let Some(f) = cache.get(family) {
        return f.clone();
    }
    let pattern = if family.contains(':') { family.to_string() } else { format!("{family}:bold") };
    let want = family.split(':').next().unwrap_or(family).trim().to_lowercase();
    let font = Command::new("fc-match")
        .args(["-f", "%{family}\n%{file}", &pattern])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            let out = String::from_utf8_lossy(&o.stdout).into_owned();
            let (fam, file) = out.split_once('\n')?;
            // fc-match always answers; only accept the family asked for.
            fam.to_lowercase().split(',').any(|f| f.trim() == want).then(|| file.to_string())
        })
        .and_then(|file| std::fs::read(file).ok())
        .and_then(|bytes| FontVec::try_from_vec(bytes).ok())
        .map(Arc::new);
    if font.is_none() {
        tracing::warn!("font '{family}' not found (install it under /usr/share/fonts); using the default");
    }
    cache.insert(family.to_string(), font.clone());
    font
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
    crate::hud::label(name)
}

/// Neon HUD lines (label, value) over the lower part of the image.
pub fn draw_hud(img: &mut RgbImage, font: &FontVec, lines: &[(String, String)]) {
    draw_overlay(img, font, &Overlay::lines(lines));
}

fn rgb(c: [u8; 3]) -> Rgb<u8> {
    Rgb(c)
}

/// Multiply rows `y0..y1` (or the whole image) by `k`.
fn darken(img: &mut RgbImage, y0: u32, y1: u32, k: f32) {
    let w = img.width();
    for y in y0..y1.min(img.height()) {
        for x in 0..w {
            for c in &mut img.get_pixel_mut(x, y).0 {
                *c = (*c as f32 * k) as u8;
            }
        }
    }
}

/// Text centred horizontally on `cx`, roughly vertically on `cy`.
fn text_at(img: &mut RgbImage, font: &FontVec, px: f32, cx: f32, cy: f32, text: &str, color: Rgb<u8>) {
    let scale = PxScale::from(px);
    let (w, _) = text_size(scale, font, text);
    // draw_text_mut's y is the top of the line box.
    draw_text_mut(img, color, (cx - w as f32 / 2.0) as i32, (cy - px * 0.5) as i32, scale, font, text);
}

/// A 300° ring around the round screen (gap at the bottom), filled
/// `ring.fill` %. With zones, the track is tinted green / orange / red and
/// notched where each level starts.
fn draw_ring(img: &mut RgbImage, glow: &mut RgbImage, ring: &Ring) {
    let (fill, color) = (ring.fill, ring.color);
    let (w, h) = (img.width(), img.height());
    let s = h.min(w) as f32;
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let r_out = s * 0.485;
    let th = s * 0.042;
    let mid = r_out - th / 2.0;
    const START: f32 = 120.0;
    const SPAN: f32 = 300.0;
    let end = SPAN * fill as f32 / 100.0;
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let d = (dx * dx + dy * dy).sqrt();
            let cover = (th / 2.0 - (d - mid).abs() + 0.5).clamp(0.0, 1.0);
            if cover <= 0.0 {
                continue;
            }
            let t = (dy.atan2(dx).to_degrees() - START).rem_euclid(360.0);
            if t > SPAN {
                continue;
            }
            let pct = t / SPAN * 100.0;
            // A notch ~1.6° wide at each level boundary.
            let notch = ring.zones.is_some_and(|(z, _)| z.iter().any(|&b| (pct - b as f32).abs() * SPAN / 100.0 < 0.8));
            if notch {
                continue;
            }
            let filled = fill > 0 && t <= end;
            let (col, a) = match (filled, ring.zones) {
                (true, _) => (color, 0.95 * cover),
                (false, Some((z, lc))) => {
                    let i = if pct >= z[1] as f32 { 2 } else if pct >= z[0] as f32 { 1 } else { 0 };
                    (lc[i], 0.30 * cover)
                }
                (false, None) => ([255, 255, 255], 0.24 * cover),
            };
            let p = img.get_pixel_mut(x, y);
            for (c, k) in p.0.iter_mut().zip(col) {
                *c = (*c as f32 * (1.0 - a) + k as f32 * a) as u8;
            }
            if filled {
                // Half strength: the glow is added on top and would push
                // orange to yellow.
                let g = glow.get_pixel_mut(x, y);
                for (c, k) in g.0.iter_mut().zip(col) {
                    *c = (k as f32 * cover * 0.5) as u8;
                }
            }
        }
    }
}

/// Draw a screen's overlay: optional ring, clock, big number and lines,
/// with a neon glow, kept inside the inscribed circle (and the ring).
pub fn draw_overlay(img: &mut RgbImage, font: &FontVec, o: &Overlay) {
    if o.is_empty() {
        return;
    }
    let custom = o.font.as_deref().and_then(named_font);
    let font: &FontVec = custom.as_deref().unwrap_or(font);
    let (w, h) = (img.width(), img.height());
    let s = h.min(w) as f32;
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let px = s * match o.size {
        HudSize::Small => 0.085,
        HudSize::Medium => 0.11,
        HudSize::Large => 0.135,
    };
    // Room to stay in: inside the ring if there is one.
    let r_free = if o.ring.is_some() { s * 0.43 } else { s * 0.48 };
    let width = |p: f32, t: &str| text_size(PxScale::from(p), font, t).0 as f32;
    // Shrink `p` until a row `row_w(p)` wide fits the circle at height `y`.
    let fit = |p: f32, y: f32, row_w: &dyn Fn(f32) -> f32| {
        let dy = (y - cy).abs() + p * 0.4;
        let room = 2.0 * (r_free * r_free - dy * dy).max(0.0).sqrt() * 0.94;
        let rw = row_w(p);
        if rw > room && rw > 0.0 { p * room / rw } else { p }
    };

    // Each text: (size, centre x, centre y, text, glow colour, fill colour).
    type Text = (f32, f32, f32, String, [u8; 3], [u8; 3]);
    let mut texts: Vec<Text> = Vec::new();
    // Label and number side by side, each item after the other.
    let row = |texts: &mut Vec<Text>, p: f32, y: f32, items: &[&Line]| {
        let gap = |p: f32| p * 0.3;
        let item_w = |p: f32, l: &Line| width(p, &l.label) + gap(p) + width(p, &l.value);
        let row_w = |p: f32| items.iter().map(|l| item_w(p, l)).sum::<f32>() + p * 0.8 * (items.len() as f32 - 1.0);
        let p = fit(p, y, &row_w);
        let mut x = cx - row_w(p) / 2.0;
        for l in items {
            let lw = width(p, &l.label);
            texts.push((p, x + lw / 2.0, y, l.label.clone(), l.color, l.label_fill));
            let vx = x + lw + gap(p);
            let vw = width(p, &l.value);
            texts.push((p, vx + vw / 2.0, y, l.value.clone(), l.value_glow, l.value_fill));
            x += item_w(p, l) + p * 0.8;
        }
    };
    // The clock sits at the top, inside the ring; its bottom edge is where
    // the lines may start.
    let clock_px = s * match o.clock_size {
        HudSize::Small => 0.07,
        HudSize::Medium => 0.10,
        HudSize::Large => 0.13,
    };
    let clock_y = s * 0.115 + clock_px * 0.5;
    let clock_bottom = clock_y + clock_px * 0.6;
    if let Some(c) = &o.clock {
        texts.push((clock_px, cx, clock_y, c.clone(), o.clock_glow, o.clock_fill));
    }
    if let Some(b) = &o.big {
        if o.band {
            darken(img, 0, h, 0.55);
        }
        texts.push((s * 0.065, cx, s * 0.31, b.label.clone(), b.color, b.label_fill));
        texts.push((s * 0.25, cx, s * 0.47, b.value.clone(), b.value_glow, b.value_fill));
        // The other values in rows of two under the big number.
        let lpx = px * 0.72;
        for (r, pair) in o.lines.chunks(2).enumerate() {
            let items: Vec<&Line> = pair.iter().collect();
            row(&mut texts, lpx, s * 0.645 + r as f32 * lpx * 1.3, &items);
        }
    } else if !o.lines.is_empty() {
        // Room for the lines: under the clock, above the bottom edge.
        let (y_min, y_max) = (if o.clock.is_some() { clock_bottom + s * 0.02 } else { s * 0.12 }, s * 0.86);
        let n = o.lines.len() as f32;
        let px = px.min((y_max - y_min) / (1.18 * n));
        let line_h = px * 1.18;
        let total = line_h * n;
        let top = match o.position {
            HudPos::Top => if o.clock.is_some() { y_min } else { s * 0.18 },
            HudPos::Center => s * 0.5 - total / 2.0,
            HudPos::Bottom => s * 0.80 - total,
        }
        .clamp(y_min, y_max - total);
        if o.band {
            let y0 = (top - line_h * 0.2).max(0.0) as u32;
            darken(img, y0, (top + total + line_h * 0.2) as u32, 0.4);
        }
        for (i, l) in o.lines.iter().enumerate() {
            row(&mut texts, px, top + line_h * (i as f32 + 0.5), &[l]);
        }
    }

    // Glow: ring and text on a black layer, blurred, added onto the image.
    let mut glow = RgbImage::new(w, h);
    if let Some(r) = &o.ring {
        draw_ring(img, &mut glow, r);
    }
    for (p, x, y, t, c, _) in &texts {
        text_at(&mut glow, font, *p, *x, *y, t, rgb(*c));
    }
    let blurred = imageproc::filter::gaussian_blur_f32(&glow, s * 0.012);
    for (p, g) in img.pixels_mut().zip(blurred.pixels()) {
        for (c, gc) in p.0.iter_mut().zip(g.0) {
            *c = c.saturating_add(gc);
        }
    }
    // Crisp text with a thin coloured edge.
    for (p, x, y, t, c, f) in &texts {
        text_at(img, font, *p, *x + 1.0, *y + 1.0, t, rgb(*c));
        text_at(img, font, *p, *x, *y, t, rgb(*f));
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
