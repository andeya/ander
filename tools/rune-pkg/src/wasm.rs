//! Web: assemble wasm-bindgen output with the HTML/font template.

use std::fs;
use std::path::Path;

use crate::prelude::*;

/// Web: this only assembles the wasm-bindgen package under `dist/web`; the HTML
/// template boots the module but supplies no canvas/application entry, so wire a
/// Web host before treating the output as a runnable UI.
pub(crate) fn wasm(root: &Path, args: &[String]) -> Result<(), String> {
    let cfg = load_config(root)?;
    let profile = profile_of(args)?.dir();
    let (args, out_base) = take_out(args)?;
    let (args, features) = split_features(&args)?;
    let mut dry_run = false;
    for arg in &args {
        match arg.as_str() {
            "--release" | "--debug" => {}
            "--dry-run" => dry_run = true,
            other => return Err(unknown_arg("wasm", other)),
        }
    }
    let layout = Layout::new(root, &cfg, Platform::Wasm, out_base.as_deref(), profile);
    let triple = "wasm32-unknown-unknown";
    let wasm = target_dir(root)
        .join(triple)
        .join(profile)
        .join(format!("{}.wasm", cfg.lib));
    let out = layout.dir().to_path_buf();
    let release = if profile == "release" {
        vec!["--release"]
    } else {
        Vec::new()
    };
    let mut build = vec![
        "build".to_string(),
        "--target".to_string(),
        triple.to_string(),
    ];
    build.push("--lib".to_string());
    build.extend(release.iter().map(ToString::to_string));
    build.extend(features.iter().cloned());
    let out_arg = out.to_string_lossy().into_owned();
    let wasm_arg = wasm.to_string_lossy().into_owned();
    let bind = vec![
        "--target".to_string(),
        "web".to_string(),
        "--no-typescript".to_string(),
        "--out-dir".to_string(),
        out_arg.clone(),
        wasm_arg.clone(),
    ];
    if dry_run {
        println!("+ {}", shown("cargo", &build));
        println!("+ {}", shown("wasm-bindgen", &bind));
        if in_path("wasm-opt") {
            println!("+ {}", shown("wasm-opt", &wasm_opt_args()));
        }
        println!("would write: {}", out.join("index.html").display());
        for asset in &cfg.web.assets {
            println!("would copy: {asset}");
        }
        return Ok(());
    }
    let version = wasm_bindgen_version(root)?;
    if !installed_rustup_targets()?.iter().any(|t| t == triple) {
        return Err(format!(
            "Missing Rust target {triple}: run `rustup target add {triple}`"
        ));
    }
    if !in_path("wasm-bindgen") {
        return Err(format!(
            "Missing wasm-bindgen (its version must match the dependency): cargo install wasm-bindgen-cli --version {version} --locked"
        ));
    }
    let template = root.join(&cfg.web.template);
    if !template.is_file() {
        return Err(format!(
            "Missing web template {} (set via `template` in the [rune-pkg.web] section of rune.toml)",
            template.display()
        ));
    }
    run_env("cargo", &build, root, &[])?;
    if !wasm.is_file() {
        return Err(format!("{} was not generated", wasm.display()));
    }
    layout.prepare()?;
    run_env("wasm-bindgen", &bind, root, &[])?;
    let html = fs::read_to_string(&template).map_err(|e| format!("{}: {e}", template.display()))?;
    fs::write(out.join("index.html"), rewrite_web_entry(&html, &cfg.lib))
        .map_err(|e| e.to_string())?;
    // The font directory is optional: if present, copy it next to index.html as a
    // `fonts/` directory; otherwise let the browser fall back.
    let fonts = root.join(&cfg.web.fonts);
    if fonts.is_dir() {
        copy_tree(&fonts, &out.join("fonts"))?;
    }
    for asset in &cfg.web.assets {
        let source = root.join(asset);
        let name = source
            .file_name()
            .ok_or_else(|| format!("invalid web asset path {asset}"))?;
        if source.is_dir() {
            copy_tree(&source, &out.join(name))?;
        } else if source.is_file() {
            fs::copy(&source, out.join(name)).map_err(|e| format!("{}: {e}", source.display()))?;
        } else {
            return Err(format!("missing web asset {asset}"));
        }
    }
    let bg = out.join(format!("{}_bg.wasm", cfg.lib));
    optimize_wasm(root, &bg)?;
    println!("==> {}", out.join("index.html").display());
    println!("==> {}", bg.display());
    layout.record(&cfg)?;
    Ok(())
}

