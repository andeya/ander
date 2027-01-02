//! Android host toolchain discovery and per-ABI build environment.
//!
//! Upstream `rune android build` reads the SDK, NDK, JDK, and C compiler from
//! the environment and leaves the C++ compiler (`CXX_<target>`, which the `cc`
//! crate needs) to the caller. These helpers fill unset variables from the
//! standard install locations and derive the per-ABI values. Exported values
//! always win. A multi-ABI build must run one `rune android build --abi=<abi>`
//! per ABI so each target gets its own bindgen clang arguments.

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::bindgen;
use crate::config::Config;
use crate::process::{home_dir, kotlin_env, target_dir};

/// Android API level assumed when the manifest has no `minSdkVersion`; matches
/// Rune's own default.
pub(crate) const DEFAULT_MIN_SDK: u32 = 26;

/// Stamp file under `target/<triple>/<profile>/`: remembers the bindgen clang
/// arguments the cached `rquickjs-sys` bindings were generated with.
const BINDGEN_STAMP: &str = ".rune-pkg-bindgen-args";

/// Crate whose build script does not declare `rerun-if-env-changed` for
/// `BINDGEN_EXTRA_CLANG_ARGS`; its stale bindings are removed when the target
/// arguments change.
const STALE_BINDGEN_CRATE: &str = "rquickjs-sys";

/// The host pieces an Android build needs.
pub(crate) struct AndroidHost {
    sdk: Option<PathBuf>,
    ndk: Option<PathBuf>,
    java_home: Option<PathBuf>,
}

impl AndroidHost {
    /// Discover the SDK, NDK, and JDK from exported variables first, then the
    /// standard Android Studio / SDK locations.
    pub(crate) fn discover() -> Self {
        let home = home_dir();
        let sdk = env_dir("ANDROID_HOME")
            .or_else(|| env_dir("ANDROID_SDK_ROOT"))
            .or_else(|| home.as_deref().and_then(standard_sdk));
        let ndk = env_dir("ANDROID_NDK_LATEST_HOME")
            .or_else(|| env_dir("ANDROID_NDK_HOME"))
            .or_else(|| env_dir("NDK_HOME"))
            .or_else(|| env_dir("ANDROID_NDK_ROOT"))
            .or_else(|| sdk.as_deref().and_then(ndk_under_sdk));
        let java_home = env_dir("JAVA_HOME")
            .or_else(|| home.as_deref().and_then(studio_jdk))
            .or_else(platform_java_home);
        Self {
            sdk,
            ndk,
            java_home,
        }
    }

    /// Variables to export to the Rune child. Already exported values win.
    pub(crate) fn env(&self) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        if !env_set("ANDROID_HOME")
            && !env_set("ANDROID_SDK_ROOT")
            && let Some(sdk) = &self.sdk
        {
            out.push(("ANDROID_HOME", sdk.to_string_lossy().into_owned()));
        }
        if !env_set("ANDROID_NDK_LATEST_HOME")
            && !env_set("ANDROID_NDK_HOME")
            && let Some(ndk) = &self.ndk
        {
            out.push(("ANDROID_NDK_HOME", ndk.to_string_lossy().into_owned()));
        }
        if !env_set("JAVA_HOME")
            && let Some(java) = &self.java_home
        {
            out.push(("JAVA_HOME", java.to_string_lossy().into_owned()));
        }
        if let Some(java) = &self.java_home
            && let Some(path) = env::var_os("PATH")
            && let Some(updated) = prepend_path(&path, &java.join("bin"))
        {
            out.push(("PATH", updated.to_string_lossy().into_owned()));
        }
        out
    }

    /// The newest installed `build-tools/<version>/` holding `zipalign` and
    /// `apksigner`, the same two tools `rune android build` signs with.
    pub(crate) fn build_tools(&self) -> Option<PathBuf> {
        let root = self.sdk.as_ref()?.join("build-tools");
        let mut versions: Vec<PathBuf> = fs::read_dir(&root)
            .ok()?
            .flatten()
            .map(|entry| entry.path())
            .filter(|dir| dir.join("zipalign").is_file() && dir.join("apksigner").is_file())
            .collect();
        versions.sort();
        versions.pop()
    }

    /// `$JAVA_HOME/bin/jar`; the JDK upstream already requires (`javac`/`keytool`).
    pub(crate) fn jar(&self) -> Option<PathBuf> {
        let jar = self.java_home.as_ref()?.join("bin").join("jar");
        jar.is_file().then_some(jar)
    }

    /// `CXX_<target>` for one ABI; upstream sets `CC_<target>` and `AR_<target>`
    /// itself but has no C++ compiler. An exported `CXX_<target>` wins.
    pub(crate) fn cxx_env(&self, abi: &str, min_sdk: u32) -> Vec<(&'static str, String)> {
        let Some(ndk) = &self.ndk else {
            return Vec::new();
        };
        let Some((key, clang)) = cxx_target(abi) else {
            return Vec::new();
        };
        if env_set(key) {
            return Vec::new();
        }
        let Some(host) = bindgen::ndk_host() else {
            return Vec::new();
        };
        let compiler = ndk
            .join("toolchains/llvm/prebuilt")
            .join(host)
            .join("bin")
            .join(format!("{clang}{min_sdk}-clang++"));
        if compiler.is_file() {
            vec![(key, compiler.to_string_lossy().into_owned())]
        } else {
            Vec::new()
        }
    }
}

