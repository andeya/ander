//! Android APK：转发 `rune android build`。

use std::path::Path;

use crate::prelude::*;

/// Android：`rune android build`。清单/资源/ABI/输出目录来自 `rune.toml` 的 `[android]`。
pub(crate) fn android(root: &Path, args: &[String]) -> Result<(), String> {
    let envs = kotlin_env(root)?;
    let mut argv = vec!["android".to_string(), "build".to_string()];
    // 上游只有 `--release`，debug 就是不传。
    if profile_of(args)? == Profile::Release {
        argv.push("--release".to_string());
    }
    argv.extend(without_profile(args));
    rune(root, &argv, &envs)
}
