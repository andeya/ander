//! 子进程与环境：执行、PATH 探测、rustup 目标、Kotlin 影子目录。

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use crate::prelude::*;

/// cargo 的 home：环境变量优先，Windows 上通常没有 HOME，用 USERPROFILE 兜底。
pub(crate) fn cargo_home() -> Option<PathBuf> {
    cargo_home_from(env::var_os("CARGO_HOME"), home_dir())
}

pub(crate) fn cargo_home_from(cargo: Option<OsString>, home: Option<PathBuf>) -> Option<PathBuf> {
    cargo
        .map(PathBuf::from)
        .or_else(|| home.map(|dir| dir.join(".cargo")))
}

pub(crate) fn home_dir() -> Option<PathBuf> {
    home_dir_from(env::var_os("HOME"), env::var_os("USERPROFILE"))
}

pub(crate) fn home_dir_from(
    home: Option<OsString>,
    userprofile: Option<OsString>,
) -> Option<PathBuf> {
    home.or(userprofile).map(PathBuf::from)
}

pub(crate) fn installed_rustup_targets() -> Result<Vec<String>, String> {
    // 目标列表在一次运行内不变；`all` 里 iOS/Windows 会各问一次。
    static CACHE: OnceLock<Result<Vec<String>, String>> = OnceLock::new();
    CACHE.get_or_init(read_installed_rustup_targets).clone()
}

fn read_installed_rustup_targets() -> Result<Vec<String>, String> {
    let out = Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()
        .map_err(|e| format!("无法执行 rustup: {e}"))?;
    if !out.status.success() {
        return Err("rustup target list --installed 失败".into());
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

/// 只在 PATH 里找可执行文件，不执行它：sips/iconutil 都不认 `-version`（退出码 1），
/// 用「试着跑一下」判断会误报缺失。
pub(crate) fn in_path(program: &str) -> bool {
    env::var_os("PATH").is_some_and(|paths| in_path_at(&paths, program))
}

pub(crate) fn in_path_at(paths: &std::ffi::OsStr, program: &str) -> bool {
    env::split_paths(paths).any(|dir| {
        let candidate = dir.join(program);
        candidate.is_file() && executable(&candidate)
    })
}

pub(crate) fn run(program: &str, args: &[&str], cwd: &Path) -> Result<(), String> {
    run_env(
        program,
        &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        cwd,
        &[],
    )
}

pub(crate) fn run_env(
    program: &str,
    args: &[String],
    cwd: &Path,
    envs: &[(&str, String)],
) -> Result<(), String> {
    let shown: Vec<String> = args.iter().map(|arg| quote(arg)).collect();
    println!("+ {} {}", quote(program), shown.join(" "));
    let mut cmd = Command::new(program);
    cmd.args(args).current_dir(cwd).stdin(Stdio::null());
    for (key, value) in envs {
        cmd.env(key, value);
    }
    let status = cmd
        .status()
        .map_err(|e| format!("无法执行 {program}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} 退出码 {status}"))
    }
}

// ---------------------------------------------------------------- Kotlin 工具链

/// Android Studio 自带的 kotlinc 没有可执行位，而 `rune android build` 直接 exec 它。
/// 这里把 `KOTLIN_HOME` 指向一个影子目录：`bin/kotlinc` 是 `sh` 包装，`lib` 软链到真身。
pub(crate) fn kotlin_env(root: &Path) -> Result<Vec<(&'static str, String)>, String> {
    if env::var_os("KOTLIN_HOME").is_some() {
        return Ok(Vec::new());
    }
    let Some(home) = home_dir() else {
        return Ok(Vec::new());
    };
    let candidates = [
        home.join("Applications/Android Studio.app/Contents/plugins/Kotlin/kotlinc"),
        PathBuf::from("/Applications/Android Studio.app/Contents/plugins/Kotlin/kotlinc"),
    ];

    for dir in candidates {
        let kotlinc = dir.join("bin/kotlinc");
        if !kotlinc.is_file() {
            continue;
        }
        if executable(&kotlinc) {
            return Ok(vec![("KOTLIN_HOME", dir.to_string_lossy().into_owned())]);
        }
        let shim = root.join("target/kotlin-home");
        let bin = shim.join("bin/kotlinc");
        fs::create_dir_all(shim.join("bin")).map_err(|e| e.to_string())?;
        let script = format!("#!/bin/sh\nexec sh \"{}\" \"$@\"\n", kotlinc.display());
        fs::write(&bin, script).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755))
                .map_err(|e| e.to_string())?;
            let _ = fs::remove_file(shim.join("lib"));
            std::os::unix::fs::symlink(dir.join("lib"), shim.join("lib"))
                .map_err(|e| e.to_string())?;
        }
        return Ok(vec![("KOTLIN_HOME", shim.to_string_lossy().into_owned())]);
    }
    // 交给 rune 报错：它会提示安装 kotlinc 或设置 KOTLIN_HOME。
    Ok(Vec::new())
}

#[cfg(unix)]
pub(crate) fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .map(|m| m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
pub(crate) fn executable(_: &Path) -> bool {
    true
}

/// 递归复制目录，保留子目录布局；目标目录按需创建。
pub(crate) fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    let entries = fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?;
    fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let src = entry.path();
        let dst = to.join(entry.file_name());
        if src.is_dir() {
            copy_tree(&src, &dst)?;
        } else {
            fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", src.display()))?;
        }
    }
    Ok(())
}
