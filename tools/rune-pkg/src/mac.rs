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

/// Assemble a drag-to-install dmg: `<name>.app` on the left, an `/Applications` symlink on
/// the right, and a Finder background picture with an arrow between them.
///
/// Finder only trusts a window layout it wrote itself once a background picture is involved
/// (the picture is referenced by a modern bookmark record), so the layout is authored by
/// Finder on a temporary read-write image, the way `create-dmg` does. Without a GUI session or
/// Finder scripting permission this falls back to a synthesised layout with no picture.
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
    // The picture must live in a hidden *folder* but keep a visible file name: Finder refuses
    // to set a dot-prefixed file as a background.
    let background_dir = stage.join(".background");
    fs::create_dir_all(&background_dir)
        .map_err(|e| format!("{}: {e}", background_dir.display()))?;
    write_background(&background_dir)?;

    let dmg = out.join(format!("{}-macos-{arch}.dmg", cfg.bin));
    let out_path = dmg.to_string_lossy().into_owned();
    let src = stage.to_string_lossy().into_owned();
    match arrange_with_finder(out, &stage, &cfg.name) {
        Ok(rw) => {
            let rw = rw.to_string_lossy().into_owned();
            run(
                "hdiutil",
                &["convert", &rw, "-format", "UDZO", "-ov", "-o", &out_path],
                root,
            )?;
            println!(
                "==> {} (app on the left, /Applications shortcut on the right, with a drag arrow; drag to install)",
                dmg.display()
            );
        }
        Err(reason) => {
            // No Finder (CI, SSH) or no scripting permission: synthesise the layout without the
            // picture and drop the hidden folder so nothing unused ships.
            let _ = fs::remove_dir_all(&background_dir);
            fs::write(
                stage.join(".DS_Store"),
                crate::dmg_layout::ds_store(&cfg.name),
            )
            .map_err(|e| format!(".DS_Store: {e}"))?;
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
                    &out_path,
                ],
                root,
            )?;
            println!(
                "==> {} (app on the left, /Applications shortcut on the right; drag to install). No drag arrow: {reason}",
                dmg.display()
            );
        }
    }
    let _ = fs::remove_dir_all(&stage);
    Ok(())
}

