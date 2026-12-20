//! 定位/安装与 Cargo.toml 同 rev 的 `rune` CLI，并转发参数。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::prelude::*;

// ---------------------------------------------------------------- Rune CLI

/// 与 `Cargo.toml` 依赖同一个 rev 的 `rune`；缺失时从 cargo 的 git checkout 现场安装。
/// 装在仓库内 `target/rune-cli`，不依赖 PATH，也不污染用户的 `~/.cargo/bin`。
pub(crate) fn rune_cli(root: &Path) -> Result<PathBuf, String> {
    // 一次运行只解析一次：`all` 会在每个平台重复调用。
    static CACHE: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    CACHE.get_or_init(|| resolve_rune_cli(root)).clone()
}

fn resolve_rune_cli(root: &Path) -> Result<PathBuf, String> {
    let rev = pinned_rev(root)?;
    let dir = root.join("target/rune-cli");
    let bin = dir
        .join("bin")
        .join(if cfg!(windows) { "rune.exe" } else { "rune" });
    // 按 rev 记账：升级 Rune 后旧的 rune 会悄悄沿用旧 CLI，打包行为与依赖不一致。
    let stamp = dir.join("REV");
    let current = fs::read_to_string(&stamp).ok();
    if bin.is_file() && current.as_deref().map(str::trim) == Some(rev.as_str()) {
        return Ok(bin);
    }

    let src = rune_cli_src(root)?;
    println!(
        "+ cargo install --path {} --root {}（rev {}，约 1–2 分钟）",
        src.display(),
        dir.display(),
        &rev[..rev.len().min(12)]
    );
    let src = src.to_string_lossy().into_owned();
    let dest = dir.to_string_lossy().into_owned();
    run(
        "cargo",
        &["install", "--path", &src, "--locked", "--root", &dest],
        root,
    )?;

    if !bin.is_file() {
        return Err(format!("安装后仍找不到 {}", bin.display()));
    }
    fs::write(&stamp, format!("{rev}\n")).map_err(|e| e.to_string())?;
    Ok(bin)
}

/// `Cargo.toml` 里固定的 Rune rev。
pub(crate) fn pinned_rev(root: &Path) -> Result<String, String> {
    let text = fs::read_to_string(root.join("Cargo.toml")).map_err(|e| e.to_string())?;
    let anchor = text
        .find("anomalyco/rune")
        .ok_or_else(|| "Cargo.toml 里没有 anomalyco/rune 依赖".to_string())?;
    let rest = &text[anchor..];
    let key = "rev = \"";
    let start = rest
        .find(key)
        .ok_or_else(|| "Rune 依赖没有 `rev = \"...\"`".to_string())?
        + key.len();
    let len = rest[start..]
        .find('"')
        .ok_or_else(|| "rev 的值没有闭合引号".to_string())?;
    Ok(rest[start..start + len].to_string())
}

/// 该 rev 在 cargo git checkout 里的 `rune-cli` 包目录。
pub(crate) fn rune_cli_src(root: &Path) -> Result<PathBuf, String> {
    let rev = pinned_rev(root)?;
    let cargo_home =
        cargo_home().ok_or("既没有 CARGO_HOME、HOME 也没有 USERPROFILE，无法定位 Rune 源码")?;
    let checkouts = cargo_home.join("git/checkouts");

    let entries = fs::read_dir(&checkouts).map_err(|e| {
        format!(
            "{}（先跑一次 cargo fetch 拉取 Rune 源码）: {e}",
            checkouts.display()
        )
    })?;
    // cargo 把 checkout 目录名截成 7 位短 rev（如 981ce4a），这里按前缀匹配。
    let short = &rev[..rev.len().min(7)];
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with("rune-") {
            continue;
        }
        let Ok(revisions) = fs::read_dir(entry.path()) else {
            continue;
        };
        for revision in revisions.flatten() {
            let name = revision.file_name().to_string_lossy().into_owned();
            if name != rev && !name.starts_with(short) {
                continue;
            }
            let dir = revision.path().join("crates/rune-cli");
            if dir.join("Cargo.toml").is_file() {
                return Ok(dir);
            }
        }
    }
    Err(format!(
        "{} 里没有 rev {rev} 的 Rune 源码：先执行 `cargo fetch`",
        checkouts.display()
    ))
}

pub(crate) fn rune(root: &Path, args: &[String], envs: &[(&str, String)]) -> Result<(), String> {
    let bin = rune_cli(root)?;
    run_env(&bin.to_string_lossy(), args, root, envs)
}
