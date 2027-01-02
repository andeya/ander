//! Project configuration: parse `Cargo.toml` / `rune.toml`, validate
//! `[rune-pkg.*]`, and produce a single configuration model.
//!
//! The configuration has three layers, each with a fixed reader:
//! - `[bundle]` / `[android]`: fields of the official Rune CLI; this tool reads
//!   only the few items it must align with;
//! - `[rune-pkg]`: orchestration (platform order);
//! - `[rune-pkg.<area>]`: project glue (templates, icons, verification).
//!
//! Any `[rune-pkg*]` key not listed here fails at load time, so a misspelled
//! key never silently falls back to a default.

use std::fs;
use std::path::{Path, PathBuf};

use crate::init::first_bin_name;
use crate::platform::Platform;

pub(crate) fn read_text(root: &Path, file: &str) -> Result<String, String> {
    fs::read_to_string(root.join(file)).map_err(|e| format!("{file}: {e}"))
}

pub(crate) fn cargo_version(root: &Path) -> Result<String, String> {
    let text = read_text(root, "Cargo.toml")?;
    package_key(&text, "version")
        .ok_or_else(|| "Cargo.toml: no `version` in the [package] table".to_string())
}

/// The string value of a TOML table; the table name and `key` must both match exactly.
pub(crate) fn package_key(text: &str, key: &str) -> Option<String> {
    table_key(text, "package", key)
}

/// All project configuration needed for one run.
pub(crate) struct Config {
    pub(crate) package: String,
    pub(crate) name: String,
    pub(crate) bin: String,
    /// `[bundle] id` (reverse-DNS); empty when rune.toml has none.
    pub(crate) bundle_id: String,
    /// Library name: `[lib] name`, used to name wasm and iOS static libraries.
    pub(crate) lib: String,
    /// Artifact root directory (from `[bundle] out_dir`, default `dist`); each
    /// platform lives in a fixed subdirectory of it.
    pub(crate) out_dir: String,
    /// `[bundle] min_macos`; when set, exported as `MACOSX_DEPLOYMENT_TARGET`
    /// for packaging so the binary matches the plist's minimum system version.
    pub(crate) min_macos: String,
    pub(crate) version: String,
    pub(crate) ios: IosConfig,
    pub(crate) web: WebConfig,
    pub(crate) icons: IconConfig,
    pub(crate) windows: WindowsConfig,
    pub(crate) android: AndroidConfig,
    pub(crate) linux: LinuxConfig,
    pub(crate) verify: VerifyConfig,
    pub(crate) dev: DevConfig,
    /// The platforms, in order, for `cargo rune-pkg all`.
    pub(crate) all: Vec<String>,
}

pub(crate) struct IosConfig {
    pub(crate) template: String,
    pub(crate) min: String,
}

pub(crate) struct WebConfig {
    pub(crate) template: String,
    pub(crate) fonts: String,
    /// Extra files or directories copied next to `index.html` (manifest, service
    /// worker, icons). Relative to the project root; a directory keeps its name.
    pub(crate) assets: Vec<String>,
}

pub(crate) struct IconConfig {
    pub(crate) source: String,
    pub(crate) mac: String,
    pub(crate) android: String,
    pub(crate) ios: String,
    pub(crate) runtime: String,
}

#[derive(Default)]
pub(crate) struct WindowsConfig {
    /// Empty means use the `packaging/windows/<bin>.ico` convention.
    pub(crate) icon: String,
    /// Empty means use the `packaging/windows/<bin>.manifest` convention;
    /// validation is skipped when the file does not exist.
    pub(crate) manifest: String,
}

