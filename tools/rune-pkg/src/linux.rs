//! Linux: zigbuild cross-compilation, deb naming, and artifact paths.

use std::path::Path;

use crate::prelude::*;

/// Linux: run directly on a Linux host; elsewhere, zigbuild the ELF first and then let rune
/// package it.
pub(crate) fn linux(root: &Path, args: &[String]) -> Result<(), String> {
    let cfg = load_config(root)?;
    let profile = profile_of(args)?;
    let (args, out) = take_out(args)?;
    let (args, features) = split_features(&args)?;
    let args = &args;
    let layout = Layout::new(root, &cfg, Platform::Linux, out.as_deref(), profile.dir());
    let target_given = args
        .iter()
        .any(|a| a == "--target" || a.starts_with("--target="));
    let mut target = required_value(args, "--target")?.map(str::to_owned);
    // On a non-Linux host, default to the host architecture. On Linux, an omitted
    // target means a native build; an explicit different target still needs zig.
    if !cfg!(target_os = "linux") && target.is_none() {
        target = Some(linux_triple_for(std::env::consts::ARCH).to_string());
    }
    if let Some(triple) = target.as_deref()
        && !triple.contains("-linux-")
    {
        return Err(format!("--target {triple} is not a Linux target"));
    }
    let cross = needs_zig(
        std::env::consts::OS,
        std::env::consts::ARCH,
        target.as_deref(),
    );
    let mut cmd = vec!["bundle".to_string()];
    cmd.extend(linux_formats(args));
    cmd.extend(args.iter().filter(|a| *a != "--release").cloned());
    cmd.extend(features.iter().cloned());
    cmd.push("--out-dir".into());
    cmd.push(layout.dir().to_string_lossy().into_owned());
    if cross && !target_given {
        cmd.push("--target".into());
        cmd.push(target.clone().unwrap_or_default());
    }
    // Icons are upstream's job: `[bundle.linux].icons` in rune.toml stages multi-size hicolor
    // PNG/SVG (falling back to the single `[bundle].icon`); `--icon` still overrides when given.
    // The Linux desktop needs a FreeDesktop category, which rune.toml's `[bundle].category`
    // (a macOS UTI) does not provide.
    if !args
        .iter()
        .any(|a| a == "--category" || a.starts_with("--category="))
    {
        cmd.push("--category".into());
        cmd.push(cfg.linux.category.clone());
    }
    if let Some(id) = linux_id_arg(args, &cfg.linux.id) {
        cmd.push("--id".into());
        cmd.push(id.to_owned());
    }
    let arch = target
        .as_deref()
        .and_then(target_arch)
        .or_else(|| Some(std::env::consts::ARCH).filter(|a| deb_arch(a).is_some()))
        .ok_or_else(|| "Rune deb packages only support x86_64 / aarch64".to_string())?;
    if has_exact_flag(args, "--dry-run") {
        if cross {
            let zig = linux_cross_args(
                &cfg,
                target.as_deref().unwrap_or_default(),
                profile.dir(),
                &features,
            );
            println!("+ {}", shown("cargo", &zig));
        }
        // Upstream's own dry run validates the flags and prints its plan; ours adds the
        // zigbuild pre-build and the expected artifact path.
        rune(root, &cmd, &[])?;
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
        let bin = build_linux_cross(root, triple, profile.dir(), &features)?;
        cmd.push("--bin-path".into());
        cmd.push(bin);
    }
    rune(root, &cmd, &[])?;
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

/// Linux-only app id override: an explicit `--id` wins, and an empty config keeps `[bundle].id`.
///
/// `[bundle] id` is the macOS/Windows reverse-DNS identity; Linux needs a two-segment ID
/// because `WSLg` truncates dotted `.desktop` names to the last segment.
pub(crate) fn linux_id_arg<'a>(args: &[String], id: &'a str) -> Option<&'a str> {
    if id.is_empty() || args.iter().any(|a| a == "--id" || a.starts_with("--id=")) {
        None
    } else {
        Some(id)
    }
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

/// `cargo zigbuild` arguments for the prebuilt ELF. `--bin-path` later hands this binary to
/// `rune bundle`, which then skips the build entirely, so the features must be baked in here.
pub(crate) fn linux_cross_args(
    cfg: &Config,
    triple: &str,
    profile: &str,
    features: &[String],
) -> Vec<String> {
    let mut args = vec![
        "zigbuild".to_string(),
        "--bin".into(),
        cfg.bin.clone(),
        "--target".into(),
        triple.to_string(),
    ];
    if profile == "release" {
        args.push("--release".into());
    }
    args.extend(features.iter().cloned());
    args
}

/// Cross-compiling a Linux package first runs `cargo zigbuild` to produce an ELF, then has rune
/// package that binary directly.
pub(crate) fn build_linux_cross(
    root: &Path,
    triple: &str,
    profile: &str,
    features: &[String],
) -> Result<String, String> {
    let zig = zig_path().ok_or_else(|| {
        "cross-compiling a Linux package needs zig: install `zig`, set ZIG, or \
         `pip install ziglang` (rune-pkg discovers the compiler bundled by that package)"
            .to_string()
    })?;
    if !in_path("cargo-zigbuild") {
        return Err("missing cargo-zigbuild: `cargo install cargo-zigbuild --locked`".into());
    }
    let cfg = load_config(root)?;
    let args = linux_cross_args(&cfg, triple, profile, features);
    let zig = zig.to_string_lossy().into_owned();
    run_env("cargo", &args, root, &[("CARGO_ZIGBUILD_ZIG_PATH", zig)])?;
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

/// A Linux host can build for its own architecture natively; every non-Linux host and
/// every different target architecture goes through `cargo zigbuild`.
pub(crate) fn needs_zig(host_os: &str, host_arch: &str, target: Option<&str>) -> bool {
    if host_os != "linux" {
        return true;
    }
    match target {
        None => false,
        // Compare the whole triple, not only the CPU: an explicit musl target on a
        // glibc host is still a cross build and needs zig.
        Some(triple) => triple != format!("{host_arch}-unknown-linux-gnu"),
    }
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

/// Rune produces debs only for `x86_64` / `aarch64`; architecture names follow Debian's convention.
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
