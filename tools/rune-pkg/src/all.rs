//! 多平台编排：按顺序跑各平台，汇总失败而不中断。

use std::path::Path;

use crate::prelude::*;

/// 全平台打包：一个平台失败不影响其余平台，最后统一报告。
///
/// 每个平台仍然是原来那个子命令（`mac`/`windows`/`android`/`ios`），这里只负责顺序与汇总；
/// macOS 一律产出 dmg，因为 `all` 的目标就是「一次拿到所有交付物」。
/// 打包产物就是交付物，所以默认 release；要 debug 得显式 `--debug`。
pub(crate) fn all(root: &Path, rest: &[String]) -> Result<(), String> {
    let flags = all_flags(rest)?;
    let started = std::time::Instant::now();
    let mac_args = with_dmg(&flags);
    let mut failed = Vec::new();
    let mut step =
        |label: &'static str, args: &[String], run: fn(&Path, &[String]) -> Result<(), String>| {
            println!("\n==> {label}");
            let started = std::time::Instant::now();
            match run(root, args) {
                Ok(()) => println!(
                    "<== {label} 完成（{:.0}s）",
                    started.elapsed().as_secs_f64()
                ),
                Err(why) => {
                    let took = started.elapsed().as_secs_f64();
                    eprintln!("!! {label} 失败（{took:.0}s）：{why}");
                    failed.push((label, why));
                }
            }
        };
    step("macOS", &mac_args, mac);
    step("Windows", &flags, windows);
    step("Android", &flags, android);
    step("iOS", &flags, ios);
    match failure_summary(&failed) {
        Some(why) => Err(why),
        None => {
            println!(
                "\n全部完成（{:.0}s），产物在 {}",
                started.elapsed().as_secs_f64(),
                root.join("dist").display()
            );
            Ok(())
        }
    }
}

/// `all` 只接受每个平台都认的开关：`--dmg`/`--abi`/`--out` 这类参数混进来，别的平台
/// 那一步会把它原样交给 `rune`，直接 `unknown argument` 失败。
pub(crate) fn all_flags(rest: &[String]) -> Result<Vec<String>, String> {
    for arg in rest {
        match arg.as_str() {
            "--release" | "--debug" | "--dry-run" => {}
            other => {
                return Err(format!(
                    "cargo pkg all 只接受 --release / --debug / --dry-run；`{other}` 请用\
                     对应的子命令（cargo pkg mac / android / ios / windows）"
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
