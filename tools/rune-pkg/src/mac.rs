//! macOS: app/dmg; builds the hdiutil drag-to-install image and volume name.

use std::fs;
use std::path::{Path, PathBuf};

use crate::prelude::*;

// ---------------------------------------------------------------- Platforms

/// macOS: `rune bundle` produces the `.app` (with `Info.plist` and signing); the `--dmg`
/// installer image is assembled here.
///
/// Upstream's dmg is just a single `hdiutil create -srcfolder dist/Ander.app` call: the volume
/// holds only the app, with no `/Applications` shortcut, so Finder has no "Applications" icon
/// to drag into. Here we lay out a staging directory (app + `Applications` symlink) and then
/// compress it to UDZO, so double-clicking gives a drag-to-install image.
pub(crate) struct MacArgs {
    pub(crate) dmg: bool,
    pub(crate) debug: bool,
    pub(crate) dry_run: bool,
    /// `<out>/mac`
    pub(crate) out: PathBuf,
    /// Artifact root supplied by the user; `None` means use `[bundle] out_dir`.
    pub(crate) out_base: Option<String>,
    /// Explicit `--target`; also forwarded to `rune bundle` unchanged.
    pub(crate) target: Option<String>,
    pub(crate) features: Vec<String>,
    pub(crate) passthrough: Vec<String>,
}

pub(crate) fn mac(root: &Path, args: &[String]) -> Result<(), String> {
    let cfg = load_config(root)?;
    let parsed = parse_mac_with(root, &cfg, args)?;
    run_mac(root, &parsed)?;
    if !parsed.dry_run {
        let layout = Layout::new(
            root,
            &cfg,
            Platform::Mac,
            parsed.out_base.as_deref(),
            if parsed.debug { "debug" } else { "release" },
        );
        layout.record(&cfg)?;
    }
    Ok(())
}

/// `--dmg` is assembled in this file, so the output directory is determined by `Layout`: the
/// app and dmg must live in the same directory.
#[cfg(test)]
pub(crate) fn parse_mac(root: &Path, args: &[String]) -> Result<MacArgs, String> {
    let cfg = load_config(root)?;
    parse_mac_with(root, &cfg, args)
}

fn parse_mac_with(root: &Path, cfg: &Config, args: &[String]) -> Result<MacArgs, String> {
    let (passthrough, out_base) = take_out(args)?;
    let (passthrough, features) = split_features(&passthrough)?;
    let layout = Layout::new(
        root,
        cfg,
        Platform::Mac,
        out_base.as_deref(),
        profile_of(args)?.dir(),
    );
    let target = required_value(&passthrough, "--target")?.map(str::to_owned);
    // Validate before any build starts: a typo in the triple must not surface as a
    // wrong dmg filename after a successful bundle.
    mac_arch(target.as_deref())?;
    let mut parsed = MacArgs {
        dmg: false,
        debug: profile_of(args)? == Profile::Debug,
        dry_run: false,
        out: layout.dir().to_path_buf(),
        out_base,
        target,
        features,
        passthrough: Vec::new(),
    };
    for arg in passthrough {
        match arg.as_str() {
            "--release" | "--debug" => {}
            "--dmg" => parsed.dmg = true,
            "--dry-run" => {
                parsed.dry_run = true;
                parsed.passthrough.push(arg);
            }
            other => parsed.passthrough.push(other.to_string()),
        }
    }
    Ok(parsed)
}

/// `[bundle] min_macos` must match the binary's `LC_BUILD_VERSION`, which comes from
/// `MACOSX_DEPLOYMENT_TARGET` at compile time; exported values win.
pub(crate) fn deployment_target_env(cfg: &Config) -> Vec<(&'static str, String)> {
    if cfg.min_macos.is_empty()
        || std::env::var_os("MACOSX_DEPLOYMENT_TARGET").is_some_and(|value| !value.is_empty())
    {
        return Vec::new();
    }
    vec![("MACOSX_DEPLOYMENT_TARGET", cfg.min_macos.clone())]
}

