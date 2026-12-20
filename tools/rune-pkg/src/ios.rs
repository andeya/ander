//! iOS 静态库 + xcframework + zip（Rune 上游没有该命令）。

use std::fs;
use std::path::{Path, PathBuf};

use crate::prelude::*;

/// iOS：上游没有对应命令，直接用 rustup 目标 + `xcodebuild -create-xcframework` 出模板。
pub(crate) fn ios(root: &Path, args: &[String]) -> Result<(), String> {
    let cfg = load_config(root)?;
    let debug = profile_of(args)? == Profile::Debug;
    let (args, out_base) = take_out(args)?;
    let mut dry_run = false;
    for arg in &args {
        match arg.as_str() {
            "--release" | "--debug" => {}
            "--dry-run" => dry_run = true,
            other => {
                return Err(format!(
                    "未知参数 `{other}`（cargo rune-pkg ios --help 看用法）"
                ));
            }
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
    // 两个目标共用 target/ios：host 侧的 build 脚本与 proc-macro 只编一份，device 与
    // sim 切换时复用；分成 ios-device/ios-sim 两个 target 目录会把 host 依赖编两遍。
    let target_dir = "target/ios";
    let targets = [
        ("aarch64-apple-ios", "iphoneos"),
        ("aarch64-apple-ios-sim", "iphonesimulator"),
    ];
    let profile = if debug { "debug" } else { "release" };
    if dry_run {
        println!("版本：{version}（{code}），profile：{profile}");
        for (target, _) in targets {
            let release_flag = if debug { "" } else { " --release" };
            println!(
                "构建：cargo build --target {target} --lib --target-dir {target_dir}{release_flag}"
            );
        }
        println!(
            "产物：{}/{}.xcframework（无 xcodebuild 时为 {}/lib/<sdk>/）",
            out.display(),
            cfg.name,
            out.display()
        );
        return Ok(());
    }

    // 目标、模板与平台都只在真构建前要求：--dry-run 是给人看计划的，
    // 不该先逼着装工具链。
    if !cfg!(target_os = "macos") {
        return Err("iOS 打包需要 macOS：Apple SDK、xcodebuild 与 ditto 都不在其它平台上".into());
    }
    let installed = installed_rustup_targets()?;
    for (target, _) in targets {
        if !installed.iter().any(|t| t == target) {
            return Err(format!(
                "缺少 Rust 目标 {target}：rustup target add {target}"
            ));
        }
    }
    let template = root.join(&cfg.ios.template);
    if !template.is_dir() {
        return Err(format!(
            "缺少 iOS 模板目录 {}（在 rune.toml 的 [rune-pkg.ios] template 指定）",
            template.display()
        ));
    }

    for (target, _) in targets {
        let mut argv = vec![
            "build".to_string(),
            "--target".to_string(),
            target.to_string(),
            "--lib".to_string(),
            "--target-dir".to_string(),
            target_dir.to_string(),
        ];
        if !debug {
            argv.push("--release".to_string());
        }
        run_env(
            "cargo",
            &argv,
            root,
            &[
                ("IPHONEOS_DEPLOYMENT_TARGET", cfg.ios.min.clone()),
                (
                    "CARGO_TARGET_AARCH64_APPLE_IOS_SIM_SDKROOT",
                    "iphonesimulator".to_string(),
                ),
            ],
        )?;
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
            return Err(format!("未生成 {}", lib.display()));
        }
    }

    let stage = out;
    let _ = fs::remove_dir_all(stage);
    copy_tree(&template, &stage.join("Template"))?;
    fs::write(
        stage.join("VERSION.txt"),
        format!("版本：{version}（{code}）\n"),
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

    // 一个目录产物在 Finder 里点不开，也传不到别人的 Xcode 工程里：
    // 顺手压一个 zip（保留符号链接与扩展属性）。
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
