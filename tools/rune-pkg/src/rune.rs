//! 定位/安装与 Cargo.toml 同 rev 的 `rune` CLI，并转发参数。

use std::env;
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
    let pinned = pinned_rev(root).ok();
    let dir = root.join("target/rune-cli");
    let bin = dir
        .join("bin")
        .join(if cfg!(windows) { "rune.exe" } else { "rune" });
    let cached = cached_install(&bin, &dir, pinned.as_deref());
    let explicit = env::var_os("RUNE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let explicit_given = explicit.is_some();
    let from_path = which("rune").filter(|path| match (&pinned, command_version(path)) {
        (Some(rev), Some(version)) if !version_has_rev(&version, rev) => {
            eprintln!("!! PATH 里的 rune 与项目 rev 不一致（{version}，项目 {rev}），改用匹配版本");
            false
        }
        _ => true,
    });

    match locate_rune(explicit, from_path, &cached) {
        Ok(found) => return Ok(found),
        // RUNE 指错是配置错误，不该悄悄回退到别的版本。
        Err(why) if explicit_given => return Err(why),
        Err(_) => {}
    }
    let Some(rev) = pinned else {
        return Err(
            "找不到 rune：设置 RUNE=<rune 可执行文件>，或把 rune 放进 PATH（cargo install rune-cli）"
                .into(),
        );
    };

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
    let stamp = dir.join("REV");
    fs::write(&stamp, format!("{rev}\n")).map_err(|e| e.to_string())?;
    Ok(bin)
}

fn cached_install(bin: &Path, dir: &Path, pinned: Option<&str>) -> PathBuf {
    let stamp = dir.join("REV");
    let current = fs::read_to_string(stamp).ok();
    let matches = match pinned {
        Some(rev) => current.as_deref().map(str::trim) == Some(rev),
        None => bin.is_file(),
    };
    if bin.is_file() && matches {
        bin.to_path_buf()
    } else {
        PathBuf::new()
    }
}

/// 选择顺序：`RUNE` > PATH（rev 匹配）> 项目内按 rev 安装的缓存 > 安装。
pub(crate) fn locate_rune(
    explicit: Option<PathBuf>,
    from_path: Option<PathBuf>,
    cached: &Path,
) -> Result<PathBuf, String> {
    if let Some(path) = explicit {
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!("RUNE 指向的文件不存在：{}", path.display()));
    }
    if let Some(path) = from_path {
        return Ok(path);
    }
    if cached.is_file() {
        return Ok(cached.to_path_buf());
    }
    Err("找不到 rune".into())
}

pub(crate) fn version_has_rev(output: &str, rev: &str) -> bool {
    let short = &rev[..rev.len().min(12)];
    output.contains(&format!("({short}"))
}

fn command_version(program: &Path) -> Option<String> {
    let out = std::process::Command::new(program)
        .arg("--version")
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// PATH 里的可执行文件；不做版本判断。
pub(crate) fn which(program: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|candidate| candidate.is_file() && executable(candidate))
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
