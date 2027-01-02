//! Read-only preflight checks for the external tools used by each platform.
//!
//! `doctor` never installs anything: platform SDKs are too large, too
//! platform-specific, and often license-gated to fetch behind the user's back.
//! It reports what is present, what is missing, and the exact command that
//! fixes each missing item.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::prelude::*;

const WINDOWS_TARGET: &str = "x86_64-pc-windows-msvc";
const IOS_DEVICE_TARGET: &str = "aarch64-apple-ios";
const IOS_SIM_TARGET: &str = "aarch64-apple-ios-sim";
const WASM_TARGET: &str = "wasm32-unknown-unknown";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Ok,
    Warn,
    Missing,
}

struct Check {
    scope: &'static str,
    item: String,
    status: Status,
    detail: String,
    hint: Option<String>,
}

impl Check {
    fn ok(scope: &'static str, item: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::new(scope, item, Status::Ok, detail, None)
    }

    fn flag(
        status: Status,
        scope: &'static str,
        item: impl Into<String>,
        detail: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self::new(scope, item, status, detail, Some(hint.into()))
    }

    fn new(
        scope: &'static str,
        item: impl Into<String>,
        status: Status,
        detail: impl Into<String>,
        hint: Option<String>,
    ) -> Self {
        Self {
            scope,
            item: item.into(),
            status,
            detail: detail.into(),
            hint,
        }
    }

    fn marker(&self) -> &'static str {
        match self.status {
            Status::Ok => "ok",
            Status::Warn => "warn",
            Status::Missing => "missing",
        }
    }
}

pub(crate) fn doctor(root: &Path, args: &[String]) -> Result<(), String> {
    let cfg = load_config(root)?;
    let (platforms, strict) = doctor_args(args, &cfg)?;
    let mut checks = host_checks(root);
    for platform in platforms {
        match platform {
            Platform::Mac => mac_checks(&mut checks),
            Platform::Windows => windows_checks(&mut checks),
            Platform::Android => android_checks(&cfg, &mut checks),
            Platform::Ios => ios_checks(&mut checks),
            Platform::Linux => linux_checks(&mut checks),
            Platform::Wasm => wasm_checks(root, &mut checks),
        }
    }

    println!("cargo-rune-pkg doctor");
    println!(
        "Project: {} ({} {})",
        root.display(),
        cfg.package,
        cfg.version
    );
    println!("Host: {} {}", env::consts::OS, env::consts::ARCH);
    let mut scope = "";
    for check in &checks {
        if check.scope != scope {
            scope = check.scope;
            println!("\n{scope}");
        }
        println!(
            "  {:<7} {:<24} {}",
            check.marker(),
            check.item,
            check.detail
        );
    }

    let missing = checks
        .iter()
        .filter(|check| check.status == Status::Missing)
        .count();
    let warnings = checks
        .iter()
        .filter(|check| check.status == Status::Warn)
        .count();
    if missing == 0 {
        println!("\nAll required checks passed.");
    } else {
        println!("\n{missing} required check(s) failed, {warnings} warning(s).");
    }
    if checks
        .iter()
        .any(|check| check.status != Status::Ok && check.hint.is_some())
    {
        println!("\nHints:");
        for check in &checks {
            if check.status != Status::Ok
                && let Some(hint) = &check.hint
            {
                println!("  {}: {hint}", check.item);
            }
        }
    }

    if strict && missing > 0 {
        return Err(format!("{missing} required prerequisite(s) missing"));
    }
    Ok(())
}

/// Platform list defaults to `[rune-pkg] all`; `--platform` narrows it.
pub(crate) fn doctor_args(args: &[String], cfg: &Config) -> Result<(Vec<Platform>, bool), String> {
    let (rest, mut names) = take_platform(args)?;
    let mut strict = false;
    for arg in &rest {
        if arg == "--strict" {
            strict = true;
        } else {
            return Err(unknown_arg("doctor", arg));
        }
    }
    if names.is_empty() {
        names.clone_from(&cfg.all);
    }
    Ok((
        parse_platforms(&names, "cargo rune-pkg doctor --platform")?,
        strict,
    ))
}

fn host_checks(root: &Path) -> Vec<Check> {
    let mut checks = Vec::new();
    for program in ["cargo", "rustc"] {
        checks.push(program_check("Host", program, program, false));
    }
    checks.push(program_check("Host", "rustup", "rustup", true));
    checks.push(rune_check(root));
    checks
}

fn program_check(scope: &'static str, item: &'static str, program: &str, optional: bool) -> Check {
    if !in_path(program) {
        let (status, hint) = if optional {
            (
                Status::Warn,
                format!("install {program} if you need rustup targets or toolchains"),
            )
        } else {
            (
                Status::Missing,
                format!("install {program} and make sure it is on PATH"),
            )
        };
        return Check::flag(
            status,
            scope,
            item,
            format!("`{program}` is not on PATH"),
            hint,
        );
    }
    match command_version(program) {
        Some(version) => Check::ok(scope, item, version),
        None => Check::ok(scope, item, "found on PATH"),
    }
}

