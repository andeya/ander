//! 测试 + 三个场景的无头快照体检。

use std::env;
use std::fs;
use std::path::Path;
use std::process::Command;

use crate::prelude::*;

// ---------------------------------------------------------------- 验证

/// 测试 + 配置里列出的无头场景；快照强制 CPU 渲染（老 macOS 的 Metal 探测会崩）。
pub(crate) fn verify(root: &Path) -> Result<(), String> {
    let cfg = bundle_config(root)?;
    run("cargo", &["test"], root)?;
    if cfg.paths.verify_scenes.is_empty() {
        return Ok(());
    }
    // 多个场景共用一个二进制：`cargo run` 每种场景都要再走一遍 cargo 的锁与版本检查。
    run("cargo", &["build"], root)?;
    let bin = root
        .join("target/debug")
        .join(format!("{}{}", cfg.bin, env::consts::EXE_SUFFIX));
    let out = std::env::temp_dir();
    for scene in &cfg.paths.verify_scenes {
        let png = out.join(format!("{}-verify-{scene}.png", cfg.bin));
        let _ = fs::remove_file(&png);
        let status = Command::new(&bin)
            .args([
                "--snap",
                &png.to_string_lossy(),
                "--scene",
                scene,
                "--size",
                &cfg.paths.verify_size,
                "--scale",
                "1",
            ])
            .env(
                "RUNE_CPU_FIRST",
                std::env::var("RUNE_CPU_FIRST").unwrap_or_else(|_| "only".into()),
            )
            .current_dir(root)
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("场景 {scene} 快照失败"));
        }
        let bytes = fs::metadata(&png).map(|m| m.len()).unwrap_or(0);
        if bytes < 5_000 {
            return Err(format!(
                "场景 {scene} 快照只有 {bytes} 字节，疑似空白：{}",
                png.display()
            ));
        }
        println!("==> {scene}: {} KiB", bytes / 1024);
    }
    Ok(())
}