pub(crate) struct AndroidConfig {
    /// Extra Kotlin sources passed to `rune android build --source` (relative to the project root).
    pub(crate) sources: Vec<String>,
    /// `[android] manifest` (upstream's field); empty means upstream's default,
    /// `<crate>/AndroidManifest.xml`.
    pub(crate) manifest: String,
    /// `[android] abis`: more than one entry runs one build per ABI so each gets
    /// its own bindgen target environment.
    pub(crate) abis: Vec<String>,
    /// Release-build `--strip` value (`none`/`debuginfo`/`symbols`); empty adds
    /// nothing and leaves Rune's default.
    pub(crate) strip: String,
    /// Release-build `--compress-native-libs`; off by default.
    pub(crate) compress_native_libs: bool,
    /// `[android] min_sdk`: the clang target API level used for bindgen; also read
    /// by upstream `rune android build`. `None` falls back to the manifest.
    pub(crate) min_sdk: Option<u32>,
    /// `[rune-pkg.android] dex`: prebuilt `.dex` files (relative to the project root)
    /// added to every APK as `classes2.dex`, `classes3.dex`, … after Rune's own
    /// `classes.dex`. `rune android build` only compiles Kotlin/Java, so this is the
    /// only way a prebuilt dex reaches the app class loader.
    pub(crate) dex: Vec<String>,
}

pub(crate) struct LinuxConfig {
    /// Empty means use `[bundle].id`; set a two-segment ID when `WSLg` truncates dotted
    /// `.desktop` names to their last segment.
    pub(crate) id: String,
    pub(crate) category: String,
}

pub(crate) struct VerifyConfig {
    pub(crate) scenes: Vec<String>,
    pub(crate) size: String,
    /// Directory holding `<scene>.png`; empty disables the pixel check.
    pub(crate) golden: String,
}

/// Defaults for the local debug commands (`dev`, `ios run`, `android run`).
pub(crate) struct DevConfig {
    /// Simulator name or udid for `ios run`; empty means the booted simulator, else the
    /// first iPhone.
    pub(crate) sim: String,
    /// AVD that `android run` boots when no device is online; empty means it stops and
    /// asks for `--avd` instead of guessing.
    pub(crate) avd: String,
    /// Loopback port for the mobile inspect tunnel (`--inspect`).
    pub(crate) inspect_port: u16,
}

pub(crate) const DEFAULT_INSPECT_PORT: u16 = 9229;

impl Config {
    fn load(
        rune: &str,
        package: String,
        version: String,
        lib: String,
        bin: String,
        inspect_port: u16,
        min_sdk: Option<u32>,
    ) -> Self {
        let windows = WindowsConfig::default();
        let bundle_id = table_key(rune, "bundle", "id").unwrap_or_default();
        Self {
            name: table_key(rune, "bundle", "name").unwrap_or_else(|| package.clone()),
            bin,
            bundle_id: bundle_id.clone(),
            out_dir: table_key(rune, "bundle", "out_dir").unwrap_or_else(|| "dist".to_string()),
            min_macos: table_key(rune, "bundle", "min_macos").unwrap_or_default(),
            package,
            lib,
            version,
            ios: IosConfig {
                template: text_or(rune, "rune-pkg.ios", "template", "packaging/ios"),
                min: text_or(rune, "rune-pkg.ios", "min", "16.0"),
            },
            web: WebConfig {
                template: text_or(rune, "rune-pkg.web", "template", "packaging/web/index.html"),
                fonts: text_or(rune, "rune-pkg.web", "fonts", "packaging/web/fonts"),
                assets: table_array(rune, "rune-pkg.web", "assets").unwrap_or_default(),
            },
            icons: IconConfig {
                source: text_or(rune, "rune-pkg.icons", "source", "assets/icon-1024.png"),
                mac: text_or(
                    rune,
                    "rune-pkg.icons",
                    "mac",
                    "packaging/macos/AppIcon.icns",
                ),
                android: text_or(rune, "rune-pkg.icons", "android", "packaging/android/res"),
                ios: text_or(
                    rune,
                    "rune-pkg.icons",
                    "ios",
                    "packaging/ios/AppIcon.appiconset",
                ),
                runtime: text_or(rune, "rune-pkg.icons", "runtime", "assets/icon-256.png"),
            },
            windows: WindowsConfig {
                icon: text_or(rune, "rune-pkg.windows", "icon", &windows.icon),
                manifest: text_or(rune, "rune-pkg.windows", "manifest", &windows.manifest),
            },
            android: AndroidConfig {
                sources: table_array(rune, "rune-pkg.android", "sources").unwrap_or_default(),
                // The upstream table, not `[rune-pkg.android]`: `--inspect` must patch the
                // same manifest `rune android build` would read.
                manifest: table_key(rune, "android", "manifest").unwrap_or_default(),
                abis: table_array(rune, "android", "abis").unwrap_or_default(),
                strip: table_key(rune, "rune-pkg.android", "strip").unwrap_or_default(),
                compress_native_libs: table_bool(rune, "rune-pkg.android", "compress_native_libs")
                    .ok()
                    .flatten()
                    .unwrap_or(false),
                min_sdk,
                dex: table_array(rune, "rune-pkg.android", "dex").unwrap_or_default(),
            },
            linux: LinuxConfig {
                id: text_or(
                    rune,
                    "rune-pkg.linux",
                    "id",
                    linux_id_from_bundle(&bundle_id),
                ),
                category: text_or(rune, "rune-pkg.linux", "category", "Utility"),
            },
            verify: VerifyConfig {
                scenes: table_array(rune, "rune-pkg.verify", "scenes").unwrap_or_default(),
                size: text_or(rune, "rune-pkg.verify", "size", "1120x736"),
                golden: text_or(rune, "rune-pkg.verify", "golden", ""),
            },
            dev: DevConfig {
                sim: text_or(rune, "rune-pkg.dev", "sim", ""),
                avd: text_or(rune, "rune-pkg.dev", "avd", ""),
                inspect_port,
            },
            all: table_array(rune, "rune-pkg", "all").unwrap_or_else(|| {
                vec![
                    "mac".into(),
                    "windows".into(),
                    "android".into(),
                    "ios".into(),
                ]
            }),
        }
    }
}