fn rune_check(root: &Path) -> Check {
    let pinned = pinned_rev(root).ok();
    if let Some(raw) = env::var_os("RUNE") {
        let path = PathBuf::from(&raw);
        if !path.is_file() {
            return Check::flag(
                Status::Missing,
                "Host",
                "rune",
                format!("RUNE points to a missing file: {}", path.display()),
                "set RUNE to the rune executable, or unset it to use PATH",
            );
        }
        return rune_version_check(&path, pinned.as_deref(), "RUNE");
    }

    if let Some(path) = which("rune") {
        return rune_version_check(&path, pinned.as_deref(), "PATH");
    }
    let cached =
        root.join("target/rune-cli/bin")
            .join(if cfg!(windows) { "rune.exe" } else { "rune" });
    if cached.is_file() {
        // The cache is a per-rev install: a stale binary there is not "ok".
        return rune_version_check(&cached, pinned.as_deref(), "target/rune-cli");
    }
    match pinned {
        Some(rev) => Check::flag(
            Status::Warn,
            "Host",
            "rune",
            format!("not installed; first build installs pinned rev {rev}"),
            "run `cargo fetch` once, then retry packaging; no manual install is needed",
        ),
        None => Check::flag(
            Status::Missing,
            "Host",
            "rune",
            "not found on PATH and project does not pin anomalyco/rune",
            "install the Rune CLI or set RUNE=<path-to-rune>",
        ),
    }
}

fn rune_version_check(path: &Path, pinned: Option<&str>, source: &str) -> Check {
    let version = command_version(&path.to_string_lossy());
    match (pinned, version) {
        (Some(rev), Some(version)) if !version_has_rev(&version, rev) => Check::flag(
            Status::Warn,
            "Host",
            "rune",
            format!("{source} rune {version} does not match pinned rev {rev}"),
            format!(
                "packaging will ignore this copy and install {rev} under target/rune-cli; \
                 or set RUNE to a matching binary"
            ),
        ),
        (_, Some(version)) => Check::ok(
            "Host",
            "rune",
            format!("{version} ({source}, {})", path.display()),
        ),
        (_, None) => Check::flag(
            Status::Warn,
            "Host",
            "rune",
            format!("`{}` did not report a version", path.display()),
            "run `rune --version` to check the installation",
        ),
    }
}

fn push_program_checks(checks: &mut Vec<Check>, scope: &'static str, programs: &[&'static str]) {
    for &program in programs {
        checks.push(program_check(scope, program, program, false));
    }
}

fn macos_host_check(scope: &'static str, command: &str) -> Check {
    Check::flag(
        Status::Missing,
        scope,
        "host OS",
        format!("{scope} packaging requires a macOS host"),
        format!("run `cargo rune-pkg {command}` on macOS, or build on a macOS CI runner"),
    )
}

fn optional_tool_check(
    scope: &'static str,
    item: &'static str,
    program: &str,
    missing_detail: &'static str,
    hint: &'static str,
) -> Check {
    if in_path(program) {
        Check::ok(scope, item, "found on PATH")
    } else {
        Check::flag(Status::Warn, scope, item, missing_detail, hint)
    }
}

fn mac_checks(checks: &mut Vec<Check>) {
    if !cfg!(target_os = "macos") {
        checks.push(macos_host_check("macOS", "mac"));
        return;
    }
    push_program_checks(checks, "macOS", &["xcodebuild", "codesign", "ditto"]);
    checks.push(optional_tool_check(
        "macOS",
        "hdiutil",
        "hdiutil",
        "not found; `.app` builds still work but `--dmg` does not",
        "install the Xcode Command Line Tools: xcode-select --install",
    ));
}

fn windows_checks(checks: &mut Vec<Check>) {
    if cfg!(windows) {
        if !in_path("link.exe") && !in_path("link") {
            checks.push(Check::flag(
                Status::Missing,
                "Windows",
                "MSVC linker",
                "link.exe is not on PATH",
                "install Visual Studio Build Tools with the MSVC and Windows SDK components",
            ));
        } else {
            checks.push(Check::ok("Windows", "MSVC linker", "found on PATH"));
        }
        return;
    }
    checks.push(program_check("Windows", "cargo-xwin", "cargo-xwin", false));
    checks.push(target_check("Windows", WINDOWS_TARGET));
    if llvm_ar_to_export().is_none() {
        checks.push(Check::flag(
            Status::Missing,
            "Windows",
            "llvm-ar",
            "the cc builds of C dependencies such as ring need it to archive COFF objects",
            "export AR_x86_64_pc_windows_msvc, or install llvm-ar (bundled with the rustup toolchain)",
        ));
    } else {
        checks.push(Check::ok("Windows", "llvm-ar", "found (env/PATH/rustup)"));
    }
    checks.push(Check::flag(
        Status::Warn,
        "Windows",
        "Windows SDK",
        "cargo-xwin downloads the CRT and Windows SDK on first use",
        "the first cross-build needs network access; later builds reuse the cache",
    ));
}

