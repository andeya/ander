//! Multi-platform orchestration: run platforms in config order, collect failures
//! without aborting.

use std::path::Path;

use crate::prelude::*;

/// Package all platforms: one platform failing does not stop the rest, and the
/// result is reported once at the end.
///
/// The platform list and order come from `[rune-pkg] all` in `rune.toml`. Artifacts
/// land uniformly under `<out>/<platform>/`; the root `manifest.json` is written when
/// everything finishes.
pub(crate) fn all(root: &Path, rest: &[String]) -> Result<(), String> {
    let (rest, out) = take_out(rest)?;
    let flags = all_flags(&rest)?;
    let dry_run = flags.iter().any(|a| a == "--dry-run");
    let profile = profile_of(&flags)?.dir();
    let cfg = load_config(root)?;
    let platforms = parse_platforms(&cfg.all)?;
    let base = out
        .as_deref()
        .map_or_else(|| root.join(&cfg.out_dir), |dir| root.join(dir));
    let started = std::time::Instant::now();
    let mut failed = Vec::new();
    let mut done = Vec::new();
    for platform in platforms {
        let label = platform.label();
        println!("\n==> {label}");
        let step_started = std::time::Instant::now();
        let mut args = if platform == Platform::Mac {
            with_dmg(&flags)
        } else {
            flags.clone()
        };
        if let Some(dir) = &out {
            args.push("--out-dir".to_owned());
            args.push(dir.clone());
        }
        match platform.run(root, &args) {
            Ok(()) => {
                println!(
                    "<== {label} done ({:.0}s)",
                    step_started.elapsed().as_secs_f64()
                );
                done.push((platform, profile));
            }
            Err(why) => {
                let took = step_started.elapsed().as_secs_f64();
                eprintln!("!! {label} failed ({took:.0}s): {why}");
                failed.push((label, why));
            }
        }
    }
    if !dry_run && !done.is_empty() {
        write_root_manifest(&base, &cfg, &done)?;
    }
    match failure_summary(&failed) {
        Some(why) => Err(why),
        None => {
            println!(
                "\nAll done ({:.0}s), artifacts in {}",
                started.elapsed().as_secs_f64(),
                base.display()
            );
            Ok(())
        }
    }
}

/// `all` only accepts flags every platform recognizes; mixing in `--dmg`/`--abi`/
/// `--target` etc. would be passed through verbatim to `rune` by another platform's
/// step and fail immediately with `unknown argument`.
pub(crate) fn all_flags(rest: &[String]) -> Result<Vec<String>, String> {
    for arg in rest {
        match arg.as_str() {
            "--release" | "--debug" | "--dry-run" => {}
            other => {
                return Err(format!(
                    "cargo rune-pkg all only accepts --release / --debug / --dry-run; use \
                     the matching subcommand for `{other}` (cargo rune-pkg mac / android / ios / windows)"
                ));
            }
        }
    }
    profile_of(rest)?;
    Ok(rest.to_vec())
}

/// The macOS step always adds `--dmg`; a duplicate `--dmg` would be passed downstream
/// twice.
pub(crate) fn with_dmg(rest: &[String]) -> Vec<String> {
    let mut args = rest.to_vec();
    if !args.iter().any(|a| a == "--dmg") {
        args.push("--dmg".to_owned());
    }
    args
}

/// Returns `None` when everything succeeded, otherwise one line naming the failed
/// platforms and their reasons.
pub(crate) fn failure_summary(failed: &[(&str, String)]) -> Option<String> {
    if failed.is_empty() {
        return None;
    }
    let reasons: Vec<String> = failed
        .iter()
        .map(|(label, why)| format!("{label} ({why})"))
        .collect();
    Some(format!(
        "{} platform(s) failed to package: {}",
        failed.len(),
        reasons.join(", ")
    ))
}