/// Lay the staging folder out through Finder on a temporary read-write image and return that
/// image (the caller converts it to the final compressed dmg).
///
/// Finder flushes `.DS_Store` when the window closes; the drive's `.fseventsd` is removed so
/// the final image only carries what users should see. Any failure (no GUI session, the
/// Automation permission prompt declined) is reported and the caller falls back.
#[cfg(target_os = "macos")]
fn arrange_with_finder(out: &Path, stage: &Path, volume: &str) -> Result<PathBuf, String> {
    let rw = out.join("dmg-stage-layout.dmg");
    let mount = out.join("dmg-stage-mnt");
    let _ = fs::remove_file(&rw);
    let _ = fs::remove_dir_all(&mount);
    fs::create_dir_all(&mount).map_err(|e| format!("{}: {e}", mount.display()))?;
    let (rw_s, mount_s) = (
        rw.to_string_lossy().into_owned(),
        mount.to_string_lossy().into_owned(),
    );
    let src = stage.to_string_lossy().into_owned();
    // The read-write image needs headroom for Finder's `.DS_Store`; size it from the content.
    let megabytes = dir_bytes(stage)? / (1024 * 1024) + 32;
    let size = format!("{megabytes}m");
    run(
        "hdiutil",
        &[
            "create",
            "-volname",
            volume,
            "-srcfolder",
            &src,
            "-ov",
            "-fs",
            "HFS+",
            "-format",
            "UDRW",
            "-size",
            &size,
            &rw_s,
        ],
        Path::new("/"),
    )?;
    let attached = run_capture(
        "hdiutil",
        &[
            "attach",
            "-readwrite",
            "-noverify",
            "-mountpoint",
            &mount_s,
            &rw_s,
        ],
        Path::new("/"),
    );
    let mounted = attached.is_ok();
    if mounted {
        // `hdiutil create -srcfolder` does not copy directory flags, so the hidden bit is set
        // on the mounted volume, where Finder will see it: a dot prefix alone still shows
        // `.background` as a plain folder in the top-left of the install window.
        let bg = mount.join(".background");
        let _ = run(
            "chflags",
            &["hidden", &bg.to_string_lossy()],
            Path::new("/"),
        );
    }
    let arranged = if mounted {
        // The background picture is referenced by POSIX path, not by volume name: Finder
        // resolves it against the window we just opened, with no `tell disk "<name>"`
        // lookup to race (the -1728 upstream hits) and no HFS-path coercion to fail
        // (`file "<vol>:…" -> -10006`).
        let script = format!(
            "tell application \"Finder\"\n\
                 set w to make new Finder window to (POSIX file \"{mount_s}\")\n\
                 delay 1.5\n\
                 set bounds of w to {{100, 100, 860, 500}}\n\
                 set toolbar visible of w to false\n\
                 set statusbar visible of w to false\n\
                 set sidebar width of w to 0\n\
                 set current view of w to icon view\n\
                 delay 0.5\n\
                 set opts to icon view options of w\n\
                 set arrangement of opts to not arranged\n\
                 set icon size of opts to 128\n\
                 set label position of opts to bottom\n\
                 set background picture of opts to (POSIX file \"{mount_s}/.background/background.tiff\" as alias)\n\
                 delay 0.5\n\
                 set position of item \"{volume}.app\" of w to {{170, 200}}\n\
                 set position of item \"Applications\" of w to {{500, 200}}\n\
                 delay 2\n\
                 close w\n\
                 end tell"
        );
        let result = run("osascript", &["-e", &script], Path::new("/"));
        // Finder writes the store shortly after the window closes; give it a moment.
        let store = mount.join(".DS_Store");
        for _ in 0..20 {
            if fs::metadata(&store).is_ok_and(|m| m.len() > 6148) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        result
    } else {
        Err(attached.err().unwrap_or_default())
    };
    let _ = fs::remove_dir_all(mount.join(".fseventsd"));
    if mounted {
        let _ = run("hdiutil", &["detach", &mount_s, "-quiet"], Path::new("/"));
    }
    let _ = fs::remove_dir_all(&mount);
    arranged?;
    Ok(rw)
}

/// Write the drag-arrow background as a multi-representation TIFF (1x + 2x), the way
/// mainstream dmgs ship it: Finder then picks the native representation on Retina instead of
/// resampling one image. If the system tools are missing, a 2x PNG is written instead.
#[cfg(target_os = "macos")]
fn write_background(dir: &Path) -> Result<(), String> {
    let (one, two) = (dir.join("background@1x.png"), dir.join("background@2x.png"));
    fs::write(&one, crate::dmg_layout::background_png(1.0))
        .map_err(|e| format!("{}: {e}", one.display()))?;
    let tiff = dir.join("background.tiff");
    let (one, two, tiff) = (
        one.to_string_lossy().into_owned(),
        two.to_string_lossy().into_owned(),
        tiff.to_string_lossy().into_owned(),
    );
    fs::write(&two, crate::dmg_layout::background_png(2.0)).map_err(|e| format!("{two}: {e}"))?;
    for png in [&one, &two] {
        run(
            "sips",
            &["-s", "format", "tiff", png, "--out", &format!("{png}.tiff")],
            Path::new("/"),
        )?;
    }
    if run(
        "tiffutil",
        &[
            "-cathidpicheck",
            &format!("{one}.tiff"),
            &format!("{two}.tiff"),
            "-out",
            &tiff,
        ],
        Path::new("/"),
    )
    .is_ok()
    {
        for leftover in [&one, &two, &format!("{one}.tiff"), &format!("{two}.tiff")] {
            let _ = fs::remove_file(leftover);
        }
        return Ok(());
    }
    // No tiffutil: fall back to a plain 2x PNG (Finder scales it on 1x displays).
    let _ = fs::remove_file(&tiff);
    for leftover in [&format!("{one}.tiff"), &format!("{two}.tiff"), &one] {
        let _ = fs::remove_file(leftover);
    }
    fs::rename(&two, dir.join("background.png")).map_err(|e| format!("{two}: {e}"))?;
    Ok(())
}

/// Total size in bytes of everything under `dir`.
#[cfg(target_os = "macos")]
fn dir_bytes(dir: &Path) -> Result<u64, String> {
    fn walk(path: &Path, total: &mut u64) -> Result<(), String> {
        for entry in fs::read_dir(path).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let meta = entry.metadata().map_err(|e| e.to_string())?;
            if meta.is_dir() {
                walk(&entry.path(), total)?;
            } else {
                *total += meta.len();
            }
        }
        Ok(())
    }
    let mut total = 0;
    walk(dir, &mut total)?;
    Ok(total)
}

#[cfg(target_os = "macos")]
fn run_capture(program: &str, args: &[&str], cwd: &Path) -> Result<String, String> {
    let out = std::process::Command::new(program)
        .args(args)
        .current_dir(cwd)
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!(
            "{program}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn write_dmg(_root: &Path, _out: &Path, _arch: &str) -> Result<(), String> {
    Err("dmg can only be built on macOS".into())
}
