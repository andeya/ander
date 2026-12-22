//! Tests + headless snapshot checks for the configured scenes.

use std::fs;
use std::path::Path;

use crate::prelude::*;

// ---------------------------------------------------------------- Verify

/// `verify` parses its own flags: it runs no upstream command that could validate
/// them, so anything unknown is a typo. It is debug-only by design: golden PNGs would
/// silently depend on the profile otherwise.
pub(crate) struct VerifyOpts {
    pub(crate) bless: bool,
    pub(crate) dry_run: bool,
    pub(crate) features: Vec<String>,
}

pub(crate) fn verify_cmd(root: &Path, args: &[String]) -> Result<(), String> {
    let (args, features) = split_features(args)?;
    let mut opts = VerifyOpts {
        bless: false,
        dry_run: false,
        features,
    };
    for arg in &args {
        match arg.as_str() {
            "--bless" => opts.bless = true,
            "--dry-run" => opts.dry_run = true,
            "--debug" => {}
            "--release" => {
                return Err(
                    "verify runs the debug profile; release bytes would make the \
                     golden comparison profile-dependent"
                        .into(),
                );
            }
            other => return Err(unknown_arg("verify", other)),
        }
    }
    verify(root, &opts)
}

/// Tests + the headless scenes listed in the config; snapshots force CPU rendering
/// (Metal detection crashes on older macOS).
pub(crate) fn verify(root: &Path, opts: &VerifyOpts) -> Result<(), String> {
    let cfg = load_config(root)?;
    let mut test_argv = vec!["test".to_string(), "--workspace".to_string()];
    test_argv.extend(opts.features.iter().cloned());

    if opts.dry_run {
        println!("+ {}", shown("cargo", &test_argv));
        if cfg.verify.scenes.is_empty() {
            return Ok(());
        }
        let mut build = vec!["build".to_string(), "--bin".to_string(), cfg.bin.clone()];
        build.extend(opts.features.iter().cloned());
        println!("+ {}", shown("cargo", &build));
        let bin = bin_path(root, &cfg, Profile::Debug);
        for scene in &cfg.verify.scenes {
            let png = snapshot_path(root, scene);
            let argv = scene_args(&bin, scene, &cfg.verify.size, &png, &[]);
            println!("+ {}", shown_argv(&argv));
        }
        return Ok(());
    }

    run_env("cargo", &test_argv, root, &[])?;
    if cfg.verify.scenes.is_empty() {
        return Ok(());
    }
    // The scenes share one binary: `cargo run` would re-run cargo's lock and version
    // checks for every scene.
    let bin = build_bin(root, &cfg, Profile::Debug, &opts.features)?;
    let snapshot_dir = root.join("target/rune-pkg/verify");
    fs::create_dir_all(&snapshot_dir)
        .map_err(|e| format!("cannot create {}: {e}", snapshot_dir.display()))?;
    for scene in &cfg.verify.scenes {
        let png = snapshot_path(root, scene);
        let _ = fs::remove_file(&png);
        let argv = scene_args(&bin, scene, &cfg.verify.size, &png, &[]);
        run_scene(&argv, root).map_err(|why| format!("scene {scene} snapshot failed: {why}"))?;
        let bytes = match fs::metadata(&png) {
            Ok(meta) => meta.len(),
            Err(e) => {
                return Err(format!(
                    "scene {scene}: cannot stat snapshot {}: {e}",
                    png.display()
                ));
            }
        };
        if bytes < 5_000 {
            return Err(format!(
                "scene {scene} snapshot is only {bytes} bytes, likely blank: {}",
                png.display()
            ));
        }
        println!("==> {scene}: {} KiB", bytes / 1024);
        if !cfg.verify.golden.is_empty() {
            let golden = root.join(&cfg.verify.golden).join(format!("{scene}.png"));
            check_golden(scene, &png, &golden, opts.bless)?;
        }
    }
    Ok(())
}

/// Under `target/`: a shared temp dir races parallel `verify` runs from two checkouts
/// of the same project, and a file there outlives the run.
fn snapshot_path(root: &Path, scene: &str) -> std::path::PathBuf {
    root.join("target/rune-pkg/verify")
        .join(format!("{scene}.png"))
}

/// Byte-compares a scene snapshot with its golden file, or writes the golden
/// when `bless` is set. Byte equality is intentional: a pixel change must fail,
/// and PNG encoders are pinned with the pinned toolchain.
pub(crate) fn check_golden(
    scene: &str,
    png: &Path,
    golden: &Path,
    bless: bool,
) -> Result<(), String> {
    if bless {
        if let Some(parent) = golden.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        fs::copy(png, golden)
            .map_err(|e| format!("cannot write golden {}: {e}", golden.display()))?;
        println!("==> {scene}: blessed {}", golden.display());
        return Ok(());
    }
    let want = fs::read(golden).map_err(|e| {
        format!(
            "scene {scene}: cannot read golden {}: {e} (run `cargo rune-pkg verify --bless`)",
            golden.display()
        )
    })?;
    let got = fs::read(png).map_err(|e| format!("scene {scene}: cannot read snapshot: {e}"))?;
    if want == got {
        return Ok(());
    }
    Err(format!(
        "scene {scene}: snapshot differs from {} ({} vs {} bytes); inspect both and rerun `cargo rune-pkg verify --bless`",
        golden.display(),
        got.len(),
        want.len()
    ))
}
