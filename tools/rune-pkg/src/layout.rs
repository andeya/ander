//! 产物规范：`<out>/<platform>/`、`manifest.json` 与 `--out-dir` 归一化。
//!
//! 目录与清单是 rune-pkg 的稳定契约；平台内的文件名保持 Rune 上游/操作系统约定
//! （`.app`、`.deb`、`.apk` 等改了会破坏安装器），清单负责给出统一索引。

use std::fs;
use std::path::{Path, PathBuf};

use crate::prelude::*;

/// 一次平台打包的输出位置。
pub(crate) struct Layout {
    base: PathBuf,
    /// `<base>/<platform.dir()>`
    dir: PathBuf,
    platform: Platform,
    profile: &'static str,
}

impl Layout {
    pub(crate) fn new(
        root: &Path,
        cfg: &Config,
        platform: Platform,
        out_dir: Option<&str>,
        profile: &'static str,
    ) -> Self {
        let base = root.join(out_dir.unwrap_or(&cfg.out_dir));
        let dir = base.join(platform.dir());
        Self {
            base,
            dir,
            platform,
            profile,
        }
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// 真产物落盘后调用：写平台清单，并把本次运行写成根清单。
    /// `--dry-run` 不应调用；没有目录时静默跳过（某些平台只接受上游输出名）。
    pub(crate) fn record(&self, cfg: &Config) -> Result<(), String> {
        if !self.dir.is_dir() {
            return Ok(());
        }
        let artifacts = scan(&self.dir)?;
        let json = platform_manifest(cfg, self.platform, self.profile, &artifacts);
        fs::write(self.dir.join("manifest.json"), json)
            .map_err(|e| format!("{}/manifest.json: {e}", self.dir.display()))?;
        write_root_manifest(&self.base, cfg, &[(self.platform, self.profile)])
    }
}

/// 全部成功（或部分成功）后聚合根清单；平台清单由各平台自己写。
pub(crate) fn write_root_manifest(
    base: &Path,
    cfg: &Config,
    platforms: &[(Platform, &'static str)],
) -> Result<(), String> {
    let mut entries = String::new();
    for (platform, profile) in platforms {
        let dir = base.join(platform.dir());
        if !dir.is_dir() {
            continue;
        }
        let artifacts = scan(&dir)?;
        if !entries.is_empty() {
            entries.push_str(",\n");
        }
        entries.push_str(&platform_entry_json(platform, profile, &artifacts, 4));
    }
    let json = format!(
        "{{\n  \"schema\": {},\n  \"package\": \"{}\",\n  \"version\": \"{}\",\n  \
         \"platforms\": [\n{}\n  ]\n}}\n",
        SCHEMA,
        json_escape(&cfg.package),
        json_escape(&cfg.version),
        entries
    );
    fs::write(base.join("manifest.json"), json)
        .map_err(|e| format!("{}/manifest.json: {e}", base.display()))?;
    Ok(())
}

const SCHEMA: u32 = 1;

fn platform_manifest(
    cfg: &Config,
    platform: Platform,
    profile: &str,
    artifacts: &[(String, u64)],
) -> String {
    format!(
        "{{\n  \"schema\": {},\n  \"package\": \"{}\",\n  \"version\": \"{}\",\n{}\n}}\n",
        SCHEMA,
        json_escape(&cfg.package),
        json_escape(&cfg.version),
        entry_fields(platform, profile, artifacts, 2)
    )
}

fn platform_entry_json(
    platform: &Platform,
    profile: &str,
    artifacts: &[(String, u64)],
    spaces: usize,
) -> String {
    format!(
        "{}{{\n{}\n{}}}",
        " ".repeat(spaces),
        entry_fields(*platform, profile, artifacts, spaces + 2),
        " ".repeat(spaces)
    )
}

fn entry_fields(
    platform: Platform,
    profile: &str,
    artifacts: &[(String, u64)],
    spaces: usize,
) -> String {
    let pad = " ".repeat(spaces);
    format!(
        "{pad}\"platform\": \"{}\",\n{pad}\"profile\": \"{}\",\n{pad}\"path\": \"{}\",\n\
         {pad}\"artifacts\": [\n{}\n{pad}]",
        platform.id(),
        profile,
        platform.dir(),
        artifact_lines(artifacts, spaces + 2)
    )
}

fn artifact_lines(artifacts: &[(String, u64)], spaces: usize) -> String {
    let pad = " ".repeat(spaces);
    artifacts
        .iter()
        .map(|(path, bytes)| {
            format!(
                "{pad}{{\"path\": \"{}\", \"bytes\": {bytes}}}",
                json_escape(path)
            )
        })
        .collect::<Vec<_>>()
        .join(",\n")
}

/// 产物顶层条目（目录递归求和），跳过清单本身与 dmg staging。
pub(crate) fn scan(dir: &Path) -> Result<Vec<(String, u64)>, String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "manifest.json" || name == "dmg-stage" {
            continue;
        }
        let path = entry.path();
        let bytes = if path.is_dir() {
            tree_size(&path)?
        } else {
            entry.metadata().map_err(|e| e.to_string())?.len()
        };
        out.push((name, bytes));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

fn tree_size(dir: &Path) -> Result<u64, String> {
    let mut total = 0;
    for entry in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        total += if path.is_dir() {
            tree_size(&path)?
        } else {
            entry.metadata().map_err(|e| e.to_string())?.len()
        };
    }
    Ok(total)
}

fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// 从参数里取出输出根目录，返回其余参数。`-o/--out/--out-dir` 只影响目录，
/// 由 Layout 统一追加给上游，避免各平台各认一套。
pub(crate) fn take_out(args: &[String]) -> Result<(Vec<String>, Option<String>), String> {
    let mut rest = Vec::with_capacity(args.len());
    let mut out = None;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let inline = ["--out-dir=", "--out=", "-o="]
            .iter()
            .find_map(|prefix| arg.strip_prefix(prefix));
        if let Some(value) = inline {
            if out.replace(value.to_string()).is_some() {
                return Err("--out-dir 只能给一次".into());
            }
            i += 1;
            continue;
        }
        if matches!(arg.as_str(), "-o" | "--out" | "--out-dir") {
            let value = args
                .get(i + 1)
                .ok_or_else(|| format!("{arg} 需要一个目录"))?;
            if out.replace(value.clone()).is_some() {
                return Err("--out-dir 只能给一次".into());
            }
            i += 2;
            continue;
        }
        rest.push(arg.clone());
        i += 1;
    }
    Ok((rest, out))
}
