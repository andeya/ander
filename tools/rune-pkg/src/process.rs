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

/// A Windows-target `llvm-ar` to inject as `AR_x86_64_pc_windows_msvc`, when none is exported
/// yet. When cross-compiling from macOS/Linux, the cc builds of C dependencies such as
/// ring need it to archive COFF objects; prefer the already-exported
/// `AR_x86_64_pc_windows_msvc`/`AR` (used directly by cc-rs, no injection needed), then a
/// bare `llvm-ar` on PATH, and finally scan the LLVM binutils bundled with the rustup
/// toolchain (`<toolchain>/lib/rustlib/<host>/bin/llvm-ar`; rustc releases ship llvm-ar
/// but usually not llvm-rc).
pub(crate) fn llvm_ar_to_export() -> Option<PathBuf> {
    if env::var_os("AR_x86_64_pc_windows_msvc").is_some() || env::var_os("AR").is_some() {
        return None;
    }
    llvm_ar_on_path().or_else(llvm_ar_in_rustup)
}

fn llvm_ar_on_path() -> Option<PathBuf> {
    in_path("llvm-ar").then(|| PathBuf::from("llvm-ar"))
}

/// Scan every rustup toolchain for its bundled LLVM binutils.
fn llvm_ar_in_rustup() -> Option<PathBuf> {
    llvm_ar_in_rustup_at(&rustup_home()?.join("toolchains"))
}

fn llvm_ar_in_rustup_at(toolchains: &Path) -> Option<PathBuf> {
    for toolchain in fs::read_dir(toolchains).ok()?.flatten() {
        let Ok(rustlib) = fs::read_dir(toolchain.path().join("lib/rustlib")) else {
            continue;
        };
        for host in rustlib.flatten() {
            let bin = host.path().join("bin/llvm-ar");
            if bin.is_file() {
                return Some(bin);
            }
        }
    }
    None
}

fn rustup_home() -> Option<PathBuf> {
    env::var_os("RUSTUP_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|home| home.join(".rustup")))
}

/// Fail before a build starts when a rustup target is absent: check before rustc reports
/// E0463, saving a whole compilation round (used by android's ABIs and Windows cross).
pub(crate) fn ensure_rustup_target(target: &str) -> Result<(), String> {
    // Toolchains without rustup cannot be probed; fall back to rustc's own E0463.
    let Ok(installed) = installed_rustup_targets() else {
        return Ok(());
    };
    if installed.iter().any(|installed| installed == target) {
        return Ok(());
    }
    Err(format!(
        "Missing Rust target {target}: run `rustup target add {target}`"
    ))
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

/// The built app binary for `profile`; `build_bin` and `--dry-run` plans must agree on
/// this path, so both go through here.
pub(crate) fn bin_path(root: &Path, cfg: &Config, profile: Profile) -> PathBuf {
    target_dir(root)
        .join(profile.dir())
        .join(format!("{}{}", cfg.bin, env::consts::EXE_SUFFIX))
}

/// `cargo build --bin <bin> [--release] [features]`; returns the binary and fails when
/// cargo succeeded but produced nothing (a `[[bin]]` name mismatch would otherwise
/// surface much later as a missing file).
pub(crate) fn build_bin(
    root: &Path,
    cfg: &Config,
    profile: Profile,
    features: &[String],
) -> Result<PathBuf, String> {
    let mut argv = vec!["build".to_string(), "--bin".to_string(), cfg.bin.clone()];
    if profile == Profile::Release {
        argv.push("--release".to_string());
    }
    argv.extend(features.iter().cloned());
    run_env("cargo", &argv, root, &[])?;
    let bin = bin_path(root, cfg, profile);
    if !bin.is_file() {
        return Err(format!("{} was not generated", bin.display()));
    }
    Ok(bin)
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
    run_env_with(program, args, cwd, envs, &[])
}

/// Like [`run_env`], with inherited variables removed for the child (`RUSTC_WRAPPER`
/// during Android builds, where sccache cannot wrap the NDK cross compiler).
pub(crate) fn run_env_with(
    program: &str,
    args: &[String],
    cwd: &Path,
    envs: &[(&str, String)],
    remove: &[&str],
) -> Result<(), String> {
    println!("+ {}", shown(program, args));
    let mut cmd = Command::new(program);
    cmd.args(args).current_dir(cwd).stdin(Stdio::null());
    for (key, value) in envs {
        cmd.env(key, value);
    }
    for key in remove {
        cmd.env_remove(key);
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

/// Every target the active toolchain knows (`rustc --print target-list`). Rust dropped
/// some Apple simulator triples over time, so a target name can exist in docs but not in
/// the installed compiler.
pub(crate) fn rustc_targets() -> Result<Vec<String>, String> {
    let out = Command::new("rustc")
        .args(["--print", "target-list"])
        .output()
        .map_err(|e| format!("failed to run rustc: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "`rustc --print target-list` exited with {}",
            out.status
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

/// `adb` from PATH, then `<sdk>/platform-tools` under `ANDROID_HOME`/`ANDROID_SDK_ROOT`.
pub(crate) fn adb_path() -> Result<PathBuf, String> {
    android_tool("adb", "platform-tools").ok_or_else(|| {
        "adb not found: install Android platform-tools or set ANDROID_HOME \
         (`cargo rune-pkg doctor --platform android` lists what is missing)"
            .to_string()
    })
}

/// `emulator` from PATH, then `<sdk>/emulator` under `ANDROID_HOME`/`ANDROID_SDK_ROOT`.
pub(crate) fn emulator_path() -> Result<PathBuf, String> {
    android_tool("emulator", "emulator").ok_or_else(|| {
        "emulator not found: install the Android emulator or set ANDROID_HOME".to_string()
    })
}

fn android_tool(program: &str, dir: &str) -> Option<PathBuf> {
    if let Some(path) = which(program) {
        return Some(path);
    }
    for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        let Some(home) = env::var_os(var) else {
            continue;
        };
        let candidate = PathBuf::from(home).join(dir).join(if cfg!(windows) {
            format!("{program}.exe")
        } else {
            program.to_string()
        });
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn llvm_ar_in_rustup_at_finds_bundled_binutils() {
        let root =
            std::env::temp_dir().join(format!("ander-rune-pkg-llvm-ar-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let bin = root.join("1.100.0/lib/rustlib/x86_64-apple-darwin/bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("llvm-ar"), b"#!/bin/sh\n").unwrap();
        assert_eq!(llvm_ar_in_rustup_at(&root), Some(bin.join("llvm-ar")));
        // Toolchains without llvm-ar return None.
        let empty = root.join("empty/lib/rustlib/x86_64-apple-darwin/bin");
        fs::create_dir_all(&empty).unwrap();
        let root2 = std::env::temp_dir().join(format!(
            "ander-rune-pkg-llvm-ar-none-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root2);
        fs::create_dir_all(root2.join("t/lib/rustlib/x86_64-apple-darwin/bin")).unwrap();
        assert_eq!(llvm_ar_in_rustup_at(&root2), None);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&root2);
    }
}
