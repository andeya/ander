//! Subprocesses and the environment: execution, PATH probing, rustup targets, and the Kotlin shadow directory.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use crate::prelude::*;

/// cargo's home: environment variables take precedence; on Windows there is usually no HOME, so fall back to USERPROFILE.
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
    // The target list does not change within a single run; `all` asks once for iOS and once for Windows.
    static CACHE: OnceLock<Result<Vec<String>, String>> = OnceLock::new();
    CACHE.get_or_init(read_installed_rustup_targets).clone()
}

fn read_installed_rustup_targets() -> Result<Vec<String>, String> {
    let out = Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()
        .map_err(|e| format!("failed to run rustup: {e}"))?;
    if !out.status.success() {
        return Err("rustup target list --installed failed".into());
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

/// Cargo output root: `CARGO_TARGET_DIR` wins (absolute or relative to the project),
/// otherwise the conventional `target`.
pub(crate) fn target_dir(root: &Path) -> PathBuf {
    target_dir_from(root, env::var_os("CARGO_TARGET_DIR"))
}

pub(crate) fn target_dir_from(root: &Path, dir: Option<OsString>) -> PathBuf {
    match dir {
        Some(dir) => {
            let dir = PathBuf::from(dir);
            if dir.is_absolute() {
                dir
            } else {
                root.join(dir)
            }
        }
        None => root.join("target"),
    }
}

/// Search only for the executable in PATH, without running it: neither sips nor
/// iconutil accepts `-version` (exit code 1), so a "try running it" check would
/// wrongly report them as missing.
pub(crate) fn in_path(program: &str) -> bool {
    env::var_os("PATH").is_some_and(|paths| in_path_at(&paths, program))
}

pub(crate) fn in_path_at(paths: &std::ffi::OsStr, program: &str) -> bool {
    env::split_paths(paths).any(|dir| find_in_dir(&dir, program).is_some())
}

/// Locate a zig executable without requiring it on the user's PATH.
///
/// Order: `ZIG` (explicit), `zig` on PATH, then the compiler bundled by the
/// `ziglang` Python package. `cargo-zigbuild` is pointed at this path through
/// `CARGO_ZIGBUILD_ZIG_PATH`, so a Python-only install works too.
pub(crate) fn zig_path() -> Option<PathBuf> {
    if let Some(path) = env::var_os("ZIG")
        .map(PathBuf::from)
        .filter(|path| path.is_file() && executable(path))
    {
        return Some(path);
    }
    if let Some(path) = which("zig") {
        return Some(path);
    }
    for python in ["python3", "python"] {
        let Ok(out) = Command::new(python).args(["-m", "ziglang", "env"]).output() else {
            continue;
        };
        if !out.status.success() {
            continue;
        }
        let Some(path) = zig_exe_from_env(&String::from_utf8_lossy(&out.stdout)) else {
            continue;
        };
        let path = PathBuf::from(path);
        if path.is_file() && executable(&path) {
            return Some(path);
        }
    }
    None
}

/// Read `.zig_exe = "..."` from `python -m ziglang env` output.
pub(crate) fn zig_exe_from_env(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let rest = line.trim().strip_prefix(".zig_exe")?.trim_start();
        let rest = rest.strip_prefix('=')?.trim().strip_prefix('"')?;
        let value = rest.split_once('"')?.0;
        (!value.is_empty()).then(|| value.to_owned())
    })
}

/// Resolve a program in one PATH entry. Windows tools usually live behind
/// `PATHEXT` (`.exe`, `.cmd`, ...); a bare `dir.join(program)` misses all of them.
pub(crate) fn find_in_dir(dir: &Path, program: &str) -> Option<PathBuf> {
    let mut candidates = vec![dir.join(program)];
    if cfg!(windows) && Path::new(program).extension().is_none() {
        for ext in ["exe", "cmd", "bat", "com"] {
            candidates.push(dir.join(format!("{program}.{ext}")));
        }
    }
    candidates
        .into_iter()
        .find(|candidate| candidate.is_file() && executable(candidate))
}

pub(crate) fn run(program: &str, args: &[&str], cwd: &Path) -> Result<(), String> {
    run_env(
        program,
        &args.iter().map(ToString::to_string).collect::<Vec<_>>(),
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
        .map_err(|e| format!("failed to run {program}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} exited with {status}"))
    }
}

// ---------------------------------------------------------------- Kotlin toolchain

/// The kotlinc bundled with Android Studio lacks the executable bit, but `rune android
/// build` execs it directly. Here `KOTLIN_HOME` points at a shadow directory whose
/// `bin/kotlinc` is a `sh` wrapper and whose `lib` symlinks to the real one.
pub(crate) fn kotlin_env(
    root: &Path,
    dry_run: bool,
) -> Result<Vec<(&'static str, String)>, String> {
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
        // `rune android build --dry-run` only validates that kotlinc exists; it does not
        // execute it. Point at the real install so printing a plan never writes the shim.
        if executable(&kotlinc) || dry_run {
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
    // Leave the error to rune: it prompts to install kotlinc or set KOTLIN_HOME.
    Ok(Vec::new())
}

#[cfg(unix)]
pub(crate) fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
pub(crate) fn executable(_: &Path) -> bool {
    true
}

/// Recursively copy a directory, preserving the subdirectory layout; create the destination as needed.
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