fn linux_checks(checks: &mut Vec<Check>) {
    if cfg!(target_os = "linux") {
        checks.push(program_check("Linux", "dpkg-deb", "dpkg-deb", false));
        return;
    }
    match zig_path() {
        Some(path) => checks.push(Check::ok("Linux", "zig", path.display().to_string())),
        None => checks.push(Check::flag(
            Status::Missing,
            "Linux",
            "zig",
            "zig was not found on PATH, in ZIG, or via `python -m ziglang`",
            "install zig, or `pip install ziglang` (rune-pkg discovers its bundled compiler)",
        )),
    }
    checks.push(program_check(
        "Linux",
        "cargo-zigbuild",
        "cargo-zigbuild",
        false,
    ));
    checks.push(target_check("Linux", linux_triple_for(env::consts::ARCH)));
}

fn android_checks(cfg: &Config, checks: &mut Vec<Check>) {
    checks.push(java_check());
    checks.push(kotlinc_check());
    checks.push(android_env_check(
        "Android",
        "Android SDK",
        &["ANDROID_HOME", "ANDROID_SDK_ROOT"],
        "set ANDROID_HOME to the Android SDK directory",
    ));
    checks.push(android_ndk_check());
    // One rustup target per configured ABI: a release multi-ABI package compiles them one
    // by one and a missing target only reports E0463 at the end (after tens of minutes of
    // wasted compilation), so doctor lists it here up front.
    for abi in &cfg.android.abis {
        if let Some(target) = android_target(abi) {
            checks.push(target_check("Android", target));
        }
    }
}

fn android_ndk_check() -> Check {
    if let Some(path) = android_ndk_path() {
        return Check::ok("Android", "Android NDK", path.display().to_string());
    }
    Check::flag(
        Status::Missing,
        "Android",
        "Android NDK",
        "ANDROID_NDK_HOME / ANDROID_NDK_ROOT is not set",
        "set ANDROID_NDK_HOME to the Android NDK directory",
    )
}

/// The NDK root `rune android build` will use, discovered like the build itself: the
/// exported variables first, then the newest version under `<sdk>/ndk`.
fn android_ndk_path() -> Option<PathBuf> {
    for name in [
        "ANDROID_NDK_LATEST_HOME",
        "ANDROID_NDK_HOME",
        "NDK_HOME",
        "ANDROID_NDK_ROOT",
    ] {
        if let Some(value) = env::var_os(name) {
            let path = PathBuf::from(value);
            if path.is_dir() {
                return Some(path);
            }
        }
    }
    for name in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(value) = env::var_os(name)
            && let Some(ndk) = newest_version_dir(&PathBuf::from(value).join("ndk"))
        {
            return Some(ndk);
        }
    }
    None
}

fn java_check() -> Check {
    if let Some(home) = env::var_os("JAVA_HOME") {
        // Windows JDKs ship `java.exe`; a bare `java` check would report a working JDK as missing.
        let bin = PathBuf::from(home).join("bin");
        for name in ["java", "java.exe"] {
            let java = bin.join(name);
            if java.is_file() {
                return Check::ok("Android", "java", format!("JAVA_HOME={}", java.display()));
            }
        }
    }
    if in_path("java") {
        return Check::ok("Android", "java", "found on PATH");
    }
    Check::flag(
        Status::Missing,
        "Android",
        "java",
        "java was not found",
        "install a JDK 17 or newer and set JAVA_HOME",
    )
}

fn kotlinc_check() -> Check {
    if let Some(home) = env::var_os("KOTLIN_HOME") {
        let kotlinc = PathBuf::from(home).join("bin/kotlinc");
        if kotlinc.is_file() {
            return Check::ok(
                "Android",
                "kotlinc",
                format!("KOTLIN_HOME={}", kotlinc.display()),
            );
        }
    }
    if in_path("kotlinc") {
        return Check::ok("Android", "kotlinc", "found on PATH");
    }
    let candidates = [
        PathBuf::from(
            "/Applications/Android Studio.app/Contents/plugins/Kotlin/kotlinc/bin/kotlinc",
        ),
        home_dir()
            .unwrap_or_default()
            .join("Applications/Android Studio.app/Contents/plugins/Kotlin/kotlinc/bin/kotlinc"),
    ];
    for studio in candidates {
        if studio.is_file() {
            return Check::ok(
                "Android",
                "kotlinc",
                format!("bundled with Android Studio: {}", studio.display()),
            );
        }
    }
    Check::flag(
        Status::Missing,
        "Android",
        "kotlinc",
        "kotlinc was not found",
        "install Android Studio, or set KOTLIN_HOME to a Kotlin compiler installation",
    )
}

