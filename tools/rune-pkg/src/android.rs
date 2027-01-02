//! Android APK: forward to `rune android build`, one invocation per ABI so each
//! target gets its own bindgen environment.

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
    let dex = DexPlan::stage(root, &cfg.android.dex)?;
    // `--dry-run` only prints upstream's plan: it may not write the Kotlin shim,
    // clear the bindgen cache, or record a stamp.
    let plan_only = has_exact_flag(&args, "--dry-run");
    // `--target-dir` moves cargo's cache away from `target/`; skip the bindgen
    // cache cleanup rather than guess the path.
    let custom_target_dir = required_value(&args, "--target-dir")?.is_some();
    let remove: &[&str] = if remove_sccache_wrapper() {
        &["RUSTC_WRAPPER"]
    } else {
        &[]
    };
    let env = AndroidEnv::discover(root, &cfg, &args, plan_only)?;
    if let Some(abis) = abis_for_build(&cfg, &args) {
        ensure_android_targets(abis.iter().map(String::as_str))?;
        for abi in abis {
            let mut cmd = android_args(&args, &cfg.android.sources, &features, profile);
            cmd.push(format!("--abi={abi}"));
            append_release_flags(&mut cmd, &args, &cfg.android, profile);
            push_out_dir(&mut cmd, &layout);
            let envs = env.for_abi(Some(&abi));
            prepare_bindgen_cache(
                &envs,
                root,
                &abi,
                profile.dir(),
                plan_only,
                custom_target_dir,
            )?;
            rune_with_env(root, &cmd, &envs, remove)?;
            if !plan_only && !custom_target_dir {
                record_bindgen_cache(&envs, root, &abi, profile.dir())?;
            }
            if !plan_only {
                dex.inject_apk(root, &layout, &cfg.package, &abi, &env)?;
            }
        }
        if !plan_only {
            layout.record(&cfg)?;
        }
        return Ok(());
    }
    let effective_abi = selected_abi(&cfg.android, &args);
    if let Some(abi) = effective_abi.as_deref() {
        ensure_android_targets(std::iter::once(abi))?;
    }
    let mut cmd = android_args(&args, &cfg.android.sources, &features, profile);
    append_release_flags(&mut cmd, &args, &cfg.android, profile);
    push_out_dir(&mut cmd, &layout);
    let envs = env.for_abi(effective_abi.as_deref());
    if let Some(abi) = effective_abi.as_deref() {
        prepare_bindgen_cache(
            &envs,
            root,
            abi,
            profile.dir(),
            plan_only,
            custom_target_dir,
        )?;
    }
    rune_with_env(root, &cmd, &envs, remove)?;
    if !plan_only {
        if let Some(abi) = effective_abi.as_deref()
            && !custom_target_dir
        {
            record_bindgen_cache(&envs, root, abi, profile.dir())?;
        }
        // A `--split-per-abi` run writes every configured ABI in one command;
        // otherwise exactly the one `selected_abi` resolved.
        let built: Vec<String> = match effective_abi.as_deref() {
            Some(abi) => vec![abi.to_owned()],
            None if has_exact_flag(&args, "--split-per-abi") => cfg.android.abis.clone(),
            None => Vec::new(),
        };
        for abi in &built {
            dex.inject_apk(root, &layout, &cfg.package, abi, &env)?;
        }
        layout.record(&cfg)?;
    }
    Ok(())
}

/// The one ABI a single-command build targets. `--abi` and `[android] abis` name it;
/// `--split-per-abi` builds all of them in one command; upstream's default when neither
/// applies is `x86_64`.
pub(crate) fn selected_abi(android: &AndroidConfig, args: &[String]) -> Option<String> {
    match single_abi(args) {
        Some(abi) => Some(abi),
        None if android.abis.len() == 1 => android.abis.first().cloned(),
        None if has_exact_flag(args, "--split-per-abi") => None,
        None => Some("x86_64".to_string()),
    }
}

/// Fail before the build starts when an ABI's rustup target is absent: rustc reports
/// E0463 only after `rune android build` has compiled every earlier ABI, which is
/// minutes of wasted work (and one release build per ABI).
pub(crate) fn ensure_android_targets<'a>(
    abis: impl IntoIterator<Item = &'a str>,
) -> Result<(), String> {
    // A toolchain without rustup cannot be probed; rustc's own E0463 remains the report.
    let Ok(installed) = installed_rustup_targets() else {
        return Ok(());
    };
    for abi in abis {
        let Some(target) = android_target(abi) else {
            continue;
        };
        if !installed.iter().any(|installed| installed == target) {
            return Err(format!(
                "Missing Rust target {target} for ABI {abi}: run `rustup target add {target}`"
            ));
        }
    }
    Ok(())
}

fn push_out_dir(cmd: &mut Vec<String>, layout: &Layout) {
    cmd.push("--out-dir".into());
    cmd.push(layout.dir().to_string_lossy().into_owned());
}

/// `[rune-pkg.android] strip` / `compress_native_libs` add the release packaging
/// flags unless the caller passed the same switch explicitly. Debug builds keep
/// symbols; `--keep-debug-symbols` is upstream's `--strip none` and would conflict
/// with a configured strip, while `--compact` already enables lib compression.
pub(crate) fn append_release_flags(
    cmd: &mut Vec<String>,
    args: &[String],
    android: &AndroidConfig,
    profile: Profile,
) {
    if profile != Profile::Release {
        return;
    }
    let keep_symbols = has_exact_flag(args, "--keep-debug-symbols");
    if !android.strip.is_empty() && !has_flag(args, "--strip") && !keep_symbols {
        cmd.push(format!("--strip={}", android.strip));
    }
    if android.compress_native_libs
        && !has_exact_flag(args, "--compress-native-libs")
        && !has_exact_flag(args, "--compact")
    {
        cmd.push("--compress-native-libs".to_string());
    }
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
