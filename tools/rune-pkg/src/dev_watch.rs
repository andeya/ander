//! `--watch` for `ios run` / `android run`: a 1 s poll over `(path, len, mtime)` stamps.
//!
//! No filesystem-events dependency and no signal handlers: the lists are small (source
//! files, templates, manifests), and a poll cannot miss a change the OS forgot to report.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const DIRS: [&str; 3] = ["src", "assets", "packaging"];
const FILES: [&str; 4] = ["Cargo.toml", "Cargo.lock", "rune.toml", "build.rs"];

/// All stamps under the watched roots, sorted so two scans compare element by element.
pub(crate) fn watch_stamps(root: &Path) -> Result<Vec<(PathBuf, u64, u64)>, String> {
    let mut stamps = Vec::new();
    for rel in DIRS {
        let dir = root.join(rel);
        if dir.is_dir() {
            walk(&dir, &mut stamps)?;
        }
    }
    for rel in FILES {
        if let Some(stamp) = stamp(&root.join(rel)) {
            stamps.push(stamp);
        }
    }
    stamps.sort();
    Ok(stamps)
}

fn walk(dir: &Path, stamps: &mut Vec<(PathBuf, u64, u64)>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        if matches!(
            name.to_str(),
            Some("target" | ".git" | "dist" | "node_modules")
        ) {
            continue;
        }
        let path = entry.path();
        let file_type = entry.file_type().map_err(|e| e.to_string())?;
        if file_type.is_dir() {
            walk(&path, stamps)?;
        } else if let Some(stamp) = stamp(&path) {
            stamps.push(stamp);
        }
    }
    Ok(())
}

fn stamp(path: &Path) -> Option<(PathBuf, u64, u64)> {
    let meta = fs::metadata(path).ok()?;
    // Second granularity is enough for a human edit, and mixed-precision timestamps
    // would make equality checks flaky on some filesystems.
    let mtime = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs());
    Some((path.to_path_buf(), meta.len(), mtime))
}

/// Paths added, removed, or changed between two scans.
pub(crate) fn changed_files(
    before: &[(PathBuf, u64, u64)],
    after: &[(PathBuf, u64, u64)],
) -> Vec<PathBuf> {
    let old: HashMap<&Path, (u64, u64)> = before
        .iter()
        .map(|(path, len, mtime)| (path.as_path(), (*len, *mtime)))
        .collect();
    let new: HashMap<&Path, (u64, u64)> = after
        .iter()
        .map(|(path, len, mtime)| (path.as_path(), (*len, *mtime)))
        .collect();
    let mut changed = Vec::new();
    for (path, stamp) in &new {
        if old.get(*path) != Some(stamp) {
            changed.push(path.to_path_buf());
        }
    }
    for path in old.keys() {
        if !new.contains_key(*path) {
            changed.push(path.to_path_buf());
        }
    }
    changed.sort();
    changed
}
