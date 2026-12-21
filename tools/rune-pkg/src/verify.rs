//! Tests + headless snapshot checks for the configured scenes.

use std::env;
use std::fs;
use std::path::Path;
use std::process::Command;

use crate::prelude::*;

// ---------------------------------------------------------------- Verify

/// Tests + the headless scenes listed in the config; snapshots force CPU rendering (Metal detection crashes on older macOS).
pub(crate) fn verify(root: &Path) -> Result<(), String> {
    let cfg = load_config(root)?;
    run("cargo", &["test", "--workspace"], root)?;
    if cfg.verify.scenes.is_empty() {
        return Ok(());
    }
    // The scenes share one binary: `cargo run` would re-run cargo's lock and version checks for every scene.
    run("cargo", &["build"], root)?;
    let bin =
        target_dir(root)
            .join("debug")
            .join(format!("{}{}", cfg.bin, env::consts::EXE_SUFFIX));
    let out = std::env::temp_dir();
    for scene in &cfg.verify.scenes {
        let png = out.join(format!("{}-verify-{scene}.png", cfg.bin));
        let _ = fs::remove_file(&png);
        let status = Command::new(&bin)
            .args([
                "--snap",
                &png.to_string_lossy(),
                "--scene",
                scene,
                "--size",
                &cfg.verify.size,
                "--scale",
                "1",
            ])
            .env(
                "RUNE_CPU_FIRST",
                std::env::var("RUNE_CPU_FIRST").unwrap_or_else(|_| "only".into()),
            )
            .current_dir(root)
            .status()
            .map_err(|e| format!("{}: {e}", bin.display()))?;
        if !status.success() {
            return Err(format!("scene {scene} snapshot failed"));
        }
        let bytes = fs::metadata(&png).map_or(0, |m| m.len());
        if bytes < 5_000 {
            return Err(format!(
                "scene {scene} snapshot is only {bytes} bytes, likely blank: {}",
                png.display()
            ));
        }
        println!("==> {scene}: {} KiB", bytes / 1024);
    }
    Ok(())
}
