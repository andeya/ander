//! Android APK: forward to `rune android build`.

use std::path::Path;

use crate::prelude::*;

/// Android: `rune android build`. The manifest, resources, ABI, and output directory come from the `[android]` section of `rune.toml`. `android run` is the local device loop (`dev_android.rs`).
pub(crate) fn android(root: &Path, args: &[String]) -> Result<(), String> {
    if args.first().map(String::as_str) == Some("run") {
        return android_run(root, &args[1..]);
    }
    let cfg = load_config(root)?;
    let profile = profile_of(args)?;
    let (args, out) = take_out(args)?;
    let (args, features) = split_features(&args)?;
    let layout = Layout::new(root, &cfg, Platform::Android, out.as_deref(), profile.dir());
    for source in &cfg.android.sources {
        if !root.join(source).exists() {
            return Err(format!(
                "rune.toml: [rune-pkg.android] sources entry `{source}` does not exist"
            ));
        }
    }
    let mut cmd = android_args(&args, &cfg.android.sources, &features, profile);
    cmd.push("--out-dir".into());
    cmd.push(layout.dir().to_string_lossy().into_owned());
    // --dry-run must not create target/kotlin-home just to print the command.
    let mut envs = kotlin_env(root, has_exact_flag(&args, "--dry-run"))?;
    if let Some(abi) = single_abi(&args) {
        envs.extend(android_env(root, &abi));
    }
    rune(root, &cmd, &envs)?;
    if !has_exact_flag(&args, "--dry-run") {
        layout.record(&cfg)?;
    }
    Ok(())
}

/// Upstream only supports `--release`; debug means omitting the flag. `--debug` must not be forwarded verbatim (it would fail with "unknown").
pub(crate) fn android_args(
    args: &[String],
    sources: &[String],
    features: &[String],
    profile: Profile,
) -> Vec<String> {
    android_argv("build", args, sources, features, profile)
}

/// `rune android <sub>` plus project glue: profile (build only), features, then every
/// remaining argument verbatim. `run` decides its own profile flag: upstream defaults
/// to debug and only accepts `--release`.
pub(crate) fn android_argv(
    sub: &str,
    args: &[String],
    sources: &[String],
    features: &[String],
    profile: Profile,
) -> Vec<String> {
    let mut cmd = vec!["android".to_string(), sub.to_string()];
    if profile == Profile::Release {
        cmd.push("--release".to_string());
    }
    for source in sources {
        cmd.push("--source".to_string());
        cmd.push(source.clone());
    }
    cmd.extend(features.iter().cloned());
    cmd.extend(without_profile(args));
    cmd
}
