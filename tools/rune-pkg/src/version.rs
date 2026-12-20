//! 版本号唯一来源同步：Cargo.toml → plist / AndroidManifest。

use std::fs;
use std::path::Path;

use crate::prelude::*;

// ---------------------------------------------------------------- 版本号

/// `version` 是唯一的版本来源：Cargo.toml。其余清单只被同步，不被手工编辑。
/// macOS 的 Info.plist 由 `rune bundle` 现场生成，所以不在这里同步。
pub(crate) fn version(root: &Path, args: &[String]) -> Result<(), String> {
    let Some(next) = args.first() else {
        let now = cargo_version(root)?;
        println!("当前版本 {now}（versionCode {}）", version_code(&now)?);
        return Ok(());
    };
    if let Some(extra) = args.get(1) {
        return Err(format!("只接受一个版本号，多余的参数：{extra}"));
    }
    let parts: Vec<&str> = next.split('.').collect();
    if parts.len() != 3 || parts.iter().any(|p| p.parse::<u32>().is_err()) {
        return Err(format!("版本号要写成 X.Y.Z：{next}"));
    }
    let code = version_code(next)?;
    let changed = sync_version(root, next)?;
    if changed.is_empty() {
        println!("版本已是 {next}（versionCode {code}），文件未改动");
    } else {
        println!(
            "版本 → {next}（versionCode {code}）：{}",
            changed.join("、")
        );
    }
    Ok(())
}

/// 把版本号写进三个清单，返回真正改过的文件。
pub(crate) fn sync_version(root: &Path, next: &str) -> Result<Vec<&'static str>, String> {
    let code = version_code(next)?;
    let mut changed = Vec::new();
    sync_cargo_version(root, next, &mut changed)?;
    sync_plist_version(root, next, &code, &mut changed)?;
    sync_android_version(root, next, &code, &mut changed)?;
    Ok(changed)
}

pub(crate) fn sync_cargo_version(
    root: &Path,
    next: &str,
    changed: &mut Vec<&'static str>,
) -> Result<(), String> {
    sync_file(root, "Cargo.toml", changed, |text| {
        set_cargo_version(text, next)
    })
}

pub(crate) fn sync_plist_version(
    root: &Path,
    next: &str,
    code: &u32,
    changed: &mut Vec<&'static str>,
) -> Result<(), String> {
    sync_file(root, "packaging/ios/Info.plist", changed, |text| {
        let text = set_plist_string(text, "CFBundleShortVersionString", next);
        Ok(set_plist_string(
            &text,
            "CFBundleVersion",
            &code.to_string(),
        ))
    })
}

pub(crate) fn sync_android_version(
    root: &Path,
    next: &str,
    code: &u32,
    changed: &mut Vec<&'static str>,
) -> Result<(), String> {
    sync_file(
        root,
        "packaging/android/AndroidManifest.xml",
        changed,
        |text| {
            let text = set_xml_attr(text, "android:versionCode", &code.to_string())?;
            set_xml_attr(&text, "android:versionName", next)
        },
    )
}

/// 读清单 → 改文本 → 内容变了才写回；三个清单只在「改哪几行」上不同。
pub(crate) fn sync_file(
    root: &Path,
    file: &'static str,
    changed: &mut Vec<&'static str>,
    transform: impl FnOnce(&str) -> Result<String, String>,
) -> Result<(), String> {
    let path = root.join(file);
    let text = fs::read_to_string(&path).map_err(|err| format!("{file}: {err}"))?;
    let text = transform(&text)?;
    write_if_changed(&path, &text, file, changed)
}

/// 内容没变就不写：重写未变的文件会把 mtime 推新，下一次 `cargo build` 整棵重编。
pub(crate) fn write_if_changed(
    path: &Path,
    text: &str,
    label: &'static str,
    changed: &mut Vec<&'static str>,
) -> Result<(), String> {
    if fs::read_to_string(path).is_ok_and(|old| old == text) {
        return Ok(());
    }
    fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    changed.push(label);
    Ok(())
}

/// 只改 `[package]` 段里的 `version` 行，依赖表里的版本号不动；其余字节原样保留。
pub(crate) fn set_cargo_version(text: &str, next: &str) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut section = "";
    let mut replaced = false;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with('[') {
            section = trimmed.trim_end().trim_matches(['[', ']']);
        }
        if section == "package"
            && !replaced
            && let Some((name, _)) = line.split_once('=')
            && name.trim() == "version"
        {
            let indent = &line[..line.len() - trimmed.len()];
            let newline = if line.ends_with('\n') { "\n" } else { "" };
            out.push_str(&format!("{indent}version = \"{next}\"{newline}"));
            replaced = true;
            continue;
        }
        out.push_str(line);
    }
    if replaced {
        Ok(out)
    } else {
        Err("Cargo.toml 的 [package] 段里没有 version".into())
    }
}

/// 0.1.0 → 100，与 scripts/lib.sh 的 `ander_version_code` 一致。
pub(crate) fn version_code(v: &str) -> Result<u32, String> {
    let mut it = v.split('.');
    let mut num = || -> Result<u32, String> {
        it.next()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| format!("版本号要写成 X.Y.Z：{v}"))
    };
    Ok(num()? * 10_000 + num()? * 100 + num()?)
}

pub(crate) fn set_plist_string(text: &str, key: &str, value: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        out.push_str(line);
        out.push('\n');
        if line.trim() == format!("<key>{key}</key>")
            && let Some(old) = lines.next()
        {
            let indent: String = old.chars().take_while(|c| c.is_whitespace()).collect();
            out.push_str(&format!("{indent}<string>{value}</string>\n"));
        }
    }
    out
}

/// 把 `attr="..."` 的值换成 `value`，不依赖旧值（幂等）。
pub(crate) fn set_xml_attr(text: &str, attr: &str, value: &str) -> Result<String, String> {
    let needle = format!("{attr}=\"");
    let start = text
        .find(&needle)
        .ok_or_else(|| format!("清单里找不到 {attr}"))?
        + needle.len();
    let len = text[start..]
        .find('"')
        .ok_or_else(|| format!("{attr} 的值没有闭合引号"))?;
    Ok(format!(
        "{}{}{}",
        &text[..start],
        value,
        &text[start + len..]
    ))
}
