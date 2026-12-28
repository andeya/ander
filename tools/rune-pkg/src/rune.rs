//! Locate or install the `rune` CLI at the same rev as Cargo.toml, and forward arguments.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use crate::prelude::*;

// ---------------------------------------------------------------- Rune CLI

/// The commit `HEAD` points at in a git remote, if `git` can ask it.
///
/// Used by `init` to pin a new app to the newest Rune instead of whatever rev this
/// release of the tool happened to ship with. Offline or without `git` it returns
/// `None` and the caller keeps its bundled pin, so an installed tool still works
/// without a network.
pub(crate) fn latest_commit(url: &str) -> Option<String> {
    let out = Command::new("git")
        .args(["ls-remote", url, "HEAD"])
        // Never block on a credential prompt: an unreachable or private remote must
        // fall back, not hang `init`.
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let listing = String::from_utf8(out.stdout).ok()?;
    let hash = listing.split_whitespace().next()?;
    (hash.len() == 40 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| hash.to_ascii_lowercase())
}

/// A `rune` at the same rev as the Cargo.toml dependency; install it from the cargo git
/// checkout on demand when missing. Installs into `target/rune-cli` in the repo, so it
/// does not depend on PATH or pollute the user's `~/.cargo/bin`.
pub(crate) fn rune_cli(root: &Path) -> Result<PathBuf, String> {
    // Resolve only once per run: each platform step in `all` calls this.
    static CACHE: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    CACHE.get_or_init(|| resolve_rune_cli(root, true)).clone()
}

/// Resolve a rune that is already installed, never installing one: `--dry-run` promises
/// no writes, and `cargo install` writes the per-rev copy into `target/rune-cli`.
pub(crate) fn rune_cli_installed(root: &Path) -> Result<PathBuf, String> {
    resolve_rune_cli(root, false)
}