/// Host discovery plus the environment every Android build shares, resolved once
/// so a multi-ABI loop does not repeat the path probes and `/usr/libexec/java_home`.
pub(crate) struct AndroidEnv {
    host: AndroidHost,
    base: Vec<(&'static str, String)>,
    root: PathBuf,
    min_sdk: u32,
}

impl AndroidEnv {
    /// Kotlin discovery, the SDK/NDK/JDK variables, and the `minSdkVersion` the
    /// per-ABI clang target uses; `dry_run` keeps the Kotlin shim off disk.
    pub(crate) fn discover(
        root: &Path,
        cfg: &Config,
        args: &[String],
        dry_run: bool,
    ) -> Result<Self, String> {
        let host = AndroidHost::discover();
        let mut base = kotlin_env(root, dry_run)?;
        base.extend(host.env());
        Ok(Self {
            host,
            base,
            root: root.to_path_buf(),
            min_sdk: android_min_sdk(root, cfg, args),
        })
    }

    /// Per-ABI variables: the bindgen clang target and the NDK C++ compiler. A
    /// build that selects no ABI keeps the shared environment only.
    pub(crate) fn for_abi(&self, abi: Option<&str>) -> Vec<(&'static str, String)> {
        let Some(abi) = abi else {
            return self.base.clone();
        };
        let mut envs = self.base.clone();
        envs.extend(bindgen::android_env(&self.root, abi, self.min_sdk));
        envs.extend(self.host.cxx_env(abi, self.min_sdk));
        envs
    }

    /// Newest SDK `build-tools/` with `zipalign` + `apksigner`, for the dex
    /// injection's re-align and re-sign.
    pub(crate) fn build_tools(&self) -> Option<PathBuf> {
        self.host.build_tools()
    }

    /// `$JAVA_HOME/bin/jar`, for the dex injection's archive update.
    pub(crate) fn jar(&self) -> Option<PathBuf> {
        self.host.jar()
    }

