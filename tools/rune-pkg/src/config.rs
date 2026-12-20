//! 唯一读取 `Cargo.toml` / `rune.toml` 的地方：包名、版本、显示名、bin、产物目录。

use std::fs;
use std::path::Path;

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
