//! Linux: zigbuild cross-compilation, deb naming, and artifact paths.

use std::path::Path;

use crate::prelude::*;

/// Linux: run directly on a Linux host; elsewhere, zigbuild the ELF first and then let rune
/// package it.
pub(crate) fn linux(root: &Path, args: &[String]) -> Result<(), String> {
    let cfg = load_config(root)?;
    let profile = profile_of(args)?;
    let (args, out) = take_out(args)?;
    let args = &args;
    let layout = Layout::new(root, &cfg, Platform::Linux, out.as_deref(), profile.dir());
    let target_given = args
        .iter()
        .any(|a| a == "--target" || a.starts_with("--target="));
    let mut target = required_value(args, "--target")?.map(str::to_owned);
    let cross = !cfg!(target_os = "linux");
    if cross {
        if target.is_none() {
            target = Some(linux_triple_for(std::env::consts::ARCH).to_string());
        }
        let triple = target.as_deref().unwrap_or_default();
        if !triple.contains("-linux-") {
            return Err(format!("--target {triple} is not a Linux target"));
        }
    }
    let mut argv = vec!["bundle".to_string()];
    argv.extend(linux_formats(args));
    argv.extend(args.iter().filter(|a| *a != "--release").cloned());
    argv.push("--out-dir".into());
    argv.push(layout.dir().to_string_lossy().into_owned());
    if cross && !target_given {
        argv.push("--target".into());
        argv.push(target.clone().unwrap_or_default());
    }
    // rune.toml's icon/category is macOS .icns and UTI; the Linux desktop needs png/svg and a
    // FreeDesktop category.
    if !args
        .iter()
        .any(|a| a == "--icon" || a.starts_with("--icon="))
    {
        argv.push("--icon".into());
        argv.push(cfg.linux.icon.clone());
    }
    if !args
        .iter()
        .any(|a| a == "--category" || a.starts_with("--category="))
    {
        argv.push("--category".into());
        argv.push(cfg.linux.category.clone());
    }
    let arch = target
        .as_deref()
        .and_then(target_arch)
        .or_else(|| Some(std::env::consts::ARCH).filter(|a| deb_arch(a).is_some()))
        .ok_or_else(|| "Rune deb packages only support x86_64 / aarch64".to_string())?;
    if args.iter().any(|a| a == "--dry-run") {
        println!("command: rune {}", argv.join(" "));
        if cross {
            println!(
                "cross-compile: cargo zigbuild {}--target {}",
                if matches!(profile, Profile::Release) {
                    "--release "
                } else {
                    ""
                },
                target.as_deref().unwrap_or_default()
            );
        }
        if linux_wants_deb(args) {
            println!(
                "expected artifact: {}/{} (platform directory is managed by rune-pkg)",
                layout.dir().display(),
                deb_artifact_name(root, arch)?
            );
        }
        return Ok(());
    }
    if cross
        && !args
            .iter()
            .any(|a| a == "--bin-path" || a.starts_with("--bin-path="))
    {
        let triple = target.as_deref().unwrap_or_default();
        let bin = build_linux_cross(root, triple, profile.dir())?;
        argv.push("--bin-path".into());
        argv.push(bin);
    }
    rune(root, &argv, &[])?;
    layout.record(&cfg)?;
    let dir = layout.dir();
    if linux_wants_deb(args) {
        let deb = dir.join(deb_artifact_name(root, arch)?);
        if deb.is_file() {
            println!("==> {}", deb.display());
        } else {
            println!(
                "==> artifact in {} (rune output is authoritative)",
                dir.display()
            );
        }
    }
    Ok(())
}

/// Default to deb only (no appimagetool dependency); with `--format appimage`, don't report a
/// deb path that doesn't exist.
pub(crate) fn linux_wants_deb(args: &[String]) -> bool {
    if !linux_formats(args).is_empty() {
        return true;
    }
    let mut deb = false;
    let mut i = 0;
    while i < args.len() {
        let value = if let Some(value) = args[i].strip_prefix("--format=") {
            Some(value)
        } else if args[i] == "--format" {
            i += 1;
            args.get(i).map(String::as_str)
        } else {
            None
        };
        if let Some(value) = value {
            deb |= value.split(',').any(|fmt| fmt.trim() == "deb");
        }
        i += 1;
    }
    deb
}

/// Cross-compiling a Linux package first runs `cargo zigbuild` to produce an ELF, then has rune
/// package that binary directly.
pub(crate) fn build_linux_cross(
    root: &Path,
    triple: &str,
    profile: &str,
) -> Result<String, String> {
    if !in_path("zig") {
        return Err(
            "cross-compiling a Linux package needs zig: `brew install zig` (or `pip install ziglang` \
             and put zig on PATH)"
                .into(),
        );
    }
    if !in_path("cargo-zigbuild") {
        return Err("missing cargo-zigbuild: `cargo install cargo-zigbuild --locked`".into());
    }
    let cfg = load_config(root)?;
    let mut args = vec!["zigbuild".to_string(), "--bin".into(), cfg.bin.clone()];
    args.extend(["--target".to_string(), triple.to_string()]);
    if profile == "release" {
        args.push("--release".into());
    }
    run_env("cargo", &args, root, &[])?;
    Ok(target_dir(root)
        .join(triple)
        .join(profile)
        .join(cfg.bin)
        .to_string_lossy()
        .into_owned())
}

/// Artifact name for `rune bundle --format deb`: `<package>_<version>_<deb arch>.deb`.
pub(crate) fn deb_artifact_name(root: &Path, arch: &str) -> Result<String, String> {
    let cfg = load_config(root)?;
    deb_file_name(&cfg.package, &cfg.version, arch)
        .ok_or_else(|| format!("Rune deb packages don't support the {arch} architecture"))
}

/// On non-Linux hosts, default to cross-compiling to the Linux target with the host's
/// architecture.
pub(crate) fn linux_triple_for(arch: &str) -> &'static str {
    match arch {
        "aarch64" => "aarch64-unknown-linux-gnu",
        _ => "x86_64-unknown-linux-gnu",
    }
}

/// The CPU part of the target triple (only the two Rune can produce a deb for).
pub(crate) fn target_arch(triple: &str) -> Option<&'static str> {
    match triple.split('-').next()? {
        "x86_64" => Some("x86_64"),
        "aarch64" => Some("aarch64"),
        _ => None,
    }
}

pub(crate) fn deb_file_name(package: &str, version: &str, arch: &str) -> Option<String> {
    let arch = deb_arch(arch)?;
    Some(format!("{}_{version}_{arch}.deb", deb_name(package)))
}

/// Rune produces debs only for x86_64 / aarch64; architecture names follow Debian's convention.
pub(crate) fn deb_arch(arch: &str) -> Option<&'static str> {
    match arch {
        "x86_64" => Some("amd64"),
        "aarch64" => Some("arm64"),
        _ => None,
    }
}

/// Same rule as `rune bundle`'s `debian_package_name`: lowercase, keeping only alphanumerics
/// and `+.-`.
pub(crate) fn deb_name(raw: &str) -> String {
    let mapped: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-') {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = mapped.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    match trimmed.len() {
        0 => "rune-app".to_string(),
        1 => format!("rune-{trimmed}"),
        _ => trimmed.to_string(),
    }
}

pub(crate) fn linux_formats(args: &[String]) -> Vec<String> {
    if args
        .iter()
        .any(|a| a == "--format" || a.starts_with("--format="))
    {
        return Vec::new();
    }
    vec!["--format".into(), "deb".into()]
}