    /// The `minSdkVersion` upstream was given, for the dex injection's re-sign.
    pub(crate) fn min_sdk(&self) -> u32 {
        self.min_sdk
    }
}

/// Whether a build needs one `--abi` invocation per configured ABI: only when
/// `[android] abis` has several entries, and no ABI selection or help request
/// was given on the command line.
pub(crate) fn abis_for_build(cfg: &Config, args: &[String]) -> Option<Vec<String>> {
    if args.iter().any(|arg| {
        arg == "--abi"
            || arg.starts_with("--abi=")
            || arg == "--split-per-abi"
            || arg == "--help"
            || arg == "-h"
    }) {
        return None;
    }
    (cfg.android.abis.len() > 1).then(|| cfg.android.abis.clone())
}

/// Effective `minSdkVersion`: CLI `--min-sdk` > `[android] min_sdk` in
/// `rune.toml` > the manifest > Rune's default. The manifest path matches
/// upstream: `[android] manifest` when set, else `<crate>/AndroidManifest.xml`.
pub(crate) fn android_min_sdk(root: &Path, cfg: &Config, args: &[String]) -> u32 {
    if let Some(api) = cli_value(args, "--min-sdk").and_then(positive_u32) {
        return api;
    }
    if let Some(api) = cfg.android.min_sdk {
        return api;
    }
    // Upstream resolves a CLI `--android-manifest` before the configured path.
    let manifest = match cli_value(args, "--android-manifest") {
        Some(path) => root.join(path),
        None if cfg.android.manifest.is_empty() => root.join("AndroidManifest.xml"),
        None => root.join(&cfg.android.manifest),
    };
    fs::read_to_string(manifest)
        .ok()
        .and_then(|xml| min_sdk_in(&xml))
        .unwrap_or(DEFAULT_MIN_SDK)
}

fn cli_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let inline = format!("{flag}=");
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if let Some(value) = arg.strip_prefix(&inline) {
            return Some(value);
        }
        if arg == flag {
            i += 1;
            return args.get(i).map(String::as_str);
        }
        i += 1;
    }
    None
}

fn positive_u32(value: &str) -> Option<u32> {
    value.trim().parse::<u32>().ok().filter(|api| *api > 0)
}

/// Numeric `android:minSdkVersion` value in a manifest.
fn min_sdk_in(xml: &str) -> Option<u32> {
    let mut rest = xml;
    while let Some(at) = rest.find("minSdkVersion") {
        rest = &rest[at + "minSdkVersion".len()..];
        let Some(eq) = rest.find('=') else {
            continue;
        };
        let value = rest[eq + 1..].trim_start();
        let Some(body) = value.strip_prefix(['"', '\'']) else {
            continue;
        };
        let digits = &body[..body
            .find(|ch: char| !ch.is_ascii_digit())
            .unwrap_or(body.len())];
        if let Ok(api) = digits.parse::<u32>()
            && api > 0
        {
            return Some(api);
        }
    }
    None
}

/// `RUSTC_WRAPPER` must be cleared for an Android build when it is sccache:
/// `cc` hands the NDK cross compiler to the wrapper, which reports
/// `ToolNotFound` for a non-host compiler.
pub(crate) fn remove_sccache_wrapper() -> bool {
    env::var("RUSTC_WRAPPER").is_ok_and(|value| is_sccache_wrapper(&value))
}

fn is_sccache_wrapper(value: &str) -> bool {
    let name = value.rsplit(['/', '\\']).next().unwrap_or(value);
    matches!(name, "sccache" | "sccache.exe")
}

/// Remove cached build-script output when the clang arguments changed, so a
/// build for another ABI (or a host build) cannot leak stale bindings into this
/// target. `--dry-run` and an explicit `--target-dir` skip it: the first must
/// not write, the second may point outside `target/`.
pub(crate) fn prepare_bindgen_cache(
    envs: &[(&str, String)],
    root: &Path,
    abi: &str,
    profile: &str,
    dry_run: bool,
    custom_target_dir: bool,
) -> Result<(), String> {
    if dry_run || custom_target_dir {
        return Ok(());
    }
    let Some(args) = clang_args(envs) else {
        return Ok(());
    };
    let Some(target) = bindgen::android_target(abi) else {
        return Ok(());
    };
    let base = target_dir(root).join(target).join(profile);
    let stamp = base.join(BINDGEN_STAMP);
    if fs::read_to_string(&stamp).is_ok_and(|seen| seen.trim() == args) {
        return Ok(());
    }
    for stale in stale_build_dirs(&base) {
        fs::remove_dir_all(&stale).map_err(|e| format!("{}: {e}", stale.display()))?;
    }
    Ok(())
}

