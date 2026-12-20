//! 产物体积报告：release 是否带符号，以及 `<out>/` 里每个平台/交付物多大。

use std::path::Path;

use crate::prelude::*;

pub(crate) fn size(root: &Path) -> Result<(), String> {
    let cfg = load_config(root)?;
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
    if !out.is_dir() {
        println!("{} 里还没有产物", out.display());
        return Ok(());
    }
    let mut artifacts = scan(&out)?;
    if artifacts.is_empty() {
        println!("{} 里还没有产物", out.display());
        return Ok(());
    }
    artifacts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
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
