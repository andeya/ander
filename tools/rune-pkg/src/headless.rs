//! `headless`: render scenes offscreen, one process writing both the PNG and the layout
//! tree, and optionally compare against a baseline.

use std::fs;
use std::path::Path;

use crate::prelude::*;

pub(crate) fn headless_theme(value: &str) -> Result<&'static str, String> {
    match value {
        "auto" => Ok("auto"),
        "light" => Ok("light"),
        "dark" => Ok("dark"),
        other => Err(format!("--theme `{other}` must be auto, light, or dark")),
    }
}

/// One scene's command line: the shared snapshot shape plus `--tree` and `--theme`. Upstream
/// writes the tree at the snap frame, so one process yields both artifacts.
pub(crate) fn headless_argv(
    bin: &Path,
    scene: &str,
    size: &str,
    theme: &str,
    png: &Path,
    tree: &Path,
    extra: &[String],
) -> Vec<String> {
    let mut tail = vec![
        "--tree".to_string(),
        tree.to_string_lossy().into_owned(),
        "--theme".to_string(),
        theme.to_string(),
    ];
    tail.extend(extra.iter().cloned());
    scene_args(bin, scene, size, png, &tail)
}

/// Byte-compares same-named files under `out` with `baseline`; the row text is printed
/// by the caller, which decides whether a difference is fatal.
pub(crate) fn compare_artifacts(
    baseline: &Path,
    out: &Path,
    names: &[String],
) -> Vec<(String, String)> {
    let mut rows = Vec::with_capacity(names.len());
    for name in names {
        let want = fs::read(baseline.join(name));
        let got = fs::read(out.join(name));
        let status = match (want, got) {
            (Ok(want), Ok(got)) if want == got => "same".to_string(),
            (Ok(want), Ok(got)) => format!("differs ({} vs {} bytes)", got.len(), want.len()),
            _ => "missing".to_string(),
        };
        rows.push((name.clone(), status));
    }
    rows
}

/// The value of one of this command's own flags at `args[*i]`: `--flag=value` or
/// `--flag value`. `Ok(None)` when `args[*i]` is a different flag; a missing, empty, or
/// flag-like value is an error naming the flag instead of a scene named `--theme`.
fn take_value<'a>(
    args: &'a [String],
    i: &mut usize,
    flag: &str,
    expected: &str,
) -> Result<Option<&'a str>, String> {
    let arg = &args[*i];
    if let Some(value) = arg
        .strip_prefix(flag)
        .and_then(|rest| rest.strip_prefix('='))
    {
        if value.is_empty() {
            return Err(format!("{flag} requires {expected}"));
        }
        return Ok(Some(value));
    }
    if arg != flag {
        return Ok(None);
    }
    *i += 1;
    let value = args
        .get(*i)
        .ok_or_else(|| format!("{flag} requires {expected}"))?;
    if value.is_empty() {
        return Err(format!("{flag} requires {expected}"));
    }
    if value.starts_with('-') {
        return Err(format!("{flag} requires {expected}, found `{value}`"));
    }
    Ok(Some(value))
}

pub(crate) fn headless(root: &Path, args: &[String]) -> Result<(), String> {
    let profile = profile_or(args, Profile::Debug)?;
    let (args, out) = take_out(args)?;
    let (args, features) = split_features(&args)?;
    let mut scenes = Vec::new();
    let mut theme = "dark".to_string();
    let mut size: Option<String> = None;
    let mut baseline: Option<String> = None;
    let mut list = false;
    let mut dry_run = false;
    let mut forwarded = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--list" => list = true,
            "--dry-run" => dry_run = true,
            // Consumed by profile_or above.
            "--release" | "--debug" => {}
            _ => {
                if let Some(value) = take_value(&args, &mut i, "--scene", "a scene name")? {
                    scenes.push(value.to_string());
                } else if let Some(value) =
                    take_value(&args, &mut i, "--theme", "auto, light, or dark")?
                {
                    theme = headless_theme(value)?.to_string();
                } else if let Some(value) = take_value(&args, &mut i, "--size", "WIDTHxHEIGHT")? {
                    size = Some(value.to_string());
                } else if let Some(value) = take_value(&args, &mut i, "--baseline", "a directory")?
                {
                    baseline = Some(value.to_string());
                } else {
                    forwarded.push(args[i].clone());
                }
            }
        }
        i += 1;
    }

    let cfg = load_config(root)?;
    if list {
        if !scenes.is_empty() {
            return Err("--list prints the app's own scene list; drop --scene".to_string());
        }
        let bin = if dry_run {
            bin_path(root, &cfg, profile)
        } else {
            build_bin(root, &cfg, profile, &features)?
        };
        let cmd = vec![
            bin.to_string_lossy().into_owned(),
            "--list-scenes".to_string(),
        ];
        if dry_run {
            println!("+ {}", shown_argv(&cmd));
            return Ok(());
        }
        return run_scene(&cmd, root);
    }

    let scenes = if scenes.is_empty() {
        cfg.verify.scenes.clone()
    } else {
        scenes
    };
    if scenes.is_empty() {
        return Err("no scenes: add [rune-pkg.verify] scenes or pass --scene <name>".to_string());
    }
    let size = size.unwrap_or_else(|| cfg.verify.size.clone());
    let out_dir = root
        .join(out.as_deref().unwrap_or("target/dev"))
        .join("headless");
    let bin = if dry_run {
        bin_path(root, &cfg, profile)
    } else {
        build_bin(root, &cfg, profile, &features)?
    };
    if !dry_run {
        fs::create_dir_all(&out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;
    }

    let mut names = Vec::new();
    for scene in &scenes {
        let png = out_dir.join(format!("{scene}-{theme}.png"));
        let tree = out_dir.join(format!("{scene}-{theme}.json"));
        let cmd = headless_argv(&bin, scene, &size, &theme, &png, &tree, &forwarded);
        names.push(format!("{scene}-{theme}.png"));
        names.push(format!("{scene}-{theme}.json"));
        if dry_run {
            println!("+ {}", shown_argv(&cmd));
            continue;
        }
        run_scene(&cmd, root).map_err(|why| format!("scene {scene} failed: {why}"))?;
        for path in [&png, &tree] {
            let bytes = fs::metadata(path).map_or(0, |meta| meta.len());
            if bytes == 0 {
                return Err(format!("scene {scene}: {} was not written", path.display()));
            }
            if path == &png && bytes < 5_000 {
                eprintln!(
                    "!! scene {scene}: {} is {bytes} bytes, likely blank",
                    path.display()
                );
            }
            println!("==> {} ({} bytes)", path.display(), bytes);
        }
    }

    if dry_run {
        return Ok(());
    }
    if let Some(base) = baseline {
        let base_root = root.join(&base);
        if !base_root.is_dir() {
            return Err(format!("no baseline directory {}", base_root.display()));
        }
        // Accept either a previous `-o` root (`<root>/headless/…`) or the artifact
        // directory itself, since both are what a user has after a run.
        let base_dir = if base_root.join("headless").is_dir() {
            base_root.join("headless")
        } else {
            base_root
        };
        let rows = compare_artifacts(&base_dir, &out_dir, &names);
        let mut differing = Vec::new();
        for (name, status) in rows {
            println!("{name}: {status}");
            if status != "same" {
                differing.push(name);
            }
        }
        if !differing.is_empty() {
            return Err(format!(
                "headless output differs from baseline `{base}`: {} (inspect with `git diff --no-index {}/{first} {}/{first}`)",
                differing.join(", "),
                base,
                out_dir.display(),
                first = differing[0]
            ));
        }
    }
    Ok(())
}