/// Upstream's Cargo-level Android table, lower precedence than `rune.toml`'s `[android]`.
const CARGO_ANDROID_METADATA: &str = "package.metadata.rune.android";

pub(crate) fn load_config(root: &Path) -> Result<Config, String> {
    let cargo =
        fs::read_to_string(root.join("Cargo.toml")).map_err(|e| format!("Cargo.toml: {e}"))?;
    let package = package_key(&cargo, "name")
        .ok_or_else(|| "Cargo.toml: no `name` in the [package] table".to_string())?;
    let version = package_key(&cargo, "version")
        .ok_or_else(|| "Cargo.toml: no `version` in the [package] table".to_string())?;
    let rune = match fs::read_to_string(root.join("rune.toml")) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(format!("rune.toml: {err}")),
    };
    validate_rune_pkg(&rune)?;
    let lib = table_key(&cargo, "lib", "name").unwrap_or_else(|| package.replace('-', "_"));
    let bin = table_key(&rune, "bundle", "bin")
        .unwrap_or_else(|| first_bin_name(&cargo).unwrap_or_else(|| package.clone()));
    // Validation already rejected a bad value; an absent key keeps the default.
    let inspect_port = table_port(&rune, "rune-pkg.dev", "inspect_port")
        .map_err(|err| format!("rune.toml: {err}"))?
        .unwrap_or(DEFAULT_INSPECT_PORT);
    let min_sdk = table_positive_u32(&rune, "android", "min_sdk")
        .map_err(|err| format!("rune.toml: {err}"))?;
    let mut cfg = Config::load(&rune, package, version, lib, bin, inspect_port, min_sdk);
    // `rune android build` itself merges `[package.metadata.rune.android]` under
    // `rune.toml`'s `[android]`. The ABI loop and the bindgen clang target are decided
    // before that command runs, so the same merge happens here: file values in
    // `rune.toml` win, Cargo metadata fills the gaps.
    if cfg.android.manifest.is_empty() {
        cfg.android.manifest =
            table_key(&cargo, CARGO_ANDROID_METADATA, "manifest").unwrap_or_default();
    }
    if cfg.android.abis.is_empty() {
        cfg.android.abis = table_array(&cargo, CARGO_ANDROID_METADATA, "abis").unwrap_or_default();
    }
    cfg.android.min_sdk =
        cfg.android.min_sdk.or(
            table_positive_u32(&cargo, CARGO_ANDROID_METADATA, "min_sdk")
                .map_err(|err| format!("Cargo.toml: {err}"))?,
        );
    // Upstream builds each distinct ABI once; a duplicated entry must not loop twice.
    let mut abis: Vec<String> = Vec::with_capacity(cfg.android.abis.len());
    for abi in std::mem::take(&mut cfg.android.abis) {
        if !abis.contains(&abi) {
            abis.push(abi);
        }
    }
    cfg.android.abis = abis;
    Ok(cfg)
}