fn resolve_rune_cli(root: &Path, install: bool) -> Result<PathBuf, String> {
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
    if !install {
        return Err(format!(
            "`--dry-run` needs the rune CLI to compute the plan, but no rune for rev {} is \
             installed: set RUNE=<rune executable>, put rune on PATH, or install it once with \
             `cargo install --path <crates/rune-cli checkout> --root {}`",
            short_rev(&rev, 12),
            dir.display()
        ));
    }

    let src = rune_cli_src(root)?;
    println!(
        "+ cargo install --path {} --root {} (rev {}, about 1-2 minutes)",
        src.display(),
        dir.display(),
        short_rev(&rev, 12)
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

/// The per-rev copy in `target/rune-cli`, accepted when the `REV` stamp matches or, for an
/// install done by hand (`cargo install --path … --root target/rune-cli`), when the binary
/// itself reports the pinned rev. Without the second check a manual install is ignored and
/// `cargo install` runs again, printing `Replacing …` for a binary that was already correct.
fn cached_install(bin: &Path, dir: &Path, pinned: Option<&str>) -> PathBuf {
    if !bin.is_file() {
        return PathBuf::new();
    }
    let matches = match pinned {
        // A binary that reports a version is authoritative: a leftover stamp from another
        // rev must not make a replaced binary look current.
        Some(rev) => command_version(bin).map_or_else(
            || fs::read_to_string(dir.join("REV")).is_ok_and(|seen| seen.trim() == rev),
            |version| version_has_rev(&version, rev),
        ),
        None => true,
    };
    if matches {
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
    let short = short_rev(rev, 12);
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
    rev_in(&text)
        .ok_or_else(|| "Cargo.toml has no `anomalyco/rune` dependency with a rev".to_string())
}

/// The `rev` of the Rune dependency in a manifest, if that dependency has one.
///
/// Textual on purpose: the tool has no TOML parser, and Cargo accepts both quote styles.
/// The search is scoped to the dependency's own value — the inline table (which may span
/// lines) or the `[dependencies.rune]` body — so an unrelated `rev` from another crate,
/// a metadata URL, or a comment is never mistaken for the Rune pin.
pub(crate) fn rev_in(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut at = 0;
    while at < lines.len() {
        let header = table_header(lines[at]);
        if let Some(section) = header
            && is_rune_dependency_table(&section)
        {
            let end = (at + 1..lines.len())
                .find(|&next| table_header(lines[next]).is_some())
                .unwrap_or(lines.len());
            let body: String = lines[at + 1..end]
                .iter()
                .map(|line| code_part(line))
                .collect::<Vec<_>>()
                .join("\n");
            if let Some(rev) = rev_in_value(&body) {
                return Some(rev);
            }
            at = end;
            continue;
        }
        if let Some((value, next)) = inline_rune_value(&lines, at) {
            if let Some(rev) = rev_in_value(&value) {
                return Some(rev);
            }
            at = next;
            continue;
        }
        at += 1;
    }
    None
}

/// `[dependencies.rune]`-style tables, including target- and workspace-qualified ones.
fn is_rune_dependency_table(section: &str) -> bool {
    let Some((table, dep)) = section.rsplit_once('.') else {
        return false;
    };
    matches!(dep, "rune" | "rune-kit" | "rune-update")
        && (table == "dependencies" || table.ends_with(".dependencies"))
}

/// The value of `rune = { ... }` starting at `start`, following the table to its closing
/// brace even across lines. `None` for any other key, so unrelated dependencies are skipped.
fn inline_rune_value(lines: &[&str], start: usize) -> Option<(String, usize)> {
    let first = code_part(lines[start]);
    let eq = first.find('=')?;
    // The last segment names the dependency: `rune = …`, but also the dotted
    // `dependencies.rune = …` form that root-level manifests may use.
    let key = first[..eq].trim().trim_matches(['"', '\'']);
    if !matches!(
        key.split('.').next_back()?.trim().trim_matches(['"', '\'']),
        "rune" | "rune-kit" | "rune-update"
    ) {
        return None;
    }
    let open = first[eq..].find('{')? + eq;
    let mut value = String::new();
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    for (offset, line) in lines[start..].iter().enumerate() {
        let code = if offset == 0 {
            &first[open..]
        } else {
            code_part(line)
        };
        for ch in code.chars() {
            if let Some(active) = quote {
                if escaped {
                    escaped = false;
                } else if ch == '\\' && active == '"' {
                    escaped = true;
                } else if ch == active {
                    quote = None;
                }
                value.push(ch);
                continue;
            }
            match ch {
                '"' | '\'' => quote = Some(ch),
                '{' => depth += 1,
                '}' if depth == 0 => return None,
                '}' => depth -= 1,
                _ => {}
            }
            value.push(ch);
            if depth == 0 && ch == '}' {
                return Some((value, start + offset + 1));
            }
        }
    }
    None
}

/// The `rev` of one dependency value whose `git` URL is `anomalyco/rune`.
/// `anomalyco/rune-fork` and other neighbors do not match, and fields may come in any
/// order (`rev` before `git` is valid TOML).
fn rev_in_value(value: &str) -> Option<String> {
    if !is_rune_git_value(value) {
        return None;
    }
    rev_of(value)
}

/// Whether the value assigns a `git` URL that points at `anomalyco/rune`.
fn is_rune_git_value(value: &str) -> bool {
    let Some(anchor) = value.find("anomalyco/rune") else {
        return false;
    };
    let boundary = value[anchor + "anomalyco/rune".len()..].chars().next();
    if boundary.is_some_and(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_' | '/')) {
        return false;
    }
    // The URL must be the string that `git` was assigned: in `package = "…"` or a
    // comment the nearest preceding quote is not opened by a `git` key.
    let Some(open) = value[..anchor].rfind(['"', '\'']) else {
        return false;
    };
    let key: String = value[..open]
        .rsplit(['\n', ',', '{'])
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .collect();
    key == "git="
}

/// The first `rev` value in one dependency value, tolerating `rev="x"`, `rev = 'x'`,
/// and fields before or after it.
fn rev_of(value: &str) -> Option<String> {
    let mut rest = value;
    while let Some(at) = rest.find("rev") {
        let after = &rest[at + "rev".len()..];
        let key_end = rest[..at].chars().next_back();
        let key_next = after.chars().next();
        let boundary = |ch: char| !(ch.is_alphanumeric() || matches!(ch, '-' | '_'));
        let boundary = key_end.is_none_or(boundary) && key_next.is_none_or(boundary);
        if boundary && let Some(assigned) = after.trim_start().strip_prefix('=') {
            let assigned = assigned.trim_start();
            for quote in ['"', '\''] {
                if let Some(body) = assigned.strip_prefix(quote) {
                    if let Some(len) = body.find(quote) {
                        return Some(body[..len].to_string());
                    }
                    break;
                }
            }
        }
        rest = after;
    }
    None
}

/// The line up to a `#` comment, leaving quoted `#` characters as data.
fn code_part(line: &str) -> &str {
    let mut quote = None;
    let mut escaped = false;
    for (at, ch) in line.char_indices() {
        if let Some(active) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' && active == '"' {
                escaped = true;
            } else if ch == active {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '#' => return &line[..at],
            _ => {}
        }
    }
    line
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
    let short = short_rev(&rev, 7);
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

/// The pinned CLI's `--help` text for a subcommand, or the error when it has no such
/// command. Capabilities are probed, never assumed from a version number: Rune adds
/// flags between revs and a stale guess would forward an unknown flag.
/// `install: false` for a dry run: a missing CLI must not be installed just to probe it.
pub(crate) fn help_text(root: &Path, words: &[&str], install: bool) -> Result<String, String> {
    let bin = if install {
        rune_cli(root)?
    } else {
        rune_cli_installed(root)?
    };
    let mut args: Vec<&str> = words.to_vec();
    args.push("--help");
    let out = std::process::Command::new(&bin)
        .args(&args)
        .current_dir(root)
        .output()
        .map_err(|e| format!("failed to run {}: {e}", bin.display()))?;
    if !out.status.success() {
        return Err(format!(
            "`rune {} --help` exited with {}",
            words.join(" "),
            out.status
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Whether a `--help` text advertises a flag. The character after the flag must end the
/// token, so `--serial` does not match `--serial-number`.
pub(crate) fn help_lists(help: &str, flag: &str) -> bool {
    help.match_indices(flag).any(|(at, _)| {
        help[at + flag.len()..]
            .chars()
            .next()
            .is_none_or(|ch| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'))
    })
}

/// `--dry-run` reaches upstream unchanged (its dry run prints the real plan), but the CLI
/// itself is never installed on that path.
pub(crate) fn rune(root: &Path, args: &[String], envs: &[(&str, String)]) -> Result<(), String> {
    rune_with_env(root, args, envs, &[])
}

/// Like [`rune`], with inherited variables removed for the child.
pub(crate) fn rune_with_env(
    root: &Path,
    args: &[String],
    envs: &[(&str, String)],
    remove: &[&str],
) -> Result<(), String> {
    let bin = if has_exact_flag(args, "--dry-run") {
        rune_cli_installed(root)?
    } else {
        rune_cli(root)?
    };
    run_env_with(&bin.to_string_lossy(), args, root, envs, remove)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PINNED: &str = "12d3a1cf84400808fc11e4a1e84951d82df16f8c";

    fn temp_root(tag: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("ander-rune-pkg-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        root
    }

    #[cfg(unix)]
    #[test]
    fn an_unstamped_install_is_reused_when_the_binary_reports_the_rev() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_root("cache-unstamped");
        let dir = root.join("target/rune-cli");
        fs::create_dir_all(dir.join("bin")).unwrap();
        let bin = dir.join("bin/rune");
        fs::write(&bin, "#!/bin/sh\necho 'rune 0.0.1 (12d3a1cf8440)'\n").unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();

        // The documented manual install leaves no REV stamp; its version output still
        // identifies the rev, so a later command must not reinstall over it.
        assert_eq!(cached_install(&bin, &dir, Some(PINNED)), bin);
        assert_eq!(cached_install(&bin, &dir, None), bin);

        fs::write(&bin, "#!/bin/sh\necho 'rune 0.0.1 (deadbeef0000)'\n").unwrap();
        assert_eq!(
            cached_install(&bin, &dir, Some(PINNED)),
            PathBuf::new(),
            "a different rev must not be reused"
        );
        // A leftover stamp from the rev this binary replaced must not rescue it.
        fs::write(dir.join("REV"), format!("{PINNED}\n")).unwrap();
        assert_eq!(
            cached_install(&bin, &dir, Some(PINNED)),
            PathBuf::new(),
            "the binary's own version outranks a stale stamp"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_rev_stamp_is_enough_without_running_the_binary() {
        let root = temp_root("cache-stamped");
        let dir = root.join("target/rune-cli");
        fs::create_dir_all(dir.join("bin")).unwrap();
        let bin = dir.join("bin/rune");
        fs::write(&bin, "not a program").unwrap();
        fs::write(dir.join("REV"), format!("{PINNED}\n")).unwrap();
        assert_eq!(cached_install(&bin, &dir, Some(PINNED)), bin);
        assert_eq!(
            cached_install(&bin, &dir, Some("0123456789abcdef")),
            PathBuf::new(),
            "a stale stamp must not satisfy another rev"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
