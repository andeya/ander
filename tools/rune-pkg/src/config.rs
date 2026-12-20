//! 唯一读取 `Cargo.toml` / `rune.toml` 的地方：包名、版本、显示名、bin、产物目录。

use std::fs;
use std::path::{Path, PathBuf};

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

/// 打包身份：默认全部来自 Cargo.toml，`rune.toml` 的 `[bundle]` 可覆盖显示名与 bin。
pub(crate) struct BundleConfig {
    pub(crate) package: String,
    pub(crate) name: String,
    pub(crate) bin: String,
    /// 库名：`[lib] name`，wasm 与 iOS 静态库按它命名。
    pub(crate) lib: String,
    pub(crate) out_dir: String,
    pub(crate) version: String,
    pub(crate) paths: ProjectPaths,
}

/// `[rune-pkg]`：属于项目 glue 的路径与验证场景；未配置时用通用默认值。
pub(crate) struct ProjectPaths {
    pub(crate) ios_template: String,
    pub(crate) ios_min: String,
    pub(crate) web_template: String,
    pub(crate) web_fonts: String,
    pub(crate) icon_source: String,
    pub(crate) linux_icon: String,
    pub(crate) linux_category: String,
    pub(crate) mac_icon: String,
    pub(crate) win_icon: String,
    pub(crate) win_manifest: String,
    pub(crate) android_res: String,
    pub(crate) ios_iconset: String,
    pub(crate) runtime_icon: String,
    pub(crate) verify_scenes: Vec<String>,
    pub(crate) verify_size: String,
    pub(crate) all: Vec<String>,
}

impl Default for ProjectPaths {
    fn default() -> Self {
        Self {
            ios_template: "packaging/ios".into(),
            ios_min: "16.0".into(),
            web_template: "packaging/web/index.html".into(),
            web_fonts: "packaging/web/fonts".into(),
            icon_source: "assets/icon.png".into(),
            linux_icon: "assets/icon.svg".into(),
            linux_category: "Utility".into(),
            mac_icon: "packaging/macos/AppIcon.icns".into(),
            win_icon: String::new(),
            win_manifest: String::new(),
            android_res: "packaging/android/res".into(),
            ios_iconset: "packaging/ios/AppIcon.appiconset".into(),
            runtime_icon: "assets/icon-256.png".into(),
            verify_scenes: Vec::new(),
            verify_size: "1120x736".into(),
            all: vec![
                "mac".into(),
                "windows".into(),
                "android".into(),
                "ios".into(),
            ],
        }
    }
}

fn text_or(rune: &str, table: &str, key: &str, default: &str) -> String {
    table_key(rune, table, key).unwrap_or_else(|| default.to_string())
}

impl ProjectPaths {
    fn load(rune: &str) -> Self {
        let d = Self::default();
        Self {
            ios_template: text_or(rune, "rune-pkg", "ios_template", &d.ios_template),
            ios_min: text_or(rune, "rune-pkg", "ios_min", &d.ios_min),
            web_template: text_or(rune, "rune-pkg", "web_template", &d.web_template),
            web_fonts: text_or(rune, "rune-pkg", "web_fonts", &d.web_fonts),
            icon_source: text_or(rune, "rune-pkg", "icon_source", &d.icon_source),
            linux_icon: text_or(rune, "rune-pkg", "linux_icon", &d.linux_icon),
            linux_category: text_or(rune, "rune-pkg", "linux_category", &d.linux_category),
            mac_icon: text_or(rune, "rune-pkg", "mac_icon", &d.mac_icon),
            win_icon: text_or(rune, "rune-pkg", "win_icon", &d.win_icon),
            win_manifest: text_or(rune, "rune-pkg", "win_manifest", &d.win_manifest),
            android_res: text_or(rune, "rune-pkg", "android_res", &d.android_res),
            ios_iconset: text_or(rune, "rune-pkg", "ios_iconset", &d.ios_iconset),
            runtime_icon: text_or(rune, "rune-pkg", "runtime_icon", &d.runtime_icon),
            verify_scenes: table_array(rune, "rune-pkg", "verify_scenes")
                .unwrap_or(d.verify_scenes),
            verify_size: text_or(rune, "rune-pkg", "verify_size", &d.verify_size),
            all: table_array(rune, "rune-pkg", "all").unwrap_or(d.all),
        }
    }
}

pub(crate) fn bundle_config(root: &Path) -> Result<BundleConfig, String> {
    let cargo =
        fs::read_to_string(root.join("Cargo.toml")).map_err(|e| format!("Cargo.toml: {e}"))?;
    let package = package_key(&cargo, "name")
        .ok_or_else(|| "Cargo.toml 的 [package] 段里没有 name".to_string())?;
    let version = package_key(&cargo, "version")
        .ok_or_else(|| "Cargo.toml 的 [package] 段里没有 version".to_string())?;
    let rune = fs::read_to_string(root.join("rune.toml")).unwrap_or_default();
    Ok(BundleConfig {
        name: table_key(&rune, "bundle", "name").unwrap_or_else(|| package.clone()),
        bin: table_key(&rune, "bundle", "bin").unwrap_or_else(|| package.clone()),
        lib: table_key(&cargo, "lib", "name").unwrap_or_else(|| package.clone()),
        out_dir: table_key(&rune, "bundle", "out_dir").unwrap_or_else(|| "dist".to_string()),
        paths: ProjectPaths::load(&rune),
        package,
        version,
    })
}

/// `[table]` 段里的字符串值；只认 `key = "value"`，注释与其它类型不猜。
pub(crate) fn table_key(text: &str, table: &str, key: &str) -> Option<String> {
    let mut section = "";
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = trimmed.trim_matches(['[', ']']);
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

/// 默认产物目录：`rune.toml` 的 `[bundle] out_dir`，缺失时 `dist`。
pub(crate) fn default_out_dir(root: &Path) -> String {
    bundle_config(root)
        .map(|cfg| cfg.out_dir)
        .unwrap_or_else(|_| "dist".to_string())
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
            section = trimmed.trim_matches(['[', ']']);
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
