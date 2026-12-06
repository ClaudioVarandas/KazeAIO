//! `lianctl images`: manage the screen image folder.
//!
//! Images are stored ready for the screens: 480×480 JPEG (the AIO's size;
//! fan screens scale down). Originals are copied aside, never moved or
//! deleted from where you added them.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use lianctl_core::render::{self, Align};

/// Stored side: the largest screen (AIO, 480×480).
const SIDE: u32 = 480;

pub fn images_dir() -> PathBuf {
    std::env::var_os("LIANCTL_IMAGES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/var/lib/lianctl/images"))
}

fn originals_dir(images: &Path) -> PathBuf {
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

pub fn add(files: &[PathBuf], align: Align, keep_original: bool) -> Result<()> {
    let dir = images_dir();
    anyhow::ensure!(
        dir.is_dir(),
        "{} does not exist — run packaging/install-system.sh first",
        dir.display()
    );
    let originals = originals_dir(&dir);
    if keep_original {
        std::fs::create_dir_all(&originals)
            .with_context(|| format!("creating {}", originals.display()))?;
    }

    let (mut ok, mut failed) = (0, 0);
    for src in files {
        match add_one(src, &dir, keep_original.then_some(originals.as_path()), align) {
            Ok(dest) => {
                ok += 1;
                println!("✓ {}  →  {}", src.display(), dest.display());
            }
            Err(e) => {
                failed += 1;
                eprintln!("✗ {e:#}"); // errors already name the file
            }
        }
    }
    println!(
        "\n{ok} added{}. The screens pick them up at their next rotation.",
        if failed > 0 { format!(", {failed} failed") } else { String::new() }
    );
    if failed > 0 && ok == 0 {
        bail!("nothing added");
    }
    Ok(())
}

fn add_one(src: &Path, dir: &Path, originals: Option<&Path>, align: Align) -> Result<PathBuf> {
    let img = render::load_square_aligned(src, SIDE, align)?;
    let jpeg = render::encode_for_screen(&img, 92, render::AIO_LCD_MAX_BYTES)
        .with_context(|| format!("{}", src.display()))?;
    let stem = slug(src);
    let dest = unique(dir, &stem, "jpg");
    // Write then rename, so the daemon never reads a half-written file.
    let tmp = dir.join(format!(".{stem}.tmp"));
    std::fs::write(&tmp, &jpeg).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, &dest)?;
    if let Some(orig_dir) = originals {
        let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("jpg").to_ascii_lowercase();
        let final_stem = dest.file_stem().and_then(|s| s.to_str()).unwrap_or(&stem);
        let orig = unique(orig_dir, final_stem, &ext);
        std::fs::copy(src, &orig).with_context(|| format!("copying original to {}", orig.display()))?;
    }
    Ok(dest)
}

pub fn list() -> Result<()> {
    let dir = images_dir();
    let files = render::list_images(&dir);
    if files.is_empty() {
        println!("no images in {}", dir.display());
        return Ok(());
    }
    for f in &files {
        let kb = std::fs::metadata(f).map(|m| m.len() / 1024).unwrap_or(0);
        let dims = image::image_dimensions(f).map(|(w, h)| format!("{w}x{h}")).unwrap_or("?".into());
        let note = if dims == format!("{SIDE}x{SIDE}") { "" } else { "  (not prepared — re-add for faster rotation)" };
        println!("  {:>5} KB  {:>9}  {}{note}", kb, dims, f.file_name().unwrap().to_string_lossy());
    }
    println!("\n{} image(s) in {}", files.len(), dir.display());
    Ok(())
}

pub fn rm(names: &[String]) -> Result<()> {
    let dir = images_dir();
    let originals = originals_dir(&dir);
    for name in names {
        // Names only: never let a path escape the images folder.
        anyhow::ensure!(
            !name.contains('/') && !name.starts_with('.'),
            "'{name}': give a file name from `lianctl images list`, not a path"
        );
        let path = dir.join(name);
        if !path.is_file() {
            eprintln!("✗ {name}: not in {}", dir.display());
            continue;
        }
        std::fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
        let mut removed_orig = 0;
        if let Ok(entries) = std::fs::read_dir(&originals) {
            for e in entries.flatten() {
                if e.path().file_stem().and_then(|s| s.to_str()) == Some(stem.as_str()) {
                    let _ = std::fs::remove_file(e.path());
                    removed_orig += 1;
                }
            }
        }
        println!(
            "✓ removed {name}{}",
            if removed_orig > 0 { " (and its saved original)" } else { "" }
        );
    }
    Ok(())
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
    fn add_list_rm_round_trip() {
        let root = std::env::temp_dir().join(format!("lianctl-test-{}", std::process::id()));
        let dir = root.join("images");
        std::fs::create_dir_all(&dir).unwrap();
        let src = root.join("Wide Photo.png");
        image::RgbImage::from_pixel(900, 300, image::Rgb([200, 30, 150])).save(&src).unwrap();

        let originals = originals_dir(&dir);
        std::fs::create_dir_all(&originals).unwrap();
        let a = add_one(&src, &dir, Some(&originals), Align::Center).unwrap();
        let b = add_one(&src, &dir, Some(&originals), Align::Left).unwrap();
        assert_eq!(a.file_name().unwrap(), "wide-photo.jpg");
        assert_eq!(b.file_name().unwrap(), "wide-photo-2.jpg");
        assert_eq!(image::image_dimensions(&a).unwrap(), (SIDE, SIDE));
        assert!(originals.join("wide-photo.png").exists());
        assert!(originals.join("wide-photo-2.png").exists());
        assert!(src.exists(), "source must be left alone");

        std::env::set_var("LIANCTL_IMAGES", &dir);
        rm(&["wide-photo.jpg".into()]).unwrap();
        assert!(!a.exists() && b.exists());
        assert!(!originals.join("wide-photo.png").exists());
        assert!(rm(&["../originals/wide-photo-2.png".into()]).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
