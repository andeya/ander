//! Host environment for crates that run `bindgen` in a build script.
//!
//! `bindgen` links the host `libclang` and preprocesses the *target's* headers, so an
//! Android or iOS build needs two things the toolchain does not export by itself:
//! `LIBCLANG_PATH`, and `BINDGEN_EXTRA_CLANG_ARGS` pointing clang at the NDK sysroot or
//! the Apple SDK. Every project with a `-sys` crate otherwise copies the same shell
//! prelude; this module derives it from the SDK/NDK on disk and only for projects that
//! actually depend on `bindgen`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// `Cargo.lock` is the dependency graph actually built; a `bindgen` entry means some
/// build script will look for libclang.
pub(crate) fn project_uses_bindgen(root: &Path) -> bool {
    fs::read_to_string(root.join("Cargo.lock"))
        .is_ok_and(|lock| lock.lines().any(|line| line.trim() == "name = \"bindgen\""))
}

/// Rust target triple for an Android ABI name or a rune `--abi` value.
pub(crate) fn android_target(abi: &str) -> Option<&'static str> {
    Some(match abi {
        "arm64-v8a" | "aarch64" | "aarch64-linux-android" => "aarch64-linux-android",
        "armeabi-v7a" | "armv7" | "armv7-linux-androideabi" => "armv7-linux-androideabi",
        "x86" | "i686" | "i686-linux-android" => "i686-linux-android",
        "x86_64" | "x86_64-linux-android" => "x86_64-linux-android",
        _ => return None,
    })
}

/// The single `--abi` a build targets, if the command names exactly one. A multi-ABI
/// build cannot share one `BINDGEN_EXTRA_CLANG_ARGS`: each target needs its own sysroot.
pub(crate) fn single_abi(args: &[String]) -> Option<String> {
    let mut found: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let value = if let Some(value) = arg.strip_prefix("--abi=") {
            Some(value.to_string())
        } else if arg == "--abi" {
            i += 1;
            args.get(i).cloned()
        } else {
            None
        };
        if let Some(value) = value {
            if found.as_deref().is_some_and(|seen| seen != value) {
                return None;
            }
            found = Some(value);
        }
        i += 1;
    }
    found
}

/// Environment for one Android target: libclang plus the NDK sysroot include paths.
/// An already exported `LIBCLANG_PATH`/`BINDGEN_EXTRA_CLANG_ARGS` wins, so a CI image
/// with an unusual layout stays in control.
pub(crate) fn android_env(root: &Path, abi: &str, min_sdk: u32) -> Vec<(&'static str, String)> {
    if !project_uses_bindgen(root) {
        return Vec::new();
    }
    let Some((clang, include)) = android_clang_target(abi) else {
        return Vec::new();
    };
    let mut envs = Vec::new();
    if let Some(libclang) = libclang() {
        envs.push(("LIBCLANG_PATH", libclang.to_string_lossy().into_owned()));
    }
    if env::var_os("BINDGEN_EXTRA_CLANG_ARGS").is_none()
        && let Some(ndk) = ndk()
        && let Some(host) = ndk_host()
    {
        let sysroot = ndk
            .join("toolchains/llvm/prebuilt")
            .join(host)
            .join("sysroot");
        if sysroot.is_dir() {
            let target_include = sysroot.join("usr/include").join(include);
            envs.push((
                "BINDGEN_EXTRA_CLANG_ARGS",
                format!(
                    "--target={clang}{min_sdk} --sysroot={} -I{} -I{}",
                    sysroot.display(),
                    sysroot.join("usr/include").display(),
                    target_include.display()
                ),
            ));
        }
    }
    envs
}

/// The clang target triple (without the API level) and the sysroot include
/// directory name for an Android ABI. 32-bit ARM differs in both: clang spells
/// the triple `armv7a-linux-androideabi` while the sysroot directory is
/// `arm-linux-androideabi`.
pub(crate) fn android_clang_target(abi: &str) -> Option<(&'static str, &'static str)> {
    Some(match abi {
        "arm64-v8a" | "aarch64" | "aarch64-linux-android" => {
            ("aarch64-linux-android", "aarch64-linux-android")
        }
        "armeabi-v7a" | "armv7" | "armv7-linux-androideabi" => {
            ("armv7a-linux-androideabi", "arm-linux-androideabi")
        }
        "x86_64" | "x86_64-linux-android" => ("x86_64-linux-android", "x86_64-linux-android"),
        "x86" | "i686" | "i686-linux-android" => ("i686-linux-android", "i686-linux-android"),
        _ => return None,
    })
}

/// Environment for one iOS target; `sdk` is `iphoneos` or `iphonesimulator`. Clang only
/// knows the device triple, so a `-sim` target keeps its SDK but drops the suffix.
pub(crate) fn ios_env(root: &Path, target: &str, sdk: &str) -> Vec<(&'static str, String)> {
    if !project_uses_bindgen(root) {
        return Vec::new();
    }
    let mut envs = Vec::new();
    if let Some(libclang) = libclang() {
        envs.push(("LIBCLANG_PATH", libclang.to_string_lossy().into_owned()));
    }
    if env::var_os("BINDGEN_EXTRA_CLANG_ARGS").is_none()
        && let Some(sdk_path) = apple_sdk(sdk)
    {
        let clang_target = target.strip_suffix("-sim").unwrap_or(target);
        envs.push((
            "BINDGEN_EXTRA_CLANG_ARGS",
            format!("--target={clang_target} -isysroot {}", sdk_path.display()),
        ));
    }
    envs
}