fn android_env_check(scope: &'static str, item: &'static str, names: &[&str], hint: &str) -> Check {
    for name in names {
        if let Some(value) = env::var_os(name) {
            let path = PathBuf::from(value);
            if path.is_dir() {
                return Check::ok(scope, item, format!("{name}={}", path.display()));
            }
            return Check::flag(
                Status::Missing,
                scope,
                item,
                format!("{name} points to a missing directory: {}", path.display()),
                hint,
            );
        }
    }
    Check::flag(
        Status::Missing,
        scope,
        item,
        format!("{} is not set", names.join(" or ")),
        hint,
    )
}

fn ios_checks(checks: &mut Vec<Check>) {
    if !cfg!(target_os = "macos") {
        checks.push(macos_host_check("iOS", "ios"));
        return;
    }
    checks.push(program_check("iOS", "ditto", "ditto", false));
    checks.push(target_check("iOS", IOS_DEVICE_TARGET));
    checks.push(target_check("iOS", IOS_SIM_TARGET));
    checks.push(optional_tool_check(
        "iOS",
        "xcodebuild",
        "xcodebuild",
        "not found; a plain `lib/<sdk>/` directory is produced instead of an xcframework",
        "install Xcode and the Command Line Tools for a real xcframework",
    ));
}

fn wasm_checks(root: &Path, checks: &mut Vec<Check>) {
    checks.push(target_check("Web", WASM_TARGET));
    checks.push(optional_tool_check(
        "Web",
        "wasm-opt",
        "wasm-opt",
        "not found; `wasm` builds still work but `<lib>_bg.wasm` is not optimized",
        "install binaryen (brew install binaryen) to shrink the web package",
    ));
    let expected = wasm_bindgen_version(root).ok();
    if !in_path("wasm-bindgen") {
        let hint = expected.as_deref().map_or_else(
            || "cargo install wasm-bindgen-cli --locked".to_string(),
            |version| {
                format!(
                    "cargo install wasm-bindgen-cli --version {version} --locked \
                     (must match Cargo.lock)"
                )
            },
        );
        checks.push(Check::flag(
            Status::Missing,
            "Web",
            "wasm-bindgen",
            "wasm-bindgen was not found",
            hint,
        ));
        return;
    }
    match (expected, command_version("wasm-bindgen")) {
        (Some(expected), Some(actual)) if !wasm_version_matches(&expected, &actual) => {
            checks.push(Check::flag(
                Status::Missing,
                "Web",
                "wasm-bindgen",
                format!("version mismatch: expected {expected}, found {actual}"),
                format!("cargo install wasm-bindgen-cli --version {expected} --locked"),
            ));
        }
        (Some(expected), Some(actual)) => checks.push(Check::ok(
            "Web",
            "wasm-bindgen",
            format!("{actual} matches Cargo.lock ({expected})"),
        )),
        (Some(expected), None) => checks.push(Check::flag(
            Status::Warn,
            "Web",
            "wasm-bindgen",
            "found on PATH but did not report a version",
            format!("verify it matches Cargo.lock ({expected})"),
        )),
        (None, _) => checks.push(Check::flag(
            Status::Warn,
            "Web",
            "wasm-bindgen",
            "Cargo.lock has no wasm-bindgen entry",
            "add the wasm-bindgen dependency before building the web package",
        )),
    }
}

/// `wasm-bindgen --version` prints a name and the version; only the last token is the
/// version, and a plain `contains` would accept `0.2.10` inside `0.2.100`.
pub(crate) fn wasm_version_matches(expected: &str, actual: &str) -> bool {
    actual.split_whitespace().last() == Some(expected)
}

fn target_check(scope: &'static str, target: &str) -> Check {
    match installed_rustup_targets() {
        Ok(targets) if targets.iter().any(|installed| installed == target) => {
            Check::ok(scope, target, "rustup target is installed")
        }
        Ok(_) => Check::flag(
            Status::Missing,
            scope,
            target,
            "rustup target is not installed",
            format!("rustup target add {target}"),
        ),
        Err(why) => Check::flag(
            Status::Missing,
            scope,
            target,
            format!("cannot read installed rustup targets: {why}"),
            "install rustup and retry",
        ),
    }
}

fn command_version(program: &str) -> Option<String> {
    let output = Command::new(program).arg("--version").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .next()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
}