/// `wasm-opt` arguments before the input/output paths. Only features the
/// `wasm32-unknown-unknown` target enables are listed: the binaryen default is
/// `sign-ext,mutable-globals`, which rejects the module's `memory.copy`/`ref.func`,
/// and `--all-features` lets it emit encodings browsers cannot compile.
#[must_use]
pub(crate) fn wasm_opt_args() -> Vec<String> {
    [
        "-Oz",
        "--enable-bulk-memory",
        "--enable-bulk-memory-opt",
        "--enable-mutable-globals",
        "--enable-sign-ext",
        "--enable-nontrapping-float-to-int",
        "--enable-reference-types",
        "--enable-multivalue",
        "--enable-extended-const",
        "--enable-call-indirect-overlong",
        "--enable-simd",
    ]
    .iter()
    .map(|option| (*option).to_owned())
    .collect()
}

/// `wasm-opt -Oz` post-pass. Binaryen is not a project dependency: a missing
/// `wasm-opt` keeps the built file (only the size is reported).
fn optimize_wasm(root: &Path, path: &Path) -> Result<(), String> {
    let before = fs::metadata(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .len();
    if !in_path("wasm-opt") {
        println!(
            "==> wasm-opt not found, keeping {} ({before} bytes); install binaryen to shrink it",
            path.display()
        );
        return Ok(());
    }
    let temp = path.with_extension("opt.wasm");
    let mut options = wasm_opt_args();
    let input = path.to_string_lossy().into_owned();
    let output = temp.to_string_lossy().into_owned();
    options.extend([input, "-o".to_owned(), output]);
    run_env("wasm-opt", &options, root, &[])?;
    let after = fs::metadata(&temp)
        .map_err(|e| format!("{}: {e}", temp.display()))?
        .len();
    if after == 0 {
        let _ = fs::remove_file(&temp);
        return Err(format!("wasm-opt produced an empty {}", temp.display()));
    }
    if after >= before {
        // The output did not shrink: keep the original file; the manifest still records the wasm-bindgen artifact.
        let _ = fs::remove_file(&temp);
        println!("==> wasm-opt -Oz: no size win, keeping {before} bytes");
        return Ok(());
    }
    fs::rename(&temp, path).map_err(|e| format!("{}: {e}", path.display()))?;
    println!(
        "==> wasm-opt -Oz: {before} -> {after} bytes (-{}%)",
        (before - after) * 100 / before
    );
    Ok(())
}

/// The `wasm-bindgen` CLI must match the dependency version; read the version from Cargo.lock instead of hardcoding it.
pub(crate) fn wasm_bindgen_version(root: &Path) -> Result<String, String> {
    let lock = read_text(root, "Cargo.lock")?;
    wasm_bindgen_version_in(&lock).ok_or_else(|| "no wasm-bindgen entry in Cargo.lock".to_string())
}

/// Match only the exact package name `wasm-bindgen`, not `wasm-bindgen-backend`.
pub(crate) fn wasm_bindgen_version_in(lock: &str) -> Option<String> {
    let mut matched = false;
    for line in lock.lines() {
        if line == "[[package]]" {
            matched = false;
        } else if line == "name = \"wasm-bindgen\"" {
            matched = true;
        } else if matched
            && let Some(version) = line
                .strip_prefix("version = \"")
                .and_then(|rest| rest.strip_suffix('"'))
        {
            return Some(version.to_string());
        }
    }
    None
}

/// The entry script name in the template: keep compatibility with the old template's `./ander.js`; the new template uses `./%LIB%.js`.
pub(crate) fn rewrite_web_entry(html: &str, lib: &str) -> String {
    let target = format!("./{lib}.js");
    html.replace("./ander.js", &target)
        .replace("./%LIB%.js", &target)
}
