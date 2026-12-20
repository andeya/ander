//! 产物体积报告：release 是否带符号，以及 `dist/` 里每个交付物多大。

use std::fs;
use std::path::Path;

use crate::prelude::*;

pub(crate) fn size(root: &Path) -> Result<(), String> {
    let cfg = bundle_config(root)?;
    let keys = release_profile_keys(&read_text(root, "Cargo.toml")?);
    if keys.is_empty() {
        println!("[profile.release] 未配置；release 体积与符号由 Cargo 默认值决定");
    } else {
        println!("[profile.release] {}", keys.join(" "));
        if !keys.iter().any(|k| k.starts_with("strip")) {
            println!("! 没有 strip：release 会保留符号表（常见可省 30%+）");
        }
    }
    let out = root.join(&cfg.out_dir);
    let artifacts = artifact_sizes(&out)?;
    if artifacts.is_empty() {
        println!("{} 里还没有产物", out.display());
        return Ok(());
    }
    println!("\n{}：", out.display());
    for (name, bytes) in artifacts {
        println!("{:>10}  {name}", human_size(bytes));
    }
    Ok(())
}

/// `[profile.release]` 段里的键值，按源码顺序；只用于展示，不解释 Cargo 语义。
pub(crate) fn release_profile_keys(cargo: &str) -> Vec<String> {
    let mut inside = false;
    let mut out = Vec::new();
    for line in cargo.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            inside = trimmed == "[profile.release]";
            continue;
        }
        if !inside || trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = trimmed.split_once('=') {
            out.push(format!("{}={}", key.trim(), value.trim()));
        }
    }
    out
}

/// 输出目录下一层每个文件/目录的字节数，按体积降序。
pub(crate) fn artifact_sizes(dir: &Path) -> Result<Vec<(String, u64)>, String> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(format!("{}: {err}", dir.display())),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let bytes = if path.is_dir() {
            dir_size(&path)?
        } else {
            entry.metadata().map_err(|e| e.to_string())?.len()
        };
        out.push((entry.file_name().to_string_lossy().into_owned(), bytes));
    }
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Ok(out)
}

fn dir_size(dir: &Path) -> Result<u64, String> {
    let mut total = 0;
    for entry in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        total += if path.is_dir() {
            dir_size(&path)?
        } else {
            entry.metadata().map_err(|e| e.to_string())?.len()
        };
    }
    Ok(total)
}

pub(crate) fn human_size(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    const KB: f64 = 1024.0;
    let bytes = bytes as f64;
    if bytes >= MB {
        format!("{:.1} MB", bytes / MB)
    } else if bytes >= KB {
        format!("{:.0} KB", bytes / KB)
    } else {
        format!("{bytes:.0} B")
    }
}
