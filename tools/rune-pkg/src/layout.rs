//! Artifact layout: normalizing `<out>/<platform>/`, `manifest.json`, and `--out-dir`.
//!
//! Directories and manifests are rune-pkg's stable contract; per-platform file names
//! keep Rune upstream/OS conventions (changing `.app`, `.deb`, `.apk` etc. would break
//! installers), and the manifest provides the unified index.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use crate::prelude::*;

/// Output location for one platform's packaging run.
pub(crate) struct Layout {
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
            dir,
            platform,
            profile,
        }
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// Recreate this platform's directory for a fresh run. A directory without a
    /// previous rune-pkg manifest is not ours to delete: `-o .` would otherwise wipe
    /// a user's own `ios/` or `web/` directory.
    pub(crate) fn prepare(&self) -> Result<(), String> {
        if self.dir.is_dir() {
            let ours = self.dir.join("manifest.json").is_file();
            let non_empty = fs::read_dir(&self.dir)
                .map_err(|e| format!("{}: {e}", self.dir.display()))?
                .next()
                .is_some();
            if non_empty && !ours {
                return Err(format!(
                    "refusing to delete {}: it has no rune-pkg manifest (choose a fresh --out-dir)",
                    self.dir.display()
                ));
            }
            fs::remove_dir_all(&self.dir).map_err(|e| format!("{}: {e}", self.dir.display()))?;
        }
        fs::create_dir_all(&self.dir).map_err(|e| format!("{}: {e}", self.dir.display()))
    }

    /// Called after real artifacts are written: writes this platform's manifest.
    /// The root manifest belongs to `all`; a single-platform run must not replace the
    /// aggregate with a one-entry summary. `--dry-run` must not call this; when the
    /// directory is absent it is skipped silently (some platforms only accept the
    /// upstream output name).
    pub(crate) fn record(&self, cfg: &Config) -> Result<(), String> {
        if !self.dir.is_dir() {
            return Ok(());
        }
        let artifacts = scan(&self.dir)?;
        let json = platform_manifest(cfg, self.platform, self.profile, &artifacts);
        fs::write(self.dir.join("manifest.json"), json)
            .map_err(|e| format!("{}/manifest.json: {e}", self.dir.display()))?;
        Ok(())
    }
}

/// Aggregates the root manifest after `all`; platform manifests are written by each
/// platform, and single-platform commands leave the root summary alone.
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
        entries.push_str(&platform_entry_json(*platform, profile, &artifacts, 4));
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
    platform: Platform,
    profile: &str,
    artifacts: &[(String, u64)],
    spaces: usize,
) -> String {
    format!(
        "{}{{\n{}\n{}}}",
        " ".repeat(spaces),
        entry_fields(platform, profile, artifacts, spaces + 2),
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

/// Top-level artifact entries (directory sizes summed recursively), skipping the
/// manifest itself and dmg staging.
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
        let bytes = if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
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
        total += if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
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
            c if c.is_control() => {
                write!(&mut out, "\\u{:04x}", c as u32)
                    .expect("writing a JSON escape to a String cannot fail");
            }
            c => out.push(c),
        }
    }
    out
}

/// Extracts the output root directory from the arguments and returns the rest.
/// `-o/--out/--out-dir` affects only the directory; Layout appends it uniformly for
/// upstream so each platform does not invent its own variant.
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
            if value.is_empty() {
                return Err(format!("{arg} needs a directory"));
            }
            if out.replace(value.to_string()).is_some() {
                return Err("--out-dir can only be given once".into());
            }
            i += 1;
            continue;
        }
        if matches!(arg.as_str(), "-o" | "--out" | "--out-dir") {
            let value = args
                .get(i + 1)
                .ok_or_else(|| format!("{arg} needs a directory"))?;
            if value.starts_with("--") {
                return Err(format!(
                    "{arg} needs a directory, found another flag `{value}`"
                ));
            }
            if out.replace(value.clone()).is_some() {
                return Err("--out-dir can only be given once".into());
            }
            i += 2;
            continue;
        }
        rest.push(arg.clone());
        i += 1;
    }
    Ok((rest, out))
}
