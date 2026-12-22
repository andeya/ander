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
    let (rest, names) = take_platform(&rest)?;
    let (rest, features) = split_features(&rest)?;
    let mut flags = all_flags(&rest)?;
    flags.extend(features);
    let dry_run = has_exact_flag(&flags, "--dry-run");
    let profile = profile_of(&flags)?.dir();
    let cfg = load_config(root)?;
    let names = if names.is_empty() {
        cfg.all.clone()
    } else {
        names
    };
    let platforms = parse_platforms(&names, "cargo rune-pkg all --platform")?;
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
    if let Some(why) = failure_summary(&failed) {
        return Err(why);
    }
    if dry_run {
        println!(
            "\nAll done ({:.0}s), dry run: nothing written",
            started.elapsed().as_secs_f64()
        );
    } else {
        println!(
            "\nAll done ({:.0}s), artifacts in {}",
            started.elapsed().as_secs_f64(),
            base.display()
        );
    }
    Ok(())
}

/// `all` only accepts flags every platform recognizes; mixing in `--abi`/`--target`
/// etc. would be passed through verbatim to `rune` by another platform's step and
/// fail immediately with `unknown argument`.
///
/// `--dmg` is accepted and dropped: `all` always builds the macOS dmg, so naming it
/// explicitly is harmless. Keeping it out of the returned flags prevents the macOS
/// step from passing it twice.
pub(crate) fn all_flags(rest: &[String]) -> Result<Vec<String>, String> {
    let mut flags = Vec::with_capacity(rest.len());
    for arg in rest {
        match arg.as_str() {
            "--release" | "--debug" | "--dry-run" => flags.push(arg.clone()),
            "--dmg" => {}
            other => {
                return Err(format!(
                    "{} (platform-specific flags need their own subcommand: cargo rune-pkg mac / windows / linux / android / ios / wasm)",
                    unknown_arg("all", other)
                ));
            }
        }
    }
    profile_of(rest)?;
    Ok(flags)
}

/// The macOS step always adds `--dmg`; a duplicate `--dmg` would be passed downstream
/// twice.
pub(crate) fn with_dmg(rest: &[String]) -> Vec<String> {
    let mut args = rest.to_vec();
    if !has_exact_flag(&args, "--dmg") {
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
