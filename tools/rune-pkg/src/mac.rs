//! macOS: app/dmg; builds the hdiutil drag-to-install image and volume name.

use std::fs;
#[cfg(target_os = "macos")]
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use crate::prelude::*;

// ---------------------------------------------------------------- Platforms

/// macOS: `rune bundle` produces both the `.app` and the `--dmg` drag-to-install image.
///
/// Layout (icon positions, `/Applications` link, background picture, window size) is declared
/// in the project's `rune.toml` under `[bundle.dmg]` and assembled by upstream, so this file
/// only forwards `--format dmg`; upstream already names the image `<bin>-macos-<arch>.dmg`.
pub(crate) struct MacArgs {
    pub(crate) dmg: bool,
    pub(crate) debug: bool,
    pub(crate) dry_run: bool,
    /// `<out>/mac`
    pub(crate) out: PathBuf,
    /// Artifact root supplied by the user; `None` means use `[bundle] out_dir`.
    pub(crate) out_base: Option<String>,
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
        argv.push("--format".to_string());
        argv.push(if parsed.dmg { "dmg" } else { "app" }.to_string());
    }
    if !has_flag(&argv, "--build-version") {
        argv.push("--build-version".to_string());
        argv.push(version_code(&cargo_version(root)?)?.to_string());
    }
    let envs = deployment_target_env(&cfg);
    let dmg = if parsed.dmg {
        let arch = mac_arch(required_value(&argv, "--target")?)?;
        Some((
            parsed.out.join(format!("{}-macos-{arch}.dmg", cfg.bin)),
            parsed.out.join(format!("{}.app", cfg.name)),
        ))
    } else {
        None
    };
    if let Err(reason) = rune(root, &argv, &envs) {
        let Some((dmg, app)) = dmg.filter(|(_, app)| app.is_dir()) else {
            return Err(reason);
        };
        // Upstream assembles the drag-to-install layout through Finder (`osascript`), which
        // needs a GUI session and scripting permission, and races Finder's asynchronous
        // volume registration. Without it the `.app` is still built, so fall back to a plain
        // image of app + /Applications link: same install gesture, no custom layout/picture.
        eprintln!(
            "rune-pkg: dmg layout via Finder failed ({reason}); falling back to a plain drag-to-install image"
        );
        return write_plain_dmg(&dmg, &app, &cfg.name);
    }
    Ok(())
}

/// Fallback dmg: a staging folder holding `<name>.app`, an `Applications -> /Applications`
/// symlink, and a synthesised `.DS_Store` that puts the app on the left and the link on the
/// right ([`crate::dmg_layout`]); compressed to UDZO with `hdiutil create`. No Finder, no
/// `osascript`.
#[cfg(target_os = "macos")]
fn write_plain_dmg(dmg: &Path, app: &Path, name: &str) -> Result<(), String> {
    let stage = dmg.with_extension("stage");
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(stage.join("Applications"))
        .map_err(|e| format!("{}: {e}", stage.join("Applications").display()))?;
    // Replace the placeholder dir with a symlink via `ln -s`; `std::fs::symlink` needs the
    // target not to exist, so remove it first.
    fs::remove_dir(stage.join("Applications")).map_err(|e| e.to_string())?;
    symlink("/Applications", stage.join("Applications"))
        .map_err(|e| format!("Applications link: {e}"))?;
    fs::rename(app, stage.join(app.file_name().unwrap_or_default()))
        .map_err(|e| format!("{} -> {}: {e}", app.display(), stage.display()))?;
    fs::write(stage.join(".DS_Store"), crate::dmg_layout::ds_store(name))
        .map_err(|e| format!(".DS_Store: {e}"))?;
    let out = dmg.to_string_lossy().into_owned();
    let src = stage.to_string_lossy().into_owned();
    let r = run(
        "hdiutil",
        &[
            "create",
            "-volname",
            name,
            "-srcfolder",
            &src,
            "-ov",
            "-fs",
            "HFS+",
            "-format",
            "UDZO",
            &out,
        ],
        dmg.parent().unwrap_or(Path::new(".")),
    );
    // Put the `.app` back where upstream left it either way: the zip/receipt steps read it.
    let _ = fs::rename(stage.join(app.file_name().unwrap_or_default()), app);
    let _ = fs::remove_dir_all(&stage);
    r.map(|()| {
        println!(
            "==> {} (app + /Applications link; Finder layout unavailable)",
            dmg.display()
        );
    })
}

#[cfg(not(target_os = "macos"))]
fn write_plain_dmg(_dmg: &Path, _app: &Path, _name: &str) -> Result<(), String> {
    Err("dmg can only be built on macOS".into())
}

/// Rejects a non-macOS `--target` before any build starts; upstream only surfaces it after
/// compiling.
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