/// The allowed `[rune-pkg*]` tables and keys; out-of-table and unknown keys both
/// fail, so a misconfiguration never silently falls back to a default.
const SCHEMA: &[(&str, &[&str])] = &[
    ("rune-pkg", &["all"]),
    ("rune-pkg.ios", &["template", "min"]),
    ("rune-pkg.web", &["template", "fonts", "assets"]),
    (
        "rune-pkg.icons",
        &["source", "mac", "android", "ios", "runtime"],
    ),
    ("rune-pkg.windows", &["icon", "manifest"]),
    (
        "rune-pkg.android",
        &["sources", "strip", "compress_native_libs", "dex"],
    ),
    ("rune-pkg.linux", &["id", "category"]),
    ("rune-pkg.verify", &["scenes", "size", "golden"]),
    ("rune-pkg.dev", &["sim", "avd", "inspect_port"]),
];

pub(crate) fn validate_rune_pkg(text: &str) -> Result<(), String> {
    let mut section = String::new();
    let mut in_array = false;
    for (line_no, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        // Continuation lines of a multi-line array are values, not keys: a scene name
        // containing `=` must not be mistaken for an unknown configuration key.
        if in_array {
            in_array = !array_is_closed(trimmed);
            continue;
        }
        if trimmed.starts_with('[') {
            section = section_of(trimmed);
            if section.starts_with("rune-pkg") && !SCHEMA.iter().any(|(name, _)| *name == section) {
                return Err(format!(
                    "rune.toml:{}: unknown config table [{section}] (allowed: [rune-pkg], \
                     [rune-pkg.ios], [rune-pkg.web], [rune-pkg.icons], [rune-pkg.windows], \
                     [rune-pkg.android], [rune-pkg.linux], [rune-pkg.verify], [rune-pkg.dev])",
                    line_no + 1
                ));
            }
            continue;
        }
        if !section.starts_with("rune-pkg") || trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if value.trim_start().starts_with('[') && !array_is_closed(value) {
            in_array = true;
        }
        let allowed = SCHEMA
            .iter()
            .find(|(name, _)| *name == section)
            .map_or(&[][..], |(_, keys)| *keys);
        if !allowed.contains(&key) {
            let hint = match (section.as_str(), key) {
                ("rune-pkg", "ios_template" | "ios_min" | "web_template" | "web_fonts") => {
                    " (moved to [rune-pkg.ios] / [rune-pkg.web])"
                }
                (
                    "rune-pkg",
                    "icon_source" | "mac_icon" | "android_res" | "ios_iconset" | "runtime_icon",
                ) => " (moved to [rune-pkg.icons])",
                ("rune-pkg", "win_icon" | "win_manifest") => " (moved to [rune-pkg.windows])",
                ("rune-pkg", "linux_category") => " (moved to [rune-pkg.linux])",
                ("rune-pkg", "linux_icon") => " (use [bundle.linux].icons in rune.toml)",
                ("rune-pkg", "verify_scenes" | "verify_size") => " (moved to [rune-pkg.verify])",
                _ => "",
            };
            return Err(format!(
                "rune.toml:{}: [{section}] does not recognize `{key}`{hint}",
                line_no + 1
            ));
        }
    }
    // Validate platform names and snapshot size here: a typo found halfway through
    // `all` would waste the builds already run.
    if let Some(all) = table_array(text, "rune-pkg", "all") {
        for name in &all {
            if !Platform::is_known(name) {
                return Err(format!(
                    "rune.toml: `{name}` in [rune-pkg] all is not a platform (mac/windows/android/ios/linux/wasm)"
                ));
            }
        }
    }
    if let Some(size) = table_key(text, "rune-pkg.verify", "size") {
        let valid = size.split_once('x').is_some_and(|(w, h)| {
            w.parse::<u32>().is_ok_and(|n| n > 0) && h.parse::<u32>().is_ok_and(|n| n > 0)
        });
        if !valid {
            return Err(format!(
                "rune.toml: [rune-pkg.verify] size = \"{size}\" must be WIDTHxHEIGHT, e.g. 1120x736"
            ));
        }
    }
    table_port(text, "rune-pkg.dev", "inspect_port").map_err(|err| format!("rune.toml: {err}"))?;
    if let Some(strip) = table_key(text, "rune-pkg.android", "strip")
        && !matches!(strip.as_str(), "none" | "debuginfo" | "symbols")
    {
        return Err(format!(
            "rune.toml: [rune-pkg.android] strip = \"{strip}\" must be none, debuginfo, or symbols"
        ));
    }
    table_bool(text, "rune-pkg.android", "compress_native_libs")
        .map_err(|err| format!("rune.toml: {err}"))?;
    Ok(())
}

