//! iOS static library + xcframework + zip (Rune upstream has no such command).

use std::fs;
use std::path::{Path, PathBuf};

use crate::prelude::*;

/// iOS: upstream has no matching command, so build the template directly from a rustup target plus `xcodebuild -create-xcframework`.
pub(crate) fn ios(root: &Path, args: &[String]) -> Result<(), String> {
    if args.first().map(String::as_str) == Some("run") {
        return ios_run(root, &args[1..]);
    }
    let cfg = load_config(root)?;
    let debug = profile_of(args)? == Profile::Debug;
    let (args, out_base) = take_out(args)?;
    let (args, features) = split_features(&args)?;
    let mut dry_run = false;
    for arg in &args {
        match arg.as_str() {
            "--release" | "--debug" => {}
            "--dry-run" => dry_run = true,
            other => return Err(unknown_arg("ios", other)),
        }
    }
    let layout = Layout::new(
        root,
        &cfg,
        Platform::Ios,
        out_base.as_deref(),
        if debug { "debug" } else { "release" },
    );
    let out = layout.dir();

    let version = cargo_version(root)?;
    let code = version_code(&version)?;
    // Both targets share target/ios: host-side build scripts and proc-macros are built once
    // and reused when switching between device and simulator. Separate ios-device/ios-sim
    // target directories would build host dependencies twice.
    let target_dir = "target/ios";
    let targets = [
        ("aarch64-apple-ios", "iphoneos"),
        ("aarch64-apple-ios-sim", "iphonesimulator"),
    ];
    let profile = if debug { "debug" } else { "release" };
    if dry_run {
        println!("version: {version} ({code}), profile: {profile}");
        for (target, _) in targets {
            let mut build = vec![
                "build".to_string(),
                "--target".to_string(),
                target.to_string(),
                "--lib".to_string(),
                "--target-dir".to_string(),
                target_dir.to_string(),
            ];
            if !debug {
                build.push("--release".to_string());
            }
            build.extend(features.iter().cloned());
            println!("+ {}", shown("cargo", &build));
        }
        println!(
            "would write: {}/{}.xcframework (or {}/lib/<sdk>/ without xcodebuild)",
            out.display(),
            cfg.name,
            out.display()
        );
        return Ok(());
    }

    // Targets, template, and platform are only required before an actual build:
    // --dry-run is for previewing the plan and should not force a toolchain install.
    if !cfg!(target_os = "macos") {
        return Err("iOS packaging requires macOS: the Apple SDK, xcodebuild, and ditto are not available on other platforms".into());
    }
    let installed = installed_rustup_targets()?;
    for (target, _) in targets {
        if !installed.iter().any(|t| t == target) {
            return Err(format!(
                "Missing Rust target {target}: run `rustup target add {target}`"
            ));
        }
    }
    let template = root.join(&cfg.ios.template);
    if !template.is_dir() {
        return Err(format!(
            "Missing iOS template directory {} (set via `template` in the [rune-pkg.ios] section of rune.toml)",
            template.display()
        ));
    }

    for (target, sdk) in targets {
        let mut cmd = vec![
            "build".to_string(),
            "--target".to_string(),
            target.to_string(),
            "--lib".to_string(),
            "--target-dir".to_string(),
            target_dir.to_string(),
        ];
        if !debug {
            cmd.push("--release".to_string());
        }
        cmd.extend(features.iter().cloned());
        let mut envs = vec![
            ("IPHONEOS_DEPLOYMENT_TARGET", cfg.ios.min.clone()),
            (
                "CARGO_TARGET_AARCH64_APPLE_IOS_SIM_SDKROOT",
                "iphonesimulator".to_string(),
            ),
        ];
        envs.extend(ios_env(root, target, sdk));
        run_env("cargo", &cmd, root, &envs)?;
    }

    let libs: Vec<PathBuf> = targets
        .iter()
        .map(|(target, _)| {
            root.join(target_dir)
                .join(target)
                .join(profile)
                .join(format!("lib{}.a", cfg.lib))
        })
        .collect();
    for lib in &libs {
        if !lib.is_file() {
            return Err(format!("{} was not generated", lib.display()));
        }
    }

    // App Store bitcode is deprecated and unused by current Xcode, but rustc embeds LLVM
    // bitcode in every LTO staticlib: it is ~76% of each archive. Strip it before both the
    // xcframework and the fallback lib layout are assembled. Cargo's `strip = "symbols"`
    // does not reach staticlibs, so they still carry every local symbol: `strip -x` drops
    // the non-global ones (about a tenth of the archive) while keeping the exported API.
    for lib in &libs {
        let tmp = lib.with_extension("a.stripped");
        let input = lib.to_string_lossy().into_owned();
        let output = tmp.to_string_lossy().into_owned();
        run(
            "xcrun",
            &["bitcode_strip", "-r", &input, "-o", &output],
            root,
        )?;
        fs::rename(&tmp, lib).map_err(|e| format!("{}: {e}", lib.display()))?;
        run("xcrun", &["strip", "-x", &input], root)?;
    }

    let stage = out;
    layout.prepare()?;
    copy_tree(&template, &stage.join("Template"))?;
    fs::write(
        stage.join("VERSION.txt"),
        format!("Version: {version} ({code})\n"),
    )
    .map_err(|e| e.to_string())?;

    let xcframework = stage.join(format!("{}.xcframework", cfg.name));
    if in_path("xcodebuild") {
        run(
            "xcodebuild",
            &[
                "-create-xcframework",
                "-library",
                &libs[0].to_string_lossy(),
                "-library",
                &libs[1].to_string_lossy(),
                "-output",
                &xcframework.to_string_lossy(),
            ],
            root,
        )?;
    } else {
        for (lib, (_, sdk)) in libs.iter().zip(targets) {
            let dir = stage.join("lib").join(sdk);
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            fs::copy(lib, dir.join(format!("lib{}.a", cfg.lib))).map_err(|e| e.to_string())?;
        }
    }

    // A directory artifact cannot be opened in Finder or dropped into someone
    // else's Xcode project, so zip it up too (preserving symlinks and extended attributes).
    let zip = stage.join(format!("{}-ios.zip", cfg.name));
    let packed = if xcframework.is_dir() {
        xcframework.clone()
    } else {
        stage.join("lib")
    };
    let (from, to) = (
        packed.to_string_lossy().into_owned(),
        zip.to_string_lossy().into_owned(),
    );
    run(
        "ditto",
        &["-c", "-k", "--sequesterRsrc", "--keepParent", &from, &to],
        root,
    )?;
    println!("==> {}", stage.display());
    println!("==> {}", zip.display());
    layout.record(&cfg)?;
    Ok(())
}
