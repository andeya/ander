//! macOS: app/dmg; builds the hdiutil drag-to-install image and volume name.

use std::env;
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
    let layout = Layout::new(
        root,
        cfg,
        Platform::Mac,
        out_base.as_deref(),
        profile_of(args)?.dir(),
    );
    let mut parsed = MacArgs {
        dmg: false,
        debug: profile_of(args)? == Profile::Debug,
        dry_run: false,
        out: layout.dir().to_path_buf(),
        out_base,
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

/// A flag is present in either `--flag value` or `--flag=value` form.
pub(crate) fn has_flag(argv: &[String], flag: &str) -> bool {
    argv.iter().any(|arg| {
        arg == flag
            || arg
                .strip_prefix(flag)
                .is_some_and(|rest| rest.starts_with('='))
    })
}

pub(crate) fn run_mac(root: &Path, parsed: &MacArgs) -> Result<(), String> {
    let mut argv = vec!["bundle".to_string()];
    argv.extend(parsed.passthrough.iter().cloned());
    if parsed.debug {
        argv.push("--debug".to_string());
    }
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
    rune(root, &argv, &[])?;
    if parsed.dmg && !parsed.dry_run {
        write_dmg(root, &parsed.out)?;
    }
    Ok(())
}

/// Assemble a drag-to-install dmg: `<name>.app` + an `/Applications` symlink.
#[cfg(target_os = "macos")]
pub(crate) fn write_dmg(root: &Path, out: &Path) -> Result<(), String> {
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

    let dmg = out.join(format!("{}-macos-{}.dmg", cfg.bin, env::consts::ARCH));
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
pub(crate) fn write_dmg(_root: &Path, _out: &Path) -> Result<(), String> {
    Err("dmg can only be built on macOS".into())
}
