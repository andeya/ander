//! 多平台编排：按配置顺序跑各平台，汇总失败而不中断。

use std::path::Path;

use crate::prelude::*;

/// 全平台打包：一个平台失败不影响其余平台，最后统一报告。
///
/// 平台列表与顺序来自 `rune.toml` 的 `[rune-pkg] all`；`all` 的目标是「一次拿到所有
/// 交付物」，所以 macOS 这一步默认带 `--dmg`。打包产物即交付物，默认 release。
pub(crate) fn all(root: &Path, rest: &[String]) -> Result<(), String> {
    let flags = all_flags(rest)?;
    let cfg = bundle_config(root)?;
    let platforms = all_platforms(&cfg.paths.all)?;
    let started = std::time::Instant::now();
    let mut failed = Vec::new();
    for platform in platforms {
        let label = platform.label();
        println!("\n==> {label}");
        let step_started = std::time::Instant::now();
        let args = if platform == Platform::Mac {
            with_dmg(&flags)
        } else {
            flags.clone()
        };
        match platform.run(root, &args) {
            Ok(()) => println!(
                "<== {label} 完成（{:.0}s）",
                step_started.elapsed().as_secs_f64()
            ),
            Err(why) => {
                let took = step_started.elapsed().as_secs_f64();
                eprintln!("!! {label} 失败（{took:.0}s）：{why}");
                failed.push((label, why));
            }
        }
    }
    match failure_summary(&failed) {
        Some(why) => Err(why),
        None => {
            println!(
                "\n全部完成（{:.0}s），产物在 {}",
                started.elapsed().as_secs_f64(),
                root.join(&cfg.out_dir).display()
            );
            Ok(())
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Platform {
    Mac,
    Windows,
    Android,
    Ios,
    Linux,
    Wasm,
}

impl Platform {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Platform::Mac => "macOS",
            Platform::Windows => "Windows",
            Platform::Android => "Android",
            Platform::Ios => "iOS",
            Platform::Linux => "Linux",
            Platform::Wasm => "Web",
        }
    }

    fn run(self, root: &Path, args: &[String]) -> Result<(), String> {
        match self {
            Platform::Mac => mac(root, args),
            Platform::Windows => windows(root, args),
            Platform::Android => android(root, args),
            Platform::Ios => ios(root, args),
            Platform::Linux => linux(root, args),
            Platform::Wasm => wasm(root, args),
        }
    }
}

/// 配置里的平台名 → 枚举；拼错立即报错，不静默少打一个平台。
pub(crate) fn all_platforms(names: &[String]) -> Result<Vec<Platform>, String> {
    names
        .iter()
        .map(|name| match name.as_str() {
            "mac" => Ok(Platform::Mac),
            "windows" => Ok(Platform::Windows),
            "android" => Ok(Platform::Android),
            "ios" => Ok(Platform::Ios),
            "linux" => Ok(Platform::Linux),
            "wasm" | "web" => Ok(Platform::Wasm),
            other => Err(format!(
                "rune.toml 的 [rune-pkg] all 里有未知平台 `{other}`（可选 mac/windows/android/ios/linux/wasm）"
            )),
        })
        .collect()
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