pub(crate) fn run_mac(root: &Path, parsed: &MacArgs) -> Result<(), String> {
    let cfg = load_config(root)?;
    let mut argv = vec!["bundle".to_string()];
    argv.extend(parsed.passthrough.iter().cloned());
    if parsed.debug {
        argv.push("--debug".to_string());
    }
    argv.extend(parsed.features.iter().cloned());
    argv.push("--out-dir".to_string());
    argv.push(parsed.out.to_string_lossy().into_owned());
    if !has_flag(&argv, "--format") {
        // Only the .app: the dmg is assembled by write_dmg, so don't let upstream drop the
        // Applications shortcut.
        argv.push("--format".to_string());
        argv.push("app".to_string());
    }
    if !has_flag(&argv, "--build-version") {
        argv.push("--build-version".to_string());
        argv.push(version_code(&cargo_version(root)?)?.to_string());
    }
    let envs = deployment_target_env(&cfg);
    rune(root, &argv, &envs)?;
    if parsed.dmg {
        let arch = mac_arch(parsed.target.as_deref())?;
        if parsed.dry_run {
            println!(
                "would write: {} (drag-to-install image of {}.app)",
                parsed
                    .out
                    .join(format!("{}-macos-{arch}.dmg", cfg.bin))
                    .display(),
                cfg.name
            );
        } else {
            write_dmg(root, &parsed.out, &arch)?;
        }
    }
    Ok(())
}

/// The dmg file name records the architecture it was built for: naming it after the
/// host while `--target` built for another arch produces a mislabelled installer.
pub(crate) fn mac_arch(target: Option<&str>) -> Result<String, String> {
    match target {
        None => Ok(std::env::consts::ARCH.to_string()),
        Some("aarch64-apple-darwin") => Ok("aarch64".to_string()),
        Some("x86_64-apple-darwin") => Ok("x86_64".to_string()),
        Some(other) => Err(format!(
            "--target {other} is not a macOS target (aarch64-apple-darwin / x86_64-apple-darwin)"
        )),
    }
}

/// Assemble a drag-to-install dmg: `<name>.app` + an `/Applications` symlink.
#[cfg(target_os = "macos")]
pub(crate) fn write_dmg(root: &Path, out: &Path, arch: &str) -> Result<(), String> {
    let cfg = load_config(root)?;
    let app = out.join(format!("{}.app", cfg.name));
    if !app.is_dir() {
        return Err(format!(
            "missing {}: run `rune bundle --format app` first to produce the .app",
            app.display()
        ));
    }
    let stage = out.join("dmg-stage");
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(&stage).map_err(|e| format!("{}: {e}", stage.display()))?;
    // ditto preserves the signature and extended attributes; cp -R drops xattrs, which
    // invalidates the ad-hoc signature.
    let (from, to) = (
        app.to_string_lossy().into_owned(),
        stage
            .join(format!("{}.app", cfg.name))
            .to_string_lossy()
            .into_owned(),
    );
    run("ditto", &[&from, &to], root)?;
    std::os::unix::fs::symlink("/Applications", stage.join("Applications"))
        .map_err(|e| format!("Applications symlink: {e}"))?;

    let dmg = out.join(format!("{}-macos-{arch}.dmg", cfg.bin));
    let (src, out) = (
        stage.to_string_lossy().into_owned(),
        dmg.to_string_lossy().into_owned(),
    );
    run(
        "hdiutil",
        &[
            "create",
            "-volname",
            &cfg.name,
            "-srcfolder",
            &src,
            "-ov",
            "-fs",
            "HFS+",
            "-format",
            "UDZO",
            &out,
        ],
        root,
    )?;
    let _ = fs::remove_dir_all(&stage);
    println!(
        "==> {} (volume contains an /Applications shortcut; drag to install)",
        dmg.display()
    );
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn write_dmg(_root: &Path, _out: &Path, _arch: &str) -> Result<(), String> {
    Err("dmg can only be built on macOS".into())
}