/// Cargo's build-script output for [`STALE_BINDGEN_CRATE`], in either layout: `build/<pkg>`
/// (current Cargo keeps one directory per package) or `build/<pkg>-<hash>` (older
/// Cargo). Removing the output makes Cargo rerun the script because its files are
/// missing, which regenerates the bindings for the current clang target.
fn stale_build_dirs(base: &Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = fs::read_dir(base.join("build")) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name == STALE_BINDGEN_CRATE
                || name
                    .strip_prefix(STALE_BINDGEN_CRATE)
                    .is_some_and(|rest| rest.starts_with('-'))
        })
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect()
}

/// Remember the bindgen clang arguments after a successful build so the next
/// run for the same ABI keeps the cached bindings.
pub(crate) fn record_bindgen_cache(
    envs: &[(&str, String)],
    root: &Path,
    abi: &str,
    profile: &str,
) -> Result<(), String> {
    let Some(args) = clang_args(envs) else {
        return Ok(());
    };
    let Some(target) = bindgen::android_target(abi) else {
        return Ok(());
    };
    let base = target_dir(root).join(target).join(profile);
    fs::create_dir_all(&base).map_err(|e| format!("{}: {e}", base.display()))?;
    let stamp = base.join(BINDGEN_STAMP);
    fs::write(&stamp, format!("{args}\n")).map_err(|e| format!("{}: {e}", stamp.display()))
}

fn clang_args<'a>(envs: &'a [(&str, String)]) -> Option<&'a str> {
    envs.iter()
        .find(|(key, _)| *key == "BINDGEN_EXTRA_CLANG_ARGS")
        .map(|(_, value)| value.as_str())
}

fn env_dir(key: &str) -> Option<PathBuf> {
    env::var_os(key)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn env_set(key: &str) -> bool {
    env::var_os(key).is_some_and(|value| !value.is_empty())
}

fn standard_sdk(home: &Path) -> Option<PathBuf> {
    [
        home.join("Library/Android/sdk"),
        home.join("Android/Sdk"),
        home.join("Android/sdk"),
    ]
    .into_iter()
    .find(|path| path.is_dir())
}

fn ndk_under_sdk(sdk: &Path) -> Option<PathBuf> {
    bindgen::newest_version_dir(&sdk.join("ndk"))
}

fn studio_jdk(home: &Path) -> Option<PathBuf> {
    let mut candidates = vec![
        home.join("Applications/Android Studio.app/Contents/jbr/Contents/Home"),
        PathBuf::from("/Applications/Android Studio.app/Contents/jbr/Contents/Home"),
        home.join("android-studio/jbr"),
        PathBuf::from("/opt/android-studio/jbr"),
    ];
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        candidates.push(PathBuf::from(local).join("Programs/Android Studio/jbr"));
    }
    candidates.into_iter().find(|path| path.is_dir())
}

fn platform_java_home() -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let out = Command::new("/usr/libexec/java_home").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let path = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    path.is_dir().then_some(path)
}

/// Prepend `dir` to a PATH-style list unless it is already first; other
/// entries are kept in order and duplicates of `dir` are dropped.
pub(crate) fn prepend_path(raw: &OsStr, dir: &Path) -> Option<std::ffi::OsString> {
    let mut entries: Vec<PathBuf> = env::split_paths(raw).collect();
    if entries.first().is_some_and(|first| first == dir) {
        return None;
    }
    entries.retain(|entry| entry != dir);
    entries.insert(0, dir.to_path_buf());
    env::join_paths(entries).ok()
}

