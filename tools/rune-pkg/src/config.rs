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
    /// Library name: `[lib] name`, used to name wasm and iOS static libraries.
    pub(crate) lib: String,
    /// Artifact root directory (from `[bundle] out_dir`, default `dist`); each
    /// platform lives in a fixed subdirectory of it.
    pub(crate) out_dir: String,
    pub(crate) version: String,
    pub(crate) ios: IosConfig,
    pub(crate) web: WebConfig,
    pub(crate) icons: IconConfig,
    pub(crate) windows: WindowsConfig,
    pub(crate) linux: LinuxConfig,
    pub(crate) verify: VerifyConfig,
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

pub(crate) struct LinuxConfig {
    pub(crate) icon: String,
    pub(crate) category: String,
}

pub(crate) struct VerifyConfig {
    pub(crate) scenes: Vec<String>,
    pub(crate) size: String,
}

impl Config {
    fn load(rune: &str, package: String, version: String, lib: String) -> Self {
        let windows = WindowsConfig::default();
        Self {
            name: table_key(rune, "bundle", "name").unwrap_or_else(|| package.clone()),
            bin: table_key(rune, "bundle", "bin").unwrap_or_else(|| package.clone()),
            out_dir: table_key(rune, "bundle", "out_dir").unwrap_or_else(|| "dist".to_string()),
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
            linux: LinuxConfig {
                icon: text_or(rune, "rune-pkg.linux", "icon", "assets/icon.svg"),
                category: text_or(rune, "rune-pkg.linux", "category", "Utility"),
            },
            verify: VerifyConfig {
                scenes: table_array(rune, "rune-pkg.verify", "scenes").unwrap_or_default(),
                size: text_or(rune, "rune-pkg.verify", "size", "1120x736"),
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
    let lib = table_key(&cargo, "lib", "name").unwrap_or(package.clone());
    Ok(Config::load(&rune, package, version, lib))
}

/// The allowed `[rune-pkg*]` tables and keys; out-of-table and unknown keys both
/// fail, so a misconfiguration never silently falls back to a default.
const SCHEMA: &[(&str, &[&str])] = &[
    ("rune-pkg", &["all"]),
    ("rune-pkg.ios", &["template", "min"]),
    ("rune-pkg.web", &["template", "fonts"]),
    (
        "rune-pkg.icons",
        &["source", "mac", "android", "ios", "runtime"],
    ),
    ("rune-pkg.windows", &["icon", "manifest"]),
    ("rune-pkg.linux", &["icon", "category"]),
    ("rune-pkg.verify", &["scenes", "size"]),
];

pub(crate) fn validate_rune_pkg(text: &str) -> Result<(), String> {
    let mut section = "";
    for (line_no, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = section_of(trimmed);
            if section.starts_with("rune-pkg") && !SCHEMA.iter().any(|(name, _)| *name == section) {
                return Err(format!(
                    "rune.toml:{}: unknown config table [{section}] (allowed: [rune-pkg], \
                     [rune-pkg.ios], [rune-pkg.web], [rune-pkg.icons], [rune-pkg.windows], \
                     [rune-pkg.linux], [rune-pkg.verify])",
                    line_no + 1
                ));
            }
            continue;
        }
        if !section.starts_with("rune-pkg") || trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, _)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let allowed = SCHEMA
            .iter()
            .find(|(name, _)| *name == section)
            .map(|(_, keys)| *keys)
            .unwrap_or(&[]);
        if !allowed.contains(&key) {
            let hint = match (section, key) {
                ("rune-pkg", "ios_template" | "ios_min" | "web_template" | "web_fonts") => {
                    " (moved to [rune-pkg.ios] / [rune-pkg.web])"
                }
                (
                    "rune-pkg",
                    "icon_source" | "mac_icon" | "android_res" | "ios_iconset" | "runtime_icon",
                ) => " (moved to [rune-pkg.icons])",
                ("rune-pkg", "win_icon" | "win_manifest") => " (moved to [rune-pkg.windows])",
                ("rune-pkg", "linux_icon" | "linux_category") => " (moved to [rune-pkg.linux])",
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
    Ok(())
}

/// `[table] # comment` -> `table`; take only the first `]`, leaving the rest to
/// TOML comments.
pub(crate) fn section_of(line: &str) -> &str {
    let rest = line.trim().strip_prefix('[').unwrap_or(line.trim());
    rest.split(']').next().unwrap_or(rest)
}

fn text_or(rune: &str, table: &str, key: &str, default: &str) -> String {
    table_key(rune, table, key).unwrap_or_else(|| default.to_string())
}

/// The string value in a `[table]` section; only `key = "value"` is recognized,
/// comments and other types are not guessed at.
pub(crate) fn table_key(text: &str, table: &str, key: &str) -> Option<String> {
    let mut section = "";
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = section_of(trimmed);
            continue;
        }
        if section != table {
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        if name.trim() != key {
            continue;
        }
        return value
            .trim()
            .strip_prefix('"')?
            .split('"')
            .next()
            .map(str::to_owned);
    }
    None
}

/// The string array in a `[table]`, single-line or multi-line. TOML allows a
/// trailing comma; it is accepted here.
pub(crate) fn table_array(text: &str, table: &str, key: &str) -> Option<Vec<String>> {
    let mut section = "";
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
            if value.trim().starts_with('[') && !value.contains(']') {
                while !lines.next()?.contains(']') {}
            }
            continue;
        }
        let mut raw = value.trim().to_string();
        while !raw.contains(']') {
            raw.push('\n');
            raw.push_str(lines.next()?.trim());
        }
        let body = raw.strip_prefix('[')?;
        let body = &body[..body.find(']')?];
        let mut out = Vec::new();
        for item in body.split(',') {
            let item = item.split('#').next()?.trim().trim_matches(['"', '\'']);
            if !item.is_empty() {
                out.push(item.to_string());
            }
        }
        return Some(out);
    }
    None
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
