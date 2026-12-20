//! Android APK：转发 `rune android build`。

use std::path::Path;

use crate::prelude::*;

/// Android：`rune android build`。清单/资源/ABI/输出目录来自 `rune.toml` 的 `[android]`。
pub(crate) fn android(root: &Path, args: &[String]) -> Result<(), String> {
    let cfg = load_config(root)?;
    let profile = profile_of(args)?.dir();
    let (args, out) = take_out(args)?;
    let layout = Layout::new(root, &cfg, Platform::Android, out.as_deref(), profile);
    let mut argv = android_args(&args)?;
    argv.push("--out-dir".into());
    argv.push(layout.dir().to_string_lossy().into_owned());
    let envs = kotlin_env(root)?;
    rune(root, &argv, &envs)?;
    if !args.iter().any(|a| a == "--dry-run") {
        layout.record(&cfg)?;
    }
    Ok(())
}

/// 上游只有 `--release`，debug 就是不传；`--debug` 不能原样转发（它会报 unknown）。
pub(crate) fn android_args(args: &[String]) -> Result<Vec<String>, String> {
    let mut argv = vec!["android".to_string(), "build".to_string()];
    if profile_of(args)? == Profile::Release {
        argv.push("--release".to_string());
    }
    argv.extend(without_profile(args));
    Ok(argv)
}
