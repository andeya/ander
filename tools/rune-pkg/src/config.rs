//! 唯一读取 `Cargo.toml` 的地方：包名、版本。

use std::fs;
use std::path::Path;

pub(crate) fn cargo_version(root: &Path) -> Result<String, String> {
    let text = fs::read_to_string(root.join("Cargo.toml")).map_err(|e| e.to_string())?;
    package_key(&text, "version")
        .ok_or_else(|| "Cargo.toml 的 [package] 段里没有 version".to_string())
}

/// `[package]` 段里某个 `key = "value"` 的值。
pub(crate) fn package_key(text: &str, key: &str) -> Option<String> {
    let mut in_package = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_package = trimmed == "[package]";
            continue;
        }
        if !in_package {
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
