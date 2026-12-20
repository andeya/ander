//! 多平台编排：按配置顺序跑各平台，汇总失败而不中断。

use std::path::Path;

use crate::prelude::*;

/// 全平台打包：一个平台失败不影响其余平台，最后统一报告。
///
/// 平台列表与顺序来自 `rune.toml` 的 `[rune-pkg] all`。产物统一落在
/// `<out>/<platform>/`；全部结束后写根 `manifest.json`。
pub(crate) fn all(root: &Path, rest: &[String]) -> Result<(), String> {
    let (rest, out) = take_out(rest)?;
    let flags = all_flags(&rest)?;
    let dry_run = flags.iter().any(|a| a == "--dry-run");
    let profile = profile_of(&flags)?.dir();
    let cfg = load_config(root)?;
    let platforms = parse_platforms(&cfg.all)?;
    let base = out
        .as_deref()
        .map_or_else(|| root.join(&cfg.out_dir), |dir| root.join(dir));
    let started = std::time::Instant::now();
    let mut failed = Vec::new();
    let mut done = Vec::new();
    for platform in platforms {
        let label = platform.label();
        println!("\n==> {label}");
        let step_started = std::time::Instant::now();
        let mut args = if platform == Platform::Mac {
            with_dmg(&flags)
        } else {
            flags.clone()
        };
        if let Some(dir) = &out {
            args.push("--out-dir".to_owned());
            args.push(dir.clone());
        }
        match platform.run(root, &args) {
            Ok(()) => {
                println!(
                    "<== {label} 完成（{:.0}s）",
                    step_started.elapsed().as_secs_f64()
                );
                done.push((platform, profile));
            }
            Err(why) => {
                let took = step_started.elapsed().as_secs_f64();
                eprintln!("!! {label} 失败（{took:.0}s）：{why}");
                failed.push((label, why));
            }
        }
    }
    if !dry_run && !done.is_empty() {
        write_root_manifest(&base, &cfg, &done)?;
    }
    match failure_summary(&failed) {
        Some(why) => Err(why),
        None => {
            println!(
                "\n全部完成（{:.0}s），产物在 {}",
                started.elapsed().as_secs_f64(),
                base.display()
            );
            Ok(())
        }
    }
}

/// `all` 只接受每个平台都认的开关；`--dmg`/`--abi`/`--target` 这类参数混进来，
/// 别的平台那一步会把它原样交给 `rune`，直接 `unknown argument` 失败。
pub(crate) fn all_flags(rest: &[String]) -> Result<Vec<String>, String> {
    for arg in rest {
        match arg.as_str() {
            "--release" | "--debug" | "--dry-run" => {}
            other => {
                return Err(format!(
                    "cargo rune-pkg all 只接受 --release / --debug / --dry-run；`{other}` 请用\
                     对应的子命令（cargo rune-pkg mac / android / ios / windows）"
                ));
            }
        }
    }
    profile_of(rest)?;
    Ok(rest.to_vec())
}

/// macOS 那一步总带 `--dmg`；重复的 `--dmg` 会让下游收到两遍。
pub(crate) fn with_dmg(rest: &[String]) -> Vec<String> {
    let mut args = rest.to_vec();
    if !args.iter().any(|a| a == "--dmg") {
        args.push("--dmg".to_owned());
    }
    args
}

/// 全部成功返回 `None`，否则一行说明哪些平台失败，并带上各自的原因。
pub(crate) fn failure_summary(failed: &[(&str, String)]) -> Option<String> {
    if failed.is_empty() {
        return None;
    }
    let reasons: Vec<String> = failed
        .iter()
        .map(|(label, why)| format!("{label}（{why}）"))
        .collect();
    Some(format!(
        "{} 个平台打包失败：{}",
        failed.len(),
        reasons.join("、")
    ))
}
