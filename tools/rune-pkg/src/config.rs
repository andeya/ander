//! 项目配置：解析 `Cargo.toml` / `rune.toml`，校验 `[rune-pkg.*]`，给出唯一配置模型。
//!
//! 配置分为三层，读取者也固定：
//! - `[bundle]` / `[android]`：Rune 官方 CLI 的字段，本工具只读少数需要对齐的项；
//! - `[rune-pkg]`：编排（平台顺序）；
//! - `[rune-pkg.<area>]`：项目 glue（模板、图标、验证）。
//!
//! 未列出的 `[rune-pkg*]` 键会在加载时报错，避免拼错键后静默用默认值。

use std::fs;
use std::path::{Path, PathBuf};

use crate::platform::Platform;

pub(crate) fn read_text(root: &Path, file: &str) -> Result<String, String> {
    fs::read_to_string(root.join(file)).map_err(|e| format!("{file}: {e}"))
}

pub(crate) fn cargo_version(root: &Path) -> Result<String, String> {
    let text = read_text(root, "Cargo.toml")?;
    package_key(&text, "version")
        .ok_or_else(|| "Cargo.toml 的 [package] 段里没有 version".to_string())
}

/// 某个 TOML 表里的字符串值，表名与 `key` 都必须精确匹配。
pub(crate) fn package_key(text: &str, key: &str) -> Option<String> {
    table_key(text, "package", key)
}

/// 一次运行需要的全部项目配置。
pub(crate) struct Config {
    pub(crate) package: String,
    pub(crate) name: String,
    pub(crate) bin: String,
    /// 库名：`[lib] name`，wasm 与 iOS 静态库按它命名。
    pub(crate) lib: String,
    /// 产物根目录（来自 `[bundle] out_dir`，缺省 `dist`）；每个平台固定落在其子目录。
    pub(crate) out_dir: String,
    pub(crate) version: String,
    pub(crate) ios: IosConfig,
    pub(crate) web: WebConfig,
    pub(crate) icons: IconConfig,
    pub(crate) windows: WindowsConfig,
    pub(crate) linux: LinuxConfig,
    pub(crate) verify: VerifyConfig,
    /// `cargo rune-pkg all` 的平台与顺序。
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
    /// 空表示按 `packaging/windows/<bin>.ico` 约定。
    pub(crate) icon: String,
    /// 空表示按 `packaging/windows/<bin>.manifest` 约定；文件不存在时跳过校验。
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
                source: text_or(rune, "rune-pkg.icons", "source", "assets/icon.png"),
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
        .ok_or_else(|| "Cargo.toml 的 [package] 段里没有 name".to_string())?;
    let version = package_key(&cargo, "version")
        .ok_or_else(|| "Cargo.toml 的 [package] 段里没有 version".to_string())?;
    let rune = fs::read_to_string(root.join("rune.toml")).unwrap_or_default();
    validate_rune_pkg(&rune)?;
    let lib = table_key(&cargo, "lib", "name").unwrap_or(package.clone());
    Ok(Config::load(&rune, package, version, lib))
}

/// 允许的 `[rune-pkg*]` 表与键；表外键、未知键都报错，配错不会静默落回默认值。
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
                    "rune.toml:{}: 未知配置表 [{section}]（允许：[rune-pkg]、[rune-pkg.ios]、\
                     [rune-pkg.web]、[rune-pkg.icons]、[rune-pkg.windows]、[rune-pkg.linux]、\
                     [rune-pkg.verify]）",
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
                    "（已迁移到 [rune-pkg.ios] / [rune-pkg.web]）"
                }
                (
                    "rune-pkg",
                    "icon_source" | "mac_icon" | "android_res" | "ios_iconset" | "runtime_icon",
                ) => "（已迁移到 [rune-pkg.icons]）",
                ("rune-pkg", "win_icon" | "win_manifest") => "（已迁移到 [rune-pkg.windows]）",
                ("rune-pkg", "linux_icon" | "linux_category") => "（已迁移到 [rune-pkg.linux]）",
                ("rune-pkg", "verify_scenes" | "verify_size") => "（已迁移到 [rune-pkg.verify]）",
                _ => "",
            };
            return Err(format!(
                "rune.toml:{}: [{section}] 不认识 `{key}`{hint}",
                line_no + 1
            ));
        }
    }
    // 平台名与快照尺寸在这里就校验：`all` 中途才发现拼错会浪费前面的构建。
    if let Some(all) = table_array(text, "rune-pkg", "all") {
        for name in &all {
            if !Platform::is_known(name) {
                return Err(format!(
                    "rune.toml: [rune-pkg] all 里的 `{name}` 不是平台（mac/windows/android/ios/linux/wasm）"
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
                "rune.toml: [rune-pkg.verify] size = \"{size}\" 需要 WIDTHxHEIGHT，例如 1120x736"
            ));
        }
    }
    Ok(())
}

/// `[table] # 注释` → `table`；只取第一个 `]`，其余交给 TOML 注释。
pub(crate) fn section_of(line: &str) -> &str {
    let rest = line.trim().strip_prefix('[').unwrap_or(line.trim());
    rest.split(']').next().unwrap_or(rest)
}

fn text_or(rune: &str, table: &str, key: &str, default: &str) -> String {
    table_key(rune, table, key).unwrap_or_else(|| default.to_string())
}

/// `[table]` 段里的字符串值；只认 `key = "value"`，注释与其它类型不猜。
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

/// `[table]` 里的字符串数组；只接受 `["a", "b"]` 这种一行写法。
pub(crate) fn table_array(text: &str, table: &str, key: &str) -> Option<Vec<String>> {
    let raw = table_raw(text, table, key)?;
    let body = raw.trim().strip_prefix('[')?.strip_suffix(']')?;
    if body.trim().is_empty() {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    for item in body.split(',') {
        let item = item.trim().trim_matches(['"', '\'']);
        if item.is_empty() {
            return None;
        }
        out.push(item.to_string());
    }
    Some(out)
}

/// 原始值（未去引号），供数组解析复用同一套「找表、找键」逻辑。
fn table_raw<'a>(text: &'a str, table: &str, key: &str) -> Option<&'a str> {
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
        if name.trim() == key {
            return Some(value.trim());
        }
    }
    None
}

/// 项目根：显式 manifest 的父目录，或从 `start` 向上找第一个 Cargo.toml。
pub(crate) fn discover_root(start: &Path, manifest: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(manifest) = manifest {
        let path = if manifest.is_absolute() {
            manifest.to_path_buf()
        } else {
            start.join(manifest)
        };
        if !path.is_file() {
            return Err(format!("找不到 {}", path.display()));
        }
        return path
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| format!("{} 没有父目录", path.display()));
    }
    let mut dir = start.to_path_buf();
    loop {
        if dir.join("Cargo.toml").is_file() {
            return Ok(dir);
        }
        if !dir.pop() {
            return Err(format!(
                "{} 及其父目录都没有 Cargo.toml（用 --manifest-path 指定）",
                start.display()
            ));
        }
    }
}
