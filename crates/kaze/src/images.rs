//! `kaze images`: manage the screen image folder (logic in kaze_core::images).

use std::path::PathBuf;

use anyhow::{bail, Result};
use kaze_core::images::{self, SIDE};
use kaze_core::render::Align;

pub fn add(files: &[PathBuf], align: Align, keep_original: bool) -> Result<()> {
    let dir = images::images_dir();
    let (mut ok, mut failed) = (0, 0);
    for src in files {
        match images::add(src, &dir, align, keep_original) {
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

pub fn list() -> Result<()> {
    let dir = images::images_dir();
    let entries = images::list(&dir);
    if entries.is_empty() {
        println!("no images in {}", dir.display());
        return Ok(());
    }
    for e in &entries {
        let note = if e.prepared { "" } else { "  (not prepared — re-add for faster rotation)" };
        let orig = if e.original.is_some() { "" } else { "  (no original)" };
        println!("  {:>5} KB  {}{note}{orig}", e.bytes / 1024, e.name);
    }
    println!("\n{} image(s) in {} ({SIDE}×{SIDE})", entries.len(), dir.display());
    Ok(())
}

pub fn rm(names: &[String]) -> Result<()> {
    let dir = images::images_dir();
    let mut failed = false;
    for name in names {
        match images::remove(&dir, name) {
            Ok(orig) => println!("✓ removed {name}{}", if orig { " (and its saved original)" } else { "" }),
            Err(e) => {
                failed = true;
                eprintln!("✗ {e:#}");
            }
        }
    }
    if failed {
        bail!("some images were not removed");
    }
    Ok(())
}