/// `CXX_<target>` and the clang wrapper triple for an ABI. `cc` uses
/// underscores in the variable name while the NDK wrapper keeps hyphens.
fn cxx_target(abi: &str) -> Option<(&'static str, &'static str)> {
    Some(match abi {
        "arm64-v8a" => ("CXX_aarch64_linux_android", "aarch64-linux-android"),
        "armeabi-v7a" => ("CXX_armv7_linux_androideabi", "armv7a-linux-androideabi"),
        "x86_64" => ("CXX_x86_64_linux_android", "x86_64-linux-android"),
        "x86" => ("CXX_i686_linux_android", "i686-linux-android"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cxx_variables_follow_the_cc_crate_target_names() {
        assert_eq!(
            cxx_target("arm64-v8a"),
            Some(("CXX_aarch64_linux_android", "aarch64-linux-android"))
        );
        assert_eq!(
            cxx_target("armeabi-v7a"),
            Some(("CXX_armv7_linux_androideabi", "armv7a-linux-androideabi"))
        );
        assert_eq!(
            cxx_target("x86_64"),
            Some(("CXX_x86_64_linux_android", "x86_64-linux-android"))
        );
        assert_eq!(
            cxx_target("x86"),
            Some(("CXX_i686_linux_android", "i686-linux-android"))
        );
        assert_eq!(cxx_target("riscv64"), None);
    }

    #[test]
    fn cxx_env_points_at_the_ndk_clang_wrapper() {
        // An exported CXX_<target> is the caller's choice and wins over discovery.
        if env_set("CXX_armv7_linux_androideabi") {
            return;
        }
        let root = test_root("cxx-env");
        let host = bindgen::ndk_host().expect("this host has an NDK prebuilt directory");
        let bin = root.join("toolchains/llvm/prebuilt").join(host).join("bin");
        fs::create_dir_all(&bin).unwrap();
        let compiler = bin.join("armv7a-linux-androideabi26-clang++");
        fs::write(&compiler, "").unwrap();
        let tools = AndroidHost {
            sdk: None,
            ndk: Some(root.clone()),
            java_home: None,
        };
        assert_eq!(
            tools.cxx_env("armeabi-v7a", 26),
            vec![(
                "CXX_armv7_linux_androideabi",
                compiler.to_string_lossy().into_owned()
            )]
        );
        assert!(
            tools.cxx_env("arm64-v8a", 26).is_empty(),
            "a missing compiler yields no variable instead of a broken path"
        );
        assert_eq!(tools.cxx_env("riscv64", 26), Vec::new(), "unknown ABI");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn min_sdk_reads_the_manifest_and_defaults_to_26() {
        assert_eq!(
            min_sdk_in("<uses-sdk android:minSdkVersion=\"26\" android:targetSdkVersion=\"35\" />"),
            Some(26)
        );
        assert_eq!(
            min_sdk_in("<uses-sdk android:minSdkVersion = '24' />"),
            Some(24)
        );
        assert_eq!(min_sdk_in("<uses-sdk android:minSdkVersion=\"0\" />"), None);
        assert_eq!(
            min_sdk_in("<uses-sdk android:minSdkVersion=\"wide\" />"),
            None
        );
        assert_eq!(min_sdk_in("<manifest />"), None);
    }

    #[test]
    fn min_sdk_respects_cli_then_rune_toml_then_manifest() {
        let root = test_root("min-sdk");
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        fs::write(
            root.join("AndroidManifest.xml"),
            "<manifest><uses-sdk android:minSdkVersion=\"24\" /></manifest>",
        )
        .unwrap();
        let cfg = crate::config::load_config(&root).expect("config loads");
        assert_eq!(cfg.android.min_sdk, None);
        assert_eq!(android_min_sdk(&root, &cfg, &[]), 24);

        fs::write(root.join("rune.toml"), "[android]\nmin_sdk = 28\n").unwrap();
        let cfg = crate::config::load_config(&root).expect("config loads");
        assert_eq!(cfg.android.min_sdk, Some(28));
        assert_eq!(android_min_sdk(&root, &cfg, &[]), 28);
        assert_eq!(
            android_min_sdk(&root, &cfg, &["--min-sdk".into(), "30".into()]),
            30
        );
        assert_eq!(android_min_sdk(&root, &cfg, &["--min-sdk=31".into()]), 31);
        assert_eq!(
            android_min_sdk(&root, &cfg, &["--min-sdk".into(), "wide".into()]),
            28
        );

        fs::create_dir_all(root.join("packaging/android")).unwrap();
        fs::write(
            root.join("packaging/android/AndroidManifest.xml"),
            "<manifest><uses-sdk android:minSdkVersion=\"27\" /></manifest>",
        )
        .unwrap();
        fs::write(
            root.join("rune.toml"),
            "[android]\nmanifest = \"packaging/android/AndroidManifest.xml\"\n",
        )
        .unwrap();
        let cfg = crate::config::load_config(&root).expect("config loads");
        assert_eq!(android_min_sdk(&root, &cfg, &[]), 27);

        fs::write(
            root.join("custom.xml"),
            "<manifest><uses-sdk android:minSdkVersion=\"29\" /></manifest>",
        )
        .unwrap();
        assert_eq!(
            android_min_sdk(
                &root,
                &cfg,
                &["--android-manifest".into(), "custom.xml".into()]
            ),
            29,
            "a CLI manifest outranks the configured one, like upstream"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cargo_metadata_fills_android_defaults_below_rune_toml() {
        let root = test_root("android-metadata");
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n\
             [package.metadata.rune.android]\nmin_sdk = 25\n\
             abis = [\"x86_64\", \"arm64-v8a\"]\n\
             manifest = \"packaging/android/AndroidManifest.xml\"\n",
        )
        .unwrap();
        fs::create_dir_all(root.join("packaging/android")).unwrap();
        fs::write(
            root.join("packaging/android/AndroidManifest.xml"),
            "<manifest><uses-sdk android:minSdkVersion=\"23\" /></manifest>",
        )
        .unwrap();
        let cfg = crate::config::load_config(&root).expect("config loads");
        assert_eq!(
            cfg.android.min_sdk,
            Some(25),
            "metadata outranks the manifest"
        );
        assert_eq!(android_min_sdk(&root, &cfg, &[]), 25);
        assert_eq!(cfg.android.abis, ["x86_64", "arm64-v8a"]);
        assert_eq!(
            cfg.android.manifest,
            "packaging/android/AndroidManifest.xml"
        );

        fs::write(
            root.join("rune.toml"),
            "[android]\nmin_sdk = 28\nabis = [\"arm64-v8a\"]\n\
             manifest = \"packaging/android/own.xml\"\n",
        )
        .unwrap();
        fs::write(
            root.join("packaging/android/own.xml"),
            "<manifest><uses-sdk android:minSdkVersion=\"27\" /></manifest>",
        )
        .unwrap();
        let cfg = crate::config::load_config(&root).expect("config loads");
        assert_eq!(
            cfg.android.min_sdk,
            Some(28),
            "rune.toml wins over metadata"
        );
        assert_eq!(android_min_sdk(&root, &cfg, &[]), 28);
        assert_eq!(
            cfg.android.abis,
            ["arm64-v8a"],
            "rune.toml abis replace metadata"
        );
        assert_eq!(cfg.android.manifest, "packaging/android/own.xml");

        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n\
             [package.metadata.rune.android]\nmin_sdk = \"wide\"\n",
        )
        .unwrap();
        let err = crate::config::load_config(&root)
            .err()
            .expect("a string min_sdk must be rejected");
        assert!(
            err.starts_with("Cargo.toml:"),
            "a bad metadata value names the file it came from: {err}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn multi_abi_loop_only_runs_without_explicit_selection() {
        let root = std::env::temp_dir().join(format!("ander-rune-pkg-abis-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        fs::write(
            root.join("rune.toml"),
            "[android]\nabis = [\"arm64-v8a\", \"armeabi-v7a\"]\n",
        )
        .unwrap();
        let cfg = crate::config::load_config(&root).expect("config loads");
        assert_eq!(cfg.android.abis, ["arm64-v8a", "armeabi-v7a"]);
        let args = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(
            abis_for_build(&cfg, &args(&["--release"])),
            Some(vec!["arm64-v8a".into(), "armeabi-v7a".into()])
        );
        assert_eq!(abis_for_build(&cfg, &args(&["--abi=x86_64"])), None);
        assert_eq!(abis_for_build(&cfg, &args(&["--abi", "x86_64"])), None);
        assert_eq!(abis_for_build(&cfg, &args(&["--split-per-abi"])), None);
        assert_eq!(abis_for_build(&cfg, &args(&["--help"])), None);

        fs::write(
            root.join("rune.toml"),
            "[android]\nabis = [\"arm64-v8a\", \"arm64-v8a\"]\n",
        )
        .unwrap();
        let cfg = crate::config::load_config(&root).expect("config loads");
        assert_eq!(cfg.android.abis, ["arm64-v8a"], "duplicates collapse");
        assert_eq!(
            abis_for_build(&cfg, &args(&["--release"])),
            None,
            "one ABI after dedup takes the single-ABI path"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn path_prepending_skips_unchanged_entries_and_drops_duplicates() {
        let raw = env::join_paths(["/z/bin", "/a/bin"]).unwrap();
        let updated = prepend_path(&raw, Path::new("/a/bin")).unwrap();
        let entries: Vec<PathBuf> = env::split_paths(&updated).collect();
        assert_eq!(entries, [PathBuf::from("/a/bin"), PathBuf::from("/z/bin")]);
        let same = env::join_paths(["/a/bin", "/z/bin"]).unwrap();
        assert_eq!(prepend_path(&same, Path::new("/a/bin")), None);
    }

    #[test]
    fn sccache_wrappers_are_recognized_by_file_name() {
        assert!(is_sccache_wrapper("sccache"));
        assert!(is_sccache_wrapper("/usr/local/bin/sccache"));
        assert!(is_sccache_wrapper(r"C:\tools\sccache.exe"));
        assert!(!is_sccache_wrapper(""));
        assert!(!is_sccache_wrapper("sccache-wrapper"));
    }

    #[test]
    fn stale_bindgen_cache_is_removed_only_when_the_target_changed() {
        let root = test_root("bindgen-cache");
        // Current Cargo keeps one directory per package; older Cargo appends a
        // metadata hash to the package name. Both layouts hold the build-script output.
        let modern = root.join("target/aarch64-linux-android/release/build/rquickjs-sys/1234abcd");
        let flat = root.join("target/aarch64-linux-android/release/build/rquickjs-sys-5678ef01");
        let unrelated = root.join("target/aarch64-linux-android/release/build/libc-12345678");
        for dir in [&modern, &flat, &unrelated] {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join("bindings.rs"), "stale").unwrap();
        }
        let envs = vec![(
            "BINDGEN_EXTRA_CLANG_ARGS",
            "--target=aarch64-linux-android26".to_string(),
        )];
        prepare_bindgen_cache(&envs, &root, "arm64-v8a", "release", false, false).unwrap();
        assert!(
            !modern.exists(),
            "first run has no stamp, so the modern build dir is cleared"
        );
        assert!(
            !flat.exists(),
            "the flat <pkg>-<hash> layout is cleared too"
        );
        assert!(unrelated.exists(), "other build scripts keep their output");
        fs::create_dir_all(&modern).unwrap();
        fs::write(modern.join("bindings.rs"), "kept").unwrap();
        record_bindgen_cache(&envs, &root, "arm64-v8a", "release").unwrap();
        prepare_bindgen_cache(&envs, &root, "arm64-v8a", "release", false, false).unwrap();
        assert!(
            modern.exists(),
            "the same clang args keep the cached bindings"
        );

        let changed = vec![(
            "BINDGEN_EXTRA_CLANG_ARGS",
            "--target=aarch64-linux-android24".to_string(),
        )];
        prepare_bindgen_cache(&changed, &root, "arm64-v8a", "release", false, false).unwrap();
        assert!(
            !modern.exists(),
            "changed clang args clear the cached bindings"
        );

        let v7 = root.join("target/armv7-linux-androideabi/release/build/rquickjs-sys-9abc");
        fs::create_dir_all(&v7).unwrap();
        let envs_v7 = vec![(
            "BINDGEN_EXTRA_CLANG_ARGS",
            "--target=armv7a-linux-androideabi26".to_string(),
        )];
        prepare_bindgen_cache(&envs_v7, &root, "armeabi-v7a", "release", false, true).unwrap();
        assert!(
            v7.exists(),
            "an explicit --target-dir skips the cache cleanup"
        );
        let _ = fs::remove_dir_all(&root);
    }

    fn test_root(tag: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("ander-rune-pkg-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }
}