/// Raw value text of `key` in `[table]`, with a trailing comment cut; `None` when
/// the table or the key is absent. Typed parsers below reject a present but
/// malformed value, so a typo never silently falls back to the default.
fn table_raw<'a>(text: &'a str, table: &str, key: &str) -> Option<&'a str> {
    let mut section = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = section_of(trimmed);
            continue;
        }
        if section != table {
            continue;
        }
        let Some((name, value)) = trimmed.split_once('=') else {
            continue;
        };
        if name.trim() == key {
            return Some(value.split('#').next().unwrap_or_default().trim());
        }
    }
    None
}

/// A TOML boolean in `[table]`; anything else is an error naming the key, so a
/// typo cannot silently turn a packaging flag off.
pub(crate) fn table_bool(text: &str, table: &str, key: &str) -> Result<Option<bool>, String> {
    let Some(raw) = table_raw(text, table, key) else {
        return Ok(None);
    };
    match raw {
        "true" => Ok(Some(true)),
        "false" => Ok(Some(false)),
        other => Err(format!(
            "[{table}] {key} must be true or false, got `{other}`"
        )),
    }
}

/// A bare integer 1..=65535 in `[table]`; a wrong type is an error rather than a
/// silent fallback to the default, so a typo cannot move the inspect tunnel.
pub(crate) fn table_port(text: &str, table: &str, key: &str) -> Result<Option<u16>, String> {
    let Some(raw) = table_raw(text, table, key) else {
        return Ok(None);
    };
    match raw.parse::<u16>().ok().filter(|port| *port > 0) {
        Some(port) => Ok(Some(port)),
        None => Err(format!(
            "[{table}] {key} must be an integer 1..=65535, got `{raw}`"
        )),
    }
}

/// A bare positive integer in `[table]`; a wrong type is an error rather than a
/// silent fallback to the default, so a typo cannot pick a wrong clang API level.
pub(crate) fn table_positive_u32(
    text: &str,
    table: &str,
    key: &str,
) -> Result<Option<u32>, String> {
    let Some(raw) = table_raw(text, table, key) else {
        return Ok(None);
    };
    match raw.parse::<u32>().ok().filter(|value| *value > 0) {
        Some(value) => Ok(Some(value)),
        None => Err(format!(
            "[{table}] {key} must be a positive integer, got `{raw}`"
        )),
    }
}

