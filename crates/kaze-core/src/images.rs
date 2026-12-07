//! The screen image library (`/var/lib/kaze/images`), shared by the CLI and
//! the app.
//!
//! Images are stored ready for the screens: 480×480 JPEG (the AIO's size;
//! fan screens scale down). Originals are copied aside into `../originals`
//! (never moved or deleted from where they were added), so an image can be
//! reframed later.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::render::{self, Align};

/// Stored side: the largest screen (AIO, 480×480).
pub const SIDE: u32 = 480;

pub fn images_dir() -> PathBuf {
    std::env::var_os("KAZE_IMAGES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/var/lib/kaze/images"))
}

pub fn originals_dir(images: &Path) -> PathBuf {
    images.parent().unwrap_or(images).join("originals")
}

/// Filesystem-friendly stem: lowercase ascii letters, digits, '-', '_'.
fn slug(path: &Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
    let mut out = String::new();
    for c in stem.chars() {
        match c {
            'a'..='z' | '0'..='9' | '-' | '_' => out.push(c),
            'A'..='Z' => out.push(c.to_ascii_lowercase()),
            ' ' | '.' => out.push('-'),
            _ => {}
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() { "image".into() } else { out }
}

/// `dir/stem.ext`, or `dir/stem-2.ext`, `-3`… if taken.
fn unique(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut p = dir.join(format!("{stem}.{ext}"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{stem}-{n}.{ext}"));
        n += 1;
    }
    p
}

/// Bare file names only: never let a name escape the images folder.
fn check_name(name: &str) -> Result<()> {
    anyhow::ensure!(
        !name.is_empty() && !name.contains('/') && !name.starts_with('.'),
        "'{name}': give an image file name, not a path"
    );
    Ok(())
}

/// Write then rename, so the daemon never reads a half-written file.
fn write_atomic(dir: &Path, dest: &Path, bytes: &[u8]) -> Result<()> {
    let stem = dest.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
    let tmp = dir.join(format!(".{stem}.tmp"));
    std::fs::write(&tmp, bytes).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, dest).with_context(|| format!("replacing {}", dest.display()))?;
    Ok(())
}

fn prepare(src: &Path, align: Align) -> Result<Vec<u8>> {
    let img = render::load_square_aligned(src, SIDE, align)?;
    render::encode_for_screen(&img, 92, render::AIO_LCD_MAX_BYTES).with_context(|| format!("{}", src.display()))
}

/// Prepare `src` into the library (`dir`), copying the original aside when
/// `keep_original`. Returns the new image's path.
pub fn add(src: &Path, dir: &Path, align: Align, keep_original: bool) -> Result<PathBuf> {
    anyhow::ensure!(dir.is_dir(), "{} does not exist (is kaze-aio installed?)", dir.display());
    let jpeg = prepare(src, align)?;
    let dest = unique(dir, &slug(src), "jpg");
    write_atomic(dir, &dest, &jpeg)?;
    if keep_original {
        let orig_dir = originals_dir(dir);
        std::fs::create_dir_all(&orig_dir).with_context(|| format!("creating {}", orig_dir.display()))?;
        let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("jpg").to_ascii_lowercase();
        let stem = dest.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
        let orig = unique(&orig_dir, stem, &ext);
        std::fs::copy(src, &orig).with_context(|| format!("copying original to {}", orig.display()))?;
    }
    Ok(dest)
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
    /// Already 480×480 (fast to rotate).
    pub prepared: bool,
    /// Its original was kept, so it can be reframed.
    pub original: Option<PathBuf>,
}

pub fn list(dir: &Path) -> Vec<Entry> {
    render::list_images(dir)
        .into_iter()
        .map(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            Entry {
                bytes: std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
                prepared: image::image_dimensions(&path).is_ok_and(|d| d == (SIDE, SIDE)),
                original: original_of(dir, &path),
                name,
                path,
            }
        })
        .collect()
}

fn original_of(dir: &Path, image: &Path) -> Option<PathBuf> {
    let stem = image.file_stem()?.to_str()?;
    std::fs::read_dir(originals_dir(dir))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.file_stem().and_then(|s| s.to_str()) == Some(stem))
}

/// Remove an image (and its saved original). Returns whether an original
/// was removed too.
pub fn remove(dir: &Path, name: &str) -> Result<bool> {
    check_name(name)?;
    let path = dir.join(name);
    anyhow::ensure!(path.is_file(), "{name}: not in {}", dir.display());
    let original = original_of(dir, &path);
    std::fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
    if let Some(o) = &original {
        let _ = std::fs::remove_file(o);
    }
    Ok(original.is_some())
}

/// Re-crop an image from its saved original, keeping a different side.
pub fn reframe(dir: &Path, name: &str, align: Align) -> Result<()> {
    check_name(name)?;
    let path = dir.join(name);
    anyhow::ensure!(path.is_file(), "{name}: not in {}", dir.display());
    let original = original_of(dir, &path).with_context(|| format!("{name}: no saved original to reframe from"))?;
    let jpeg = prepare(&original, align)?;
    write_atomic(dir, &path, &jpeg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_is_safe() {
        assert_eq!(slug(Path::new("/x/Neon City (4K).JPG")), "neon-city-4k");
        assert_eq!(slug(Path::new("ação.png")), "ao");
        assert_eq!(slug(Path::new("....jpg")), "image");
        assert_eq!(slug(Path::new("../../etc/passwd")), "passwd");
    }

    #[test]
    fn add_list_reframe_remove() {
        let root = std::env::temp_dir().join(format!("kaze-img-test-{}", std::process::id()));
        let dir = root.join("images");
        std::fs::create_dir_all(&dir).unwrap();
        let src = root.join("Wide Photo.png");
        // Left half red, right half blue: the crop side shows in the result.
        let mut img = image::RgbImage::from_pixel(900, 300, image::Rgb([255, 0, 0]));
        for x in 450..900 {
            for y in 0..300 {
                img.put_pixel(x, y, image::Rgb([0, 0, 255]));
            }
        }
        img.save(&src).unwrap();

        let a = add(&src, &dir, Align::Left, true).unwrap();
        let b = add(&src, &dir, Align::Center, false).unwrap();
        assert_eq!(a.file_name().unwrap(), "wide-photo.jpg");
        assert_eq!(b.file_name().unwrap(), "wide-photo-2.jpg");
        assert!(src.exists(), "source must be left alone");

        let entries = list(&dir);
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|e| e.prepared));
        let by = |n: &str| entries.iter().find(|e| e.name == n).unwrap();
        assert!(by("wide-photo.jpg").original.is_some());
        assert!(by("wide-photo-2.jpg").original.is_none());

        let red = |p: &Path| image::open(p).unwrap().to_rgb8().get_pixel(240, 240)[0] > 200;
        assert!(red(&a));
        reframe(&dir, "wide-photo.jpg", Align::Right).unwrap();
        assert!(!red(&a));
        assert!(reframe(&dir, "wide-photo-2.jpg", Align::Right).is_err(), "no original kept");

        assert!(remove(&dir, "wide-photo.jpg").unwrap());
        assert!(!a.exists() && b.exists());
        assert!(remove(&dir, "../originals/x.png").is_err());
        assert!(remove(&dir, ".hidden").is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
