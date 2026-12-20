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
    /// `<out>/mac`
    pub(crate) out: PathBuf,
    /// 用户给的产物根；None 表示用 `[bundle] out_dir`。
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

/// `--dmg` 由本文件组装，所以输出目录统一由 Layout 决定：app 与 dmg 必须同目录。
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

pub(crate) fn run_mac(root: &Path, parsed: &MacArgs) -> Result<(), String> {
    let mut argv = vec!["bundle".to_string()];
    argv.extend(parsed.passthrough.iter().cloned());
    if parsed.debug {
        argv.push("--debug".to_string());
    }
    argv.push("--out-dir".to_string());
    argv.push(parsed.out.to_string_lossy().into_owned());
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
    let cfg = load_config(root)?;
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
