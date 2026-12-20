//! Locate or install the `rune` CLI at the same rev as Cargo.toml, and forward arguments.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::prelude::*;

// ---------------------------------------------------------------- Rune CLI

/// A `rune` at the same rev as the Cargo.toml dependency; install it from the cargo git
/// checkout on demand when missing. Installs into `target/rune-cli` in the repo, so it
/// does not depend on PATH or pollute the user's `~/.cargo/bin`.
pub(crate) fn rune_cli(root: &Path) -> Result<PathBuf, String> {
    // Resolve only once per run: each platform step in `all` calls this.
    static CACHE: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    CACHE.get_or_init(|| resolve_rune_cli(root)).clone()
}

fn resolve_rune_cli(root: &Path) -> Result<PathBuf, String> {
    let pinned = pinned_rev(root).ok();
    let dir = root.join("target/rune-cli");
    let bin = dir
        .join("bin")
        .join(if cfg!(windows) { "rune.exe" } else { "rune" });
    let cached = cached_install(&bin, &dir, pinned.as_deref());
    let explicit = env::var_os("RUNE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let explicit_given = explicit.is_some();
    let from_path = which("rune").filter(|path| match (&pinned, command_version(path)) {
        (Some(rev), Some(version)) if !version_has_rev(&version, rev) => {
            eprintln!("!! rune in PATH does not match the project rev ({version}, project {rev}); using the matching version");
            false
        }
        _ => true,
    });

    match locate_rune(explicit, from_path, &cached) {
        Ok(found) => return Ok(found),
        // A bad RUNE value is a configuration error; do not silently fall back to another version.
        Err(why) if explicit_given => return Err(why),
        Err(_) => {}
    }
    let Some(rev) = pinned else {
        return Err(
            "could not find rune: set RUNE=<rune executable>, or put rune on PATH (cargo install rune-cli)"
                .into(),
        );
    };

    let src = rune_cli_src(root)?;
    println!(
        "+ cargo install --path {} --root {} (rev {}, about 1-2 minutes)",
        src.display(),
        dir.display(),
        &rev[..rev.len().min(12)]
    );
    let src = src.to_string_lossy().into_owned();
    let dest = dir.to_string_lossy().into_owned();
    run(
        "cargo",
        &["install", "--path", &src, "--locked", "--root", &dest],
        root,
    )?;

    if !bin.is_file() {
        return Err(format!("still cannot find {} after install", bin.display()));
    }
    let stamp = dir.join("REV");
    fs::write(&stamp, format!("{rev}\n")).map_err(|e| e.to_string())?;
    Ok(bin)
}

fn cached_install(bin: &Path, dir: &Path, pinned: Option<&str>) -> PathBuf {
    let stamp = dir.join("REV");
    let current = fs::read_to_string(stamp).ok();
    let matches = match pinned {
        Some(rev) => current.as_deref().map(str::trim) == Some(rev),
        None => bin.is_file(),
    };
    if bin.is_file() && matches {
        bin.to_path_buf()
    } else {
        PathBuf::new()
    }
}

/// Selection order: `RUNE` > PATH (matching rev) > the per-rev cache installed in the project > install.
pub(crate) fn locate_rune(
    explicit: Option<PathBuf>,
    from_path: Option<PathBuf>,
    cached: &Path,
) -> Result<PathBuf, String> {
    if let Some(path) = explicit {
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!(
            "the file RUNE points to does not exist: {}",
            path.display()
        ));
    }
    if let Some(path) = from_path {
        return Ok(path);
    }
    if cached.is_file() {
        return Ok(cached.to_path_buf());
    }
    Err("could not find rune".into())
}

pub(crate) fn version_has_rev(output: &str, rev: &str) -> bool {
    let short = &rev[..rev.len().min(12)];
    output.contains(&format!("({short}"))
}

fn command_version(program: &Path) -> Option<String> {
    let out = std::process::Command::new(program)
        .arg("--version")
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The executable on PATH; no version check.
pub(crate) fn which(program: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    env::split_paths(&path).find_map(|dir| find_in_dir(&dir, program))
}

/// The Rune rev pinned in `Cargo.toml`.
pub(crate) fn pinned_rev(root: &Path) -> Result<String, String> {
    let text = fs::read_to_string(root.join("Cargo.toml")).map_err(|e| e.to_string())?;
    let anchor = text
        .find("anomalyco/rune")
        .ok_or_else(|| "Cargo.toml has no anomalyco/rune dependency".to_string())?;
    let rest = &text[anchor..];
    // Cargo accepts both quote styles; keep the search textual rather than pulling in a
    // TOML parser, but accept either spelling of the value.
    let (start, quote) = [("rev = \"", '"'), ("rev = '", '\'')]
        .into_iter()
        .find_map(|(key, quote)| rest.find(key).map(|at| (at + key.len(), quote)))
        .ok_or_else(|| "Rune dependency has no `rev = \"...\"`".to_string())?;
    let len = rest[start..]
        .find(quote)
        .ok_or_else(|| "rev value has no closing quote".to_string())?;
    Ok(rest[start..start + len].to_string())
}

/// The `rune-cli` package directory for this rev in cargo's git checkouts.
pub(crate) fn rune_cli_src(root: &Path) -> Result<PathBuf, String> {
    let rev = pinned_rev(root)?;
    let cargo_home = cargo_home()
        .ok_or("no CARGO_HOME, HOME, or USERPROFILE available, cannot locate the Rune source")?;
    let checkouts = cargo_home.join("git/checkouts");

    let entries = fs::read_dir(&checkouts).map_err(|e| {
        format!(
            "{} (run `cargo fetch` first to pull the Rune source): {e}",
            checkouts.display()
        )
    })?;
    // cargo truncates checkout directory names to a 7-char short rev (e.g. 981ce4a); match by prefix here.
    let short = &rev[..rev.len().min(7)];
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with("rune-") {
            continue;
        }
        let Ok(revisions) = fs::read_dir(entry.path()) else {
            continue;
        };
        for revision in revisions.flatten() {
            let name = revision.file_name().to_string_lossy().into_owned();
            if name != rev && !name.starts_with(short) {
                continue;
            }
            let dir = revision.path().join("crates/rune-cli");
            if dir.join("Cargo.toml").is_file() {
                return Ok(dir);
            }
        }
    }
    Err(format!(
        "no Rune source for rev {rev} in {}: run `cargo fetch` first",
        checkouts.display()
    ))
}

pub(crate) fn rune(root: &Path, args: &[String], envs: &[(&str, String)]) -> Result<(), String> {
    let bin = rune_cli(root)?;
    run_env(&bin.to_string_lossy(), args, root, envs)
}