pub(crate) fn ndk() -> Option<PathBuf> {
    for key in [
        "ANDROID_NDK_LATEST_HOME",
        "ANDROID_NDK_HOME",
        "NDK_HOME",
        "ANDROID_NDK_ROOT",
    ] {
        if let Some(dir) = env::var_os(key).map(PathBuf::from)
            && dir.is_dir()
        {
            return Some(dir);
        }
    }
    let mut sdk_roots: Vec<PathBuf> = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
        .iter()
        .filter_map(|key| env::var_os(key).map(PathBuf::from))
        .collect();
    if let Some(home) = env::var_os("HOME").map(PathBuf::from) {
        sdk_roots.push(home.join("Library/Android/sdk"));
        sdk_roots.push(home.join("Android/Sdk"));
        sdk_roots.push(home.join("Android/sdk"));
    }
    sdk_roots
        .into_iter()
        .find_map(|sdk| newest_version_dir(&sdk.join("ndk")))
}

pub(crate) fn ndk_host() -> Option<&'static str> {
    Some(match std::env::consts::OS {
        "macos" => "darwin-x86_64",
        "linux" => "linux-x86_64",
        "windows" => "windows-x86_64",
        _ => return None,
    })
}

fn apple_sdk(sdk: &str) -> Option<PathBuf> {
    let out = Command::new("xcrun")
        .args(["--sdk", sdk, "--show-sdk-path"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let path = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    path.is_dir().then_some(path)
}

fn libclang() -> Option<PathBuf> {
    if let Some(dir) = env::var_os("LIBCLANG_PATH").map(PathBuf::from)
        && dir.is_dir()
    {
        return Some(dir);
    }
    if cfg!(target_os = "macos") {
        let xcode = PathBuf::from(
            "/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib",
        );
        if xcode.is_dir() {
            return Some(xcode);
        }
    }
    if let Some(dir) = llvm_config_libdir() {
        return Some(dir);
    }
    let mut roots = vec![PathBuf::from("/usr/lib")];
    if cfg!(windows) {
        roots.push(PathBuf::from(r"C:\Program Files\LLVM\lib"));
    }
    roots.into_iter().find_map(|root| newest_version_dir(&root))
}

fn llvm_config_libdir() -> Option<PathBuf> {
    let out = Command::new("llvm-config").arg("--libdir").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let path = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    path.is_dir().then_some(path)
}

/// Newest `llvm-*`/`<major.rs>` directory under a root: version components compare
/// numerically (`llvm-9` loses to `llvm-18`, where lexicographic order says otherwise).
pub(crate) fn newest_version_dir(root: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(root).ok()?;
    let mut best: Option<(Vec<u64>, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let version = version_key(name);
        if version.is_empty() {
            continue;
        }
        if best.as_ref().is_none_or(|(seen, _)| version > *seen) {
            best = Some((version, path));
        }
    }
    best.map(|(_, path)| path)
}

/// Numeric components of a directory name; `llvm-18.1.3` and `26.1.10909125` both
/// compare correctly, non-numeric names yield nothing.
fn version_key(name: &str) -> Vec<u64> {
    name.split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_abis_map_to_the_ndk_triples() {
        assert_eq!(android_target("arm64-v8a"), Some("aarch64-linux-android"));
        assert_eq!(android_target("x86_64"), Some("x86_64-linux-android"));
        assert_eq!(
            android_target("armeabi-v7a"),
            Some("armv7-linux-androideabi")
        );
        assert_eq!(android_target("x86"), Some("i686-linux-android"));
        assert_eq!(android_target("riscv64"), None);
    }

    #[test]
    fn only_one_named_abi_gets_bindgen_flags() {
        let args = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(
            single_abi(&args(&["--abi", "x86_64"])).as_deref(),
            Some("x86_64")
        );
        assert_eq!(
            single_abi(&args(&["--abi=arm64-v8a"])).as_deref(),
            Some("arm64-v8a")
        );
        assert_eq!(
            single_abi(&args(&["--abi=x86_64", "--abi=x86_64"])).as_deref(),
            Some("x86_64")
        );
        assert_eq!(
            single_abi(&args(&["--abi=x86_64", "--abi=arm64-v8a"])),
            None
        );
        assert_eq!(single_abi(&args(&["--debug"])), None);
    }

    #[test]
    fn android_clang_targets_match_the_ndk_sysroot_directories() {
        assert_eq!(
            android_clang_target("arm64-v8a"),
            Some(("aarch64-linux-android", "aarch64-linux-android"))
        );
        assert_eq!(
            android_clang_target("armeabi-v7a"),
            Some(("armv7a-linux-androideabi", "arm-linux-androideabi"))
        );
        assert_eq!(
            android_clang_target("x86_64"),
            Some(("x86_64-linux-android", "x86_64-linux-android"))
        );
        assert_eq!(
            android_clang_target("x86"),
            Some(("i686-linux-android", "i686-linux-android"))
        );
        assert_eq!(android_clang_target("riscv64"), None);
    }

    #[test]
    fn version_directories_compare_numerically() {
        assert!(version_key("llvm-18.1.3") > version_key("llvm-9.0"));
        assert!(version_key("26.1.10909125") > version_key("25.2.9519653"));
        assert_eq!(version_key("ndk"), Vec::<u64>::new());
    }
}
