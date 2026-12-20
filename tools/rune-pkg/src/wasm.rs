//! Web：wasm-bindgen 产物与 HTML/字体模板组装。

use std::fs;
use std::path::Path;

use crate::prelude::*;

/// Web：Rune 这一 rev 没有应用级 web 宿主，这里只产出可加载的 wasm-bindgen 包，
/// 统一落在 `dist/web` 供后续接宿主；页面目前不会渲染内容（见 README「Web」）。
pub(crate) fn wasm(root: &Path, args: &[String]) -> Result<(), String> {
    let cfg = bundle_config(root)?;
    let profile = profile_of(args)?.dir();
    let mut dry_run = false;
    let mut out_root = root.join(&cfg.out_dir);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--release" | "--debug" => {}
            "--dry-run" => dry_run = true,
            "--out" | "--out-dir" | "-o" => {
                i += 1;
                let dir = args.get(i).ok_or("--out-dir 需要一个目录")?;
                out_root = root.join(dir);
            }
            other => {
                return Err(format!(
                    "未知参数 `{other}`（cargo pkg wasm --help 看用法）"
                ));
            }
        }
        i += 1;
    }
    let triple = "wasm32-unknown-unknown";
    let wasm = root
        .join("target")
        .join(triple)
        .join(profile)
        .join(format!("{}.wasm", cfg.lib));
    let out = out_root.join("web");
    let release = if profile == "release" {
        vec!["--release"]
    } else {
        Vec::new()
    };
    if dry_run {
        println!(
            "构建：cargo build --target {triple} --lib{}",
            release.iter().map(|a| format!(" {a}")).collect::<String>()
        );
        println!(
            "绑定：wasm-bindgen --target web --no-typescript --out-dir {} {}",
            out.display(),
            wasm.display()
        );
        println!("产物：{}", out.join("index.html").display());
        return Ok(());
    }
    let version = wasm_bindgen_version(root)?;
    if !installed_rustup_targets()?.iter().any(|t| t == triple) {
        return Err(format!(
            "缺少 Rust 目标 {triple}：rustup target add {triple}"
        ));
    }
    if !in_path("wasm-bindgen") {
        return Err(format!(
            "缺少 wasm-bindgen（版本须与依赖一致）：cargo install wasm-bindgen-cli --version {version} --locked"
        ));
    }
    let template = root.join(&cfg.paths.web_template);
    if !template.is_file() {
        return Err(format!(
            "缺少 Web 模板 {}（在 rune.toml 的 [rune-pkg] web_template 指定）",
            template.display()
        ));
    }
    let mut build = vec![
        "build".to_string(),
        "--target".to_string(),
        triple.to_string(),
    ];
    build.push("--lib".to_string());
    build.extend(release.iter().map(|s| s.to_string()));
    run_env("cargo", &build, root, &[])?;
    if !wasm.is_file() {
        return Err(format!("未生成 {}", wasm.display()));
    }
    let _ = fs::remove_dir_all(&out);
    fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let out_arg = out.to_string_lossy().into_owned();
    let wasm_arg = wasm.to_string_lossy().into_owned();
    run(
        "wasm-bindgen",
        &[
            "--target",
            "web",
            "--no-typescript",
            "--out-dir",
            &out_arg,
            &wasm_arg,
        ],
        root,
    )?;
    let html = fs::read_to_string(&template).map_err(|e| format!("{}: {e}", template.display()))?;
    fs::write(out.join("index.html"), rewrite_web_entry(&html, &cfg.lib))
        .map_err(|e| e.to_string())?;
    // 字体目录可选：有就整份拷到 index.html 旁边，没有就交给浏览器回退。
    let fonts = root.join(&cfg.paths.web_fonts);
    if fonts.is_dir() {
        copy_tree(&fonts, &out)?;
    }
    println!("==> {}", out.join("index.html").display());
    println!("==> {}", out.join(format!("{}_bg.wasm", cfg.lib)).display());
    Ok(())
}

/// `wasm-bindgen` CLI 必须与依赖同版本；版本从 Cargo.lock 取，不写死。
pub(crate) fn wasm_bindgen_version(root: &Path) -> Result<String, String> {
    let lock = read_text(root, "Cargo.lock")?;
    wasm_bindgen_version_in(&lock).ok_or_else(|| "Cargo.lock 里没有 wasm-bindgen".to_string())
}

/// 只认包名完全相等的 `wasm-bindgen`，不误取 `wasm-bindgen-backend`。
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

/// 模板里的入口脚本名：兼容旧模板的 `./ander.js`，新模板用 `./%LIB%.js`。
pub(crate) fn rewrite_web_entry(html: &str, lib: &str) -> String {
    let target = format!("./{lib}.js");
    html.replace("./ander.js", &target)
        .replace("./%LIB%.js", &target)
}