/// `[table]` / `[[array-of-tables]]`, with an optional trailing comment, -> `table`.
/// A quoted key is normalized to its bare spelling, and `]` inside quotes is data.
pub(crate) fn section_of(line: &str) -> String {
    let rest = line.trim();
    let rest = rest
        .strip_prefix("[[")
        .or_else(|| rest.strip_prefix('['))
        .unwrap_or(rest);
    // A quoted table key is the same table as its bare spelling. Find the
    // closing bracket outside a quoted key, then normalize the spelling.
    let mut quote = None;
    let mut escaped = false;
    for (at, ch) in rest.char_indices() {
        if let Some(active) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' && active == '"' {
                escaped = true;
            } else if ch == active {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            ']' => return rest[..at].replace(['"', '\''], ""),
            _ => {}
        }
    }
    rest.replace(['"', '\''], "")
}

/// A real table header: `[table]` / `[[array]]` followed by nothing but a comment.
///
/// `section_of` alone cannot tell a header from a continuation line such as `["a"],`
/// inside a multi-line array value, so writers that insert keys must use this check
/// before ending the current table.
pub(crate) fn table_header(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let rest = trimmed
        .strip_prefix("[[")
        .or_else(|| trimmed.strip_prefix('['))?;
    let mut quote = None;
    let mut escaped = false;
    for (at, ch) in rest.char_indices() {
        if let Some(active) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' && active == '"' {
                escaped = true;
            } else if ch == active {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            ']' => {
                // Drop the second bracket of `[[...]]`, then only a comment may follow.
                let tail = rest[at + 1..].strip_prefix(']').unwrap_or(&rest[at + 1..]);
                let tail = tail.trim();
                return (tail.is_empty() || tail.starts_with('#')).then(|| section_of(trimmed));
            }
            _ => {}
        }
    }
    None
}

/// Linux app id when `[rune-pkg.linux].id` is omitted.
///
/// `WSLg` truncates dotted `.desktop` names to their last segment, so drop the last segment
/// (`dev.ander.app` → `dev.ander`) to keep a distinct two-segment id that still matches after
/// truncation. A two-segment bundle id has no parent to drop, so it stays as-is.
pub(crate) fn linux_id_from_bundle(bundle_id: &str) -> &str {
    match bundle_id.rsplit_once('.') {
        Some((parent, _)) if parent.contains('.') => parent,
        _ => bundle_id,
    }
}

fn text_or(rune: &str, table: &str, key: &str, default: &str) -> String {
    table_key(rune, table, key).unwrap_or_else(|| default.to_string())
}

/// The string value in a `[table]` section; only `key = "value"` (or a literal
/// `'value'`) is recognized, comments and other types are not guessed at.
///
/// A malformed first occurrence of `key` is skipped rather than aborting the scan:
/// a later valid duplicate still resolves, and the caller keeps its default when
/// no valid value exists.
pub(crate) fn table_key(text: &str, table: &str, key: &str) -> Option<String> {
    let mut section = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = section_of(trimmed);
            continue;
        }
        if section != table {
            continue;
        }
        let Some((name, value)) = trimmed.split_once('=') else {
            continue;
        };
        if name.trim() != key {
            continue;
        }
        if let Some(value) = parse_toml_string(value) {
            return Some(value);
        }
    }
    None
}

/// The string array in a `[table]`, single-line or multi-line. TOML allows a
/// trailing comma; it is accepted here.
pub(crate) fn table_array(text: &str, table: &str, key: &str) -> Option<Vec<String>> {
    let mut section = String::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = section_of(trimmed);
            continue;
        }
        if section != table {
            continue;
        }
        let Some((name, value)) = trimmed.split_once('=') else {
            continue;
        };
        if name.trim() != key {
            // Skip the body of another multi-line array instead of treating its closing
            // `]` line as a new table header.
            if value.trim_start().starts_with('[') && !array_is_closed(value) {
                let mut raw = value.trim().to_string();
                while !array_is_closed(&raw) {
                    raw.push('\n');
                    raw.push_str(lines.next()?.trim());
                }
            }
            continue;
        }
        let mut raw = value.trim().to_string();
        while !array_is_closed(&raw) {
            raw.push('\n');
            raw.push_str(lines.next()?.trim());
        }
        return array_body(&raw).map(parse_array_items);
    }
    None
}

/// Whether the first `[` of `text` has a matching `]`, ignoring brackets inside
/// quoted strings and text after an unquoted `#`.
fn array_is_closed(text: &str) -> bool {
    array_end(text).is_some()
}

