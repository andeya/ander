//! Android APK: forward to `rune android build`.

use std::path::Path;

use crate::prelude::*;

/// Android: `rune android build`. The manifest, resources, ABI, and output directory come from the `[android]` section of `rune.toml`.
pub(crate) fn android(root: &Path, args: &[String]) -> Result<(), String> {
    let cfg = load_config(root)?;
    let profile = profile_of(args)?.dir();
    let (args, out) = take_out(args)?;
    let layout = Layout::new(root, &cfg, Platform::Android, out.as_deref(), profile);
    for source in &cfg.android.sources {
        if !root.join(source).exists() {
            return Err(format!(
                "rune.toml: [rune-pkg.android] sources entry `{source}` does not exist"
            ));
        }
    }
    let mut argv = android_args(&args, &cfg.android.sources)?;
    argv.push("--out-dir".into());
    argv.push(layout.dir().to_string_lossy().into_owned());
    // --dry-run must not create target/kotlin-home just to print the command.
    let envs = kotlin_env(root, has_exact_flag(&args, "--dry-run"))?;
    rune(root, &argv, &envs)?;
    if !has_exact_flag(&args, "--dry-run") {
        layout.record(&cfg)?;
    }
    Ok(())
}

/// Upstream only supports `--release`; debug means omitting the flag. `--debug` must not be forwarded verbatim (it would fail with "unknown").
pub(crate) fn android_args(args: &[String], sources: &[String]) -> Result<Vec<String>, String> {
    let mut argv = vec!["android".to_string(), "build".to_string()];
    if profile_of(args)? == Profile::Release {
        argv.push("--release".to_string());
    }
    for source in sources {
        argv.push("--source".into());
        argv.push(source.clone());
    }
    argv.extend(without_profile(args));
    Ok(argv)
}
