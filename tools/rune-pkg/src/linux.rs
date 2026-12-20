//! Linux：zigbuild 交叉、deb 命名与产物路径。

use std::fs;
use std::path::Path;

use crate::prelude::*;

/// Linux：Linux 主机直跑，其它主机先 zigbuild 出 ELF 再让 rune 打包。
pub(crate) fn linux(root: &Path, args: &[String]) -> Result<(), String> {
    let profile = profile_of(args)?;
    let target_given = args
        .iter()
        .any(|a| a == "--target" || a.starts_with("--target="));
    let mut target = required_value(args, "--target")?.map(str::to_owned);
    let cross = !cfg!(target_os = "linux");
    if cross {
        if target.is_none() {
            target = Some(linux_triple_for(std::env::consts::ARCH).to_string());
        }
        let triple = target.as_deref().unwrap_or_default();
        if !triple.contains("-linux-") {
            return Err(format!("--target {triple} 不是 Linux 目标"));
        }
    }
    let mut argv = vec!["bundle".to_string()];
    argv.extend(linux_formats(args));
    argv.extend(args.iter().filter(|a| *a != "--release").cloned());
    if cross && !target_given {
        argv.push("--target".into());
        argv.push(target.clone().unwrap_or_default());
    }
    // rune.toml 的图标/分类是 macOS 的 .icns 与 UTI；Linux 桌面要 png/svg 与 FreeDesktop 分类。
    if !args
        .iter()
        .any(|a| a == "--icon" || a.starts_with("--icon="))
    {
        argv.push("--icon".into());
        argv.push("assets/icon.svg".into());
    }
    if !args
        .iter()
        .any(|a| a == "--category" || a.starts_with("--category="))
    {
        argv.push("--category".into());
        argv.push("Utility".into());
    }
    let arch = target
        .as_deref()
        .and_then(target_arch)
        .or_else(|| Some(std::env::consts::ARCH).filter(|a| deb_arch(a).is_some()))
        .ok_or_else(|| "Rune 的 deb 只支持 x86_64 / aarch64".to_string())?;
    if args.iter().any(|a| a == "--dry-run") {
        println!("命令：rune {}", argv.join(" "));
        if cross {
            println!(
                "跨平台：cargo zigbuild {}--target {}",
                if matches!(profile, Profile::Release) {
                    "--release "
                } else {
                    ""
                },
                target.as_deref().unwrap_or_default()
            );
        }
        if linux_wants_deb(args) {
            let out_dir = linux_out_dir(args).unwrap_or_else(|| "dist".to_string());
            println!(
                "预计产物：{out_dir}/{}（目录取 rune.toml 的 [bundle] out_dir，-o 可覆盖）",
                deb_artifact_name(root, arch)?
            );
        }
        return Ok(());
    }
    if cross
        && !args
            .iter()
            .any(|a| a == "--bin-path" || a.starts_with("--bin-path="))
    {
        let triple = target.as_deref().unwrap_or_default();
        let bin = build_linux_cross(root, triple, profile.dir())?;
        argv.push("--bin-path".into());
        argv.push(bin);
    }
    rune(root, &argv, &[])?;
    let out_dir = linux_out_dir(args).unwrap_or_else(|| "dist".to_string());
    let dir = root.join(&out_dir);
    if linux_wants_deb(args) {
        let deb = dir.join(deb_artifact_name(root, arch)?);
        if deb.is_file() {
            println!("==> {}", deb.display());
        } else {
            println!("==> 产物在 {}（rune 输出为准）", dir.display());
        }
    }
    Ok(())
}

/// 默认只出 deb（不依赖 appimagetool）；`--format appimage` 时不要报一个不存在的 deb 路径。
pub(crate) fn linux_wants_deb(args: &[String]) -> bool {
    if !linux_formats(args).is_empty() {
        return true;
    }
    let mut deb = false;
    let mut i = 0;
    while i < args.len() {
        let value = if let Some(value) = args[i].strip_prefix("--format=") {
            Some(value)
        } else if args[i] == "--format" {
            i += 1;
            args.get(i).map(String::as_str)
        } else {
            None
        };
        if let Some(value) = value {
            deb |= value.split(',').any(|fmt| fmt.trim() == "deb");
        }
        i += 1;
    }
    deb
}

