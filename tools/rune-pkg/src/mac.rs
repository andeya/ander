//! macOS：app/dmg，补 hdiutil 拖拽盘与卷名。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::prelude::*;

// ---------------------------------------------------------------- 各平台

/// macOS：`rune bundle` 生成 .app（含 Info.plist、签名），`--dmg` 的安装盘自己组装。
///
/// 上游的 dmg 只是一句 `hdiutil create -srcfolder dist/Ander.app`：卷里只有 app，
/// 没有 `/Applications` 快捷方式，Finder 里自然没有可以拖进去的「应用程序」图标。
/// 这里先铺 staging 目录（app + Applications 符号链接）再压成 UDZO，双击就能拖拽安装。
pub(crate) struct MacArgs {
    pub(crate) dmg: bool,
    pub(crate) debug: bool,
    pub(crate) dry_run: bool,
    pub(crate) out: PathBuf,
    pub(crate) passthrough: Vec<String>,
}

pub(crate) fn mac(root: &Path, args: &[String]) -> Result<(), String> {
    run_mac(root, parse_mac(root, args)?)
}

/// `--dmg` 由本文件组装，所以 `--out-dir` 也得自己认：否则 app 落在别处，
/// dmg 组装还在 `dist` 里找工作副本。
pub(crate) fn parse_mac(root: &Path, args: &[String]) -> Result<MacArgs, String> {
    let out_dir = bundle_config(root)
        .map(|cfg| cfg.out_dir)
        .unwrap_or_else(|_| "dist".to_string());
    let mut parsed = MacArgs {
        dmg: false,
        debug: profile_of(args)? == Profile::Debug,
        dry_run: false,
        out: root.join(out_dir),
        passthrough: Vec::new(),
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--release" | "--debug" => {}
            "--dmg" => parsed.dmg = true,
            "--dry-run" => {
                parsed.dry_run = true;
                parsed.passthrough.push(args[i].clone());
            }
            "--out-dir" | "--out" | "-o" => {
                let dir = args.get(i + 1).ok_or("--out-dir 需要一个目录")?;
                parsed.out = root.join(dir);
                parsed.passthrough.push(args[i].clone());
                parsed.passthrough.push(dir.clone());
                i += 1;
            }
            other => parsed.passthrough.push(other.to_string()),
        }
        i += 1;
    }
    Ok(parsed)
}

pub(crate) fn run_mac(root: &Path, parsed: MacArgs) -> Result<(), String> {
    let mut argv = vec!["bundle".to_string()];
    argv.extend(parsed.passthrough);
    if parsed.debug {
        argv.push("--debug".to_string());
    }
    if !argv.iter().any(|a| a == "--format") {
        // 只要 .app：dmg 由 write_dmg 组装，别让上游漏掉 Applications 快捷方式。
        argv.push("--format".to_string());
        argv.push("app".to_string());
    }
    if !argv.iter().any(|a| a == "--build-version") {
        argv.push("--build-version".to_string());
        argv.push(version_code(&cargo_version(root)?)?.to_string());
    }
    rune(root, &argv, &[])?;
    if parsed.dmg && !parsed.dry_run {
        write_dmg(root, &parsed.out)?;
    }
    Ok(())
}

/// 组装可直接拖拽安装的 dmg：`<name>.app` + `/Applications` 符号链接。
#[cfg(target_os = "macos")]
pub(crate) fn write_dmg(root: &Path, out: &Path) -> Result<(), String> {
    let cfg = bundle_config(root)?;
    let app = out.join(format!("{}.app", cfg.name));
    if !app.is_dir() {
        return Err(format!(
            "缺少 {}：先让 `rune bundle --format app` 产出 .app",
            app.display()
        ));
    }
    let stage = out.join("dmg-stage");
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(&stage).map_err(|e| format!("{}: {e}", stage.display()))?;
    // ditto 保留签名与扩展属性；cp -R 会丢 xattr，ad-hoc 签名随之失效。
    let (from, to) = (
        app.to_string_lossy().into_owned(),
        stage
            .join(format!("{}.app", cfg.name))
            .to_string_lossy()
            .into_owned(),
    );
    run("ditto", &[&from, &to], root)?;
    std::os::unix::fs::symlink("/Applications", stage.join("Applications"))
        .map_err(|e| format!("Applications 符号链接: {e}"))?;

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
        "==> {}（卷内含 /Applications 快捷方式，可拖拽安装）",
        dmg.display()
    );
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn write_dmg(_root: &Path, _out: &Path) -> Result<(), String> {
    Err("dmg 只能在 macOS 上打".into())
}