/// Byte index of the `]` that closes the first `[`, ignoring quoted strings and
/// comments.
fn array_end(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    let mut comment = false;
    for (at, ch) in text.char_indices() {
        if comment {
            comment = ch != '\n';
            continue;
        }
        if let Some(end) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' && end == '"' {
                escaped = true;
            } else if ch == end {
                quote = None;
            }
            continue;
        }
        match ch {
            '#' => comment = true,
            '"' | '\'' => quote = Some(ch),
            '[' => depth = depth.saturating_add(1),
            ']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

fn array_body(text: &str) -> Option<&str> {
    let open = text.find('[')?;
    let close = open + array_end(&text[open..])?;
    Some(&text[open + 1..close])
}

/// Parse the elements of a TOML array body. Strings may be basic (`"..."`) or
/// literal (`'...'`), may contain commas and `#`, and may use the usual TOML
/// escapes; bare tokens are accepted for compatibility with older configs.
fn parse_array_items(body: &str) -> Vec<String> {
    let chars: Vec<char> = body.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            ch if ch.is_whitespace() || ch == ',' => i += 1,
            '#' => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '"' | '\'' => {
                if let Some((value, next)) = parse_quoted(&chars, i) {
                    out.push(value);
                    i = next;
                } else {
                    break;
                }
            }
            _ => {
                let start = i;
                while i < chars.len() && chars[i] != ',' && chars[i] != '#' {
                    i += 1;
                }
                let value: String = chars[start..i].iter().collect();
                let value = value.trim();
                if !value.is_empty() {
                    out.push(value.to_string());
                }
            }
        }
    }
    out
}

/// Parse a TOML string starting at `start`; return its decoded value and the index
/// just after the closing quote. An unterminated string yields `None`.
fn parse_quoted(chars: &[char], start: usize) -> Option<(String, usize)> {
    let quote = *chars.get(start)?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let mut value = String::new();
    let mut i = start + 1;
    while i < chars.len() {
        let ch = chars[i];
        if ch == quote {
            return Some((value, i + 1));
        }
        if quote == '"' && ch == '\\' {
            i += 1;
            let escaped = *chars.get(i)?;
            match escaped {
                '"' => value.push('"'),
                '\\' => value.push('\\'),
                'b' => value.push('\u{0008}'),
                'f' => value.push('\u{000c}'),
                'n' => value.push('\n'),
                'r' => value.push('\r'),
                't' => value.push('\t'),
                'u' | 'U' => {
                    let width = if escaped == 'u' { 4 } else { 8 };
                    let hex: String = chars.get(i + 1..i + 1 + width)?.iter().collect();
                    let code = u32::from_str_radix(&hex, 16).ok()?;
                    value.push(char::from_u32(code)?);
                    i += width;
                }
                other => value.push(other),
            }
        } else {
            value.push(ch);
        }
        i += 1;
    }
    None
}

/// Decode one TOML string value; leading whitespace is allowed, trailing text is
/// ignored so `key = "value" # comment` works.
pub(crate) fn parse_toml_string(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let start = chars.iter().take_while(|ch| ch.is_whitespace()).count();
    parse_quoted(&chars, start).map(|(value, _)| value)
}

/// Project root: the parent of an explicit manifest, or the first Cargo.toml found
/// upward from `start`.
pub(crate) fn discover_root(start: &Path, manifest: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(manifest) = manifest {
        let path = if manifest.is_absolute() {
            manifest.to_path_buf()
        } else {
            start.join(manifest)
        };
        if !path.is_file() {
            return Err(format!("not found: {}", path.display()));
        }
        return path
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| format!("{} has no parent directory", path.display()));
    }
    let mut dir = start.to_path_buf();
    loop {
        if dir.join("Cargo.toml").is_file() {
            return Ok(dir);
        }
        if !dir.pop() {
            return Err(format!(
                "{} and its parent directories contain no Cargo.toml (pass --manifest-path)",
                start.display()
            ));
        }
    }
}