/// Linux 的 `-o/--out-dir` 覆盖；没给就用 `rune.toml` 里的 `dist`。
pub(crate) fn linux_out_dir(args: &[String]) -> Option<String> {
    required_value(args, "--out-dir")
        .ok()
        .flatten()
        .or_else(|| required_value(args, "-o").ok().flatten())
        .map(str::to_owned)
}

/// 跨平台打 Linux 包要先 `cargo zigbuild` 出 ELF，再让 rune 直接打包这份二进制。
pub(crate) fn build_linux_cross(
    root: &Path,
    triple: &str,
    profile: &str,
) -> Result<String, String> {
    if !in_path("zig") {
        return Err(
            "跨平台打 Linux 包需要 zig：brew install zig（或 pip install ziglang 后把 zig 放进 PATH）"
                .into(),
        );
    }
    if !in_path("cargo-zigbuild") {
        return Err("缺少 cargo-zigbuild：cargo install cargo-zigbuild --locked".into());
    }
    let mut args = vec!["zigbuild".to_string(), "--bin".into(), "ander".into()];
    args.extend(["--target".to_string(), triple.to_string()]);
    if profile == "release" {
        args.push("--release".into());
    }
    run_env("cargo", &args, root, &[])?;
    Ok(format!("target/{triple}/{profile}/ander"))
}

/// `rune bundle --format deb` 的产物名：`<包名>_<版本>_<deb 架构>.deb`。
pub(crate) fn deb_artifact_name(root: &Path, arch: &str) -> Result<String, String> {
    let text = fs::read_to_string(root.join("Cargo.toml")).map_err(|e| e.to_string())?;
    let package = package_key(&text, "name").ok_or("Cargo.toml 的 [package] 段里没有 name")?;
    let version =
        package_key(&text, "version").ok_or("Cargo.toml 的 [package] 段里没有 version")?;
    deb_file_name(&package, &version, arch).ok_or_else(|| format!("Rune 的 deb 不支持 {arch} 架构"))
}

/// 非 Linux 主机默认交叉到与宿主机同架构的 Linux 目标。
pub(crate) fn linux_triple_for(arch: &str) -> &'static str {
    match arch {
        "aarch64" => "aarch64-unknown-linux-gnu",
        _ => "x86_64-unknown-linux-gnu",
    }
}

/// 目标 triple 的 CPU 部分（只认 Rune 能出 deb 的两个）。
pub(crate) fn target_arch(triple: &str) -> Option<&'static str> {
    match triple.split('-').next()? {
        "x86_64" => Some("x86_64"),
        "aarch64" => Some("aarch64"),
        _ => None,
    }
}

pub(crate) fn deb_file_name(package: &str, version: &str, arch: &str) -> Option<String> {
    let arch = deb_arch(arch)?;
    Some(format!("{}_{version}_{arch}.deb", deb_name(package)))
}

/// Rune 只给 x86_64 / aarch64 出 deb，架构名按 Debian 的叫法。
pub(crate) fn deb_arch(arch: &str) -> Option<&'static str> {
    match arch {
        "x86_64" => Some("amd64"),
        "aarch64" => Some("arm64"),
        _ => None,
    }
}

/// 与 `rune bundle` 的 `debian_package_name` 同一规则：小写，只留字母数字与 `+.-`。
pub(crate) fn deb_name(raw: &str) -> String {
    let mapped: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-') {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = mapped.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    match trimmed.len() {
        0 => "rune-app".to_string(),
        1 => format!("rune-{trimmed}"),
        _ => trimmed.to_string(),
    }
}

pub(crate) fn linux_formats(args: &[String]) -> Vec<String> {
    if args
        .iter()
        .any(|a| a == "--format" || a.starts_with("--format="))
    {
        return Vec::new();
    }
    vec!["--format".into(), "deb".into()]
}
