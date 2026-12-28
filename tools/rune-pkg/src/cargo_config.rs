//! `.cargo/config.toml` support for `init`.
//!
//! Init owns two entries in that file: the Windows MSVC static-CRT `rustflags`
//! (without it a clean Windows 11 lacks `VCRUNTIME140.dll`) and the optional
//! `cargo pkg*` aliases. Everything else belongs to the user. The merge is
//! therefore structural and additive: existing tables, comments, values, and
//! unknown keys are preserved; only a missing flag pair or a missing alias key
//! is added.

use std::fs;
use std::path::Path;

use crate::prelude::*;

const TARGET: &str = "target.x86_64-pc-windows-msvc";
const TARGET_FLAGS: &str = "\"-C\", \"target-feature=+crt-static\"";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CargoConfigOutcome {
    Created,
    Updated,
    Unchanged,
}

impl CargoConfigOutcome {
    pub(crate) fn label(self, dry_run: bool) -> &'static str {
        match (self, dry_run) {
            (Self::Created, true) => "would write .cargo/config.toml",
            (Self::Created, false) => "wrote .cargo/config.toml",
            (Self::Updated, true) => "would update .cargo/config.toml",
            (Self::Updated, false) => "updated .cargo/config.toml",
            (Self::Unchanged, _) => "left .cargo/config.toml unchanged",
        }
    }
}

/// Add the init-owned entries to `.cargo/config.toml`, creating the file when absent.
///
/// Existing values win: a user alias is never overwritten, and a `rustflags`
/// array keeps its order and other flags. `--force` does not apply here because
/// this file has no generated template to restore.
pub(crate) fn ensure(root: &Path, dry_run: bool) -> Result<CargoConfigOutcome, String> {
    let path = root.join(".cargo/config.toml");
    let pkg = pkg_alias(root);
    match fs::read_to_string(&path) {
        Ok(text) => {
            let merged = merge(&text, &pkg)?;
            if merged == text {
                return Ok(CargoConfigOutcome::Unchanged);
            }
            if !dry_run {
                write(&path, &merged)?;
            }
            Ok(CargoConfigOutcome::Updated)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if !dry_run {
                write(&path, &template(&pkg))?;
            }
            Ok(CargoConfigOutcome::Created)
        }
        Err(err) => Err(format!(".cargo/config.toml: {err}")),
    }
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// A project that vendors this tool uses the local entry point; every other
/// project uses the installed subcommand.
fn pkg_alias(root: &Path) -> String {
    if root.join("tools/rune-pkg/Cargo.toml").is_file() {
        "run --quiet --manifest-path tools/rune-pkg/Cargo.toml --".to_string()
    } else {
        "rune-pkg".to_string()
    }
}

fn template(pkg: &str) -> String {
    let mut out = String::from(
        "# Windows static CRT: a clean Windows 11 has no VCRUNTIME140.dll. Without\n\
         # +crt-static the installer must carry the runtime, or double-clicking\n\
         # fails with 0xC0000135.\n\
         [target.x86_64-pc-windows-msvc]\n\
         rustflags = [\"-C\", \"target-feature=+crt-static\"]\n\
         \n\
         [alias]\n\
         # Optional shortcuts; `cargo rune-pkg <command>` works after installation.\n",
    );
    for (name, value) in alias_entries(pkg) {
        out.push_str(name);
        out.push_str(" = \"");
        out.push_str(&value);
        out.push_str("\"\n");
    }
    out
}

/// Every generic `rune-pkg` command gets an alias; app-specific headless
/// shortcuts (`snap`/`layout`/`scenes`) are not generic Rune flags and stay
/// project-owned.
fn alias_entries(pkg: &str) -> Vec<(&'static str, String)> {
    vec![
        ("pkg", pkg.to_string()),
        ("pkg-mac", "pkg mac --dmg".into()),
        ("pkg-win", "pkg windows".into()),
        ("pkg-linux", "pkg linux".into()),
        ("pkg-android", "pkg android".into()),
        ("pkg-ios", "pkg ios".into()),
        ("pkg-wasm", "pkg wasm".into()),
        ("pkg-all", "pkg all".into()),
        ("pkg-init", "pkg init".into()),
        ("pkg-version", "pkg version".into()),
        ("pkg-doctor", "pkg doctor".into()),
        ("pkg-icons", "pkg icons".into()),
        ("pkg-verify", "pkg verify".into()),
        ("pkg-size", "pkg size".into()),
        ("pkg-dev", "pkg dev".into()),
        ("pkg-headless", "pkg headless".into()),
        ("pkg-inspect", "pkg inspect".into()),
        ("pkg-android-run", "pkg android run".into()),
        ("pkg-ios-run", "pkg ios run".into()),
    ]
}

fn merge(text: &str, pkg: &str) -> Result<String, String> {
    if text.trim().is_empty() {
        return Ok(template(pkg));
    }
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_string())
        .collect();
    merge_target(&mut lines)?;
    merge_aliases(&mut lines, pkg);
    Ok(lines.join(newline))
}

fn merge_target(lines: &mut Vec<String>) -> Result<(), String> {
    let Some((header, end)) = section_range(lines, TARGET) else {
        append_target(lines);
        return Ok(());
    };
    if let Some((start, last, raw)) = find_key(lines, header + 1, end, "rustflags")? {
        if raw.trim_start().starts_with('[') {
            let values = array_values(&raw)
                .map_err(|err| format!(".cargo/config.toml:{}: {err}", start + 1))?;
            if has_crt_static(&values) {
                return Ok(());
            }
            let updated = add_flags(&raw)
                .map_err(|err| format!(".cargo/config.toml:{}: {err}", start + 1))?;
            let replacement: Vec<String> = format!("rustflags = {updated}")
                .split('\n')
                .map(str::to_string)
                .collect();
            lines.splice(start..=last, replacement);
            return Ok(());
        }
        // A string value is legal, but splitting it into a safe array is not
        // possible without guessing shell semantics; report instead of corrupting.
        if raw.contains("+crt-static") {
            return Ok(());
        }
        return Err(format!(
            ".cargo/config.toml:{}: `rustflags` must be an array of strings so the static CRT flag can be added safely",
            start + 1
        ));
    }
    let at = before_trailing_blanks(lines, header + 1, end);
    lines.insert(at, format!("rustflags = [{TARGET_FLAGS}]"));
    Ok(())
}

fn append_target(lines: &mut Vec<String>) {
    ensure_blank_line(lines);
    lines.push("# Windows static CRT: a clean Windows 11 has no VCRUNTIME140.dll. Without".into());
    lines.push("# +crt-static the installer must carry the runtime, or double-clicking".into());
    lines.push("# fails with 0xC0000135.".into());
    lines.push(format!("[{TARGET}]"));
    lines.push(format!("rustflags = [{TARGET_FLAGS}]"));
    ensure_blank_line(lines);
}

fn merge_aliases(lines: &mut Vec<String>, pkg: &str) {
    let entries = alias_entries(pkg);
    let Some((header, end)) = section_range(lines, "alias") else {
        ensure_blank_line(lines);
        lines.push("[alias]".into());
        lines.push(
            "# Optional shortcuts; `cargo rune-pkg <command>` works after installation.".into(),
        );
        for (name, value) in entries {
            lines.push(alias_line(name, &value));
        }
        ensure_blank_line(lines);
        return;
    };

    let mut present: Vec<String> = Vec::new();
    let mut after_last_key = header + 1;
    for (index, line) in lines.iter().enumerate().take(end).skip(header + 1) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((key, _)) = trimmed.split_once('=') {
            present.push(bare_key(key.trim()).to_string());
            after_last_key = index + 1;
        }
    }
    let mut insert_at = after_last_key;
    for (name, value) in entries {
        if present.iter().any(|key| key == name) {
            continue;
        }
        lines.insert(insert_at, alias_line(name, &value));
        insert_at += 1;
    }
}

fn alias_line(name: &str, value: &str) -> String {
    format!("{name} = \"{value}\"")
}

fn section_range(lines: &[String], wanted: &str) -> Option<(usize, usize)> {
    let headers = section_headers(lines);
    let index = headers.iter().position(|(name, _)| name == wanted)?;
    let start = headers[index].1;
    let end = headers
        .get(index + 1)
        .map_or(lines.len(), |(_, line)| *line);
    Some((start, end))
}

/// Table headers outside a multi-line array. Cargo config uses arrays for
/// `rustflags`, so a line such as `[` inside one is not a new table.
fn section_headers(lines: &[String]) -> Vec<(String, usize)> {
    let mut headers = Vec::new();
    // Keep the whole array text: `array_bounds` already ignores `]` inside
    // comments and quoted strings, so a flag value cannot be mistaken for a
    // table header.
    let mut in_array: Option<String> = None;
    for (line, text) in lines.iter().enumerate() {
        let trimmed = text.trim();
        if let Some(mut raw) = in_array.take() {
            raw.push('\n');
            raw.push_str(trimmed);
            if array_bounds(&raw).is_err() {
                in_array = Some(raw);
            }
            continue;
        }
        if trimmed.starts_with('[') && !trimmed.starts_with("[[") {
            headers.push((section_of(trimmed), line));
            continue;
        }
        if let Some((_, value)) = trimmed.split_once('=')
            && value.trim_start().starts_with('[')
        {
            let raw = value.trim_start().to_string();
            if array_bounds(&raw).is_err() {
                in_array = Some(raw);
            }
        }
    }
    headers
}

/// The first matching `key = value` in a section; multi-line arrays are joined
/// so the caller can replace the whole span as one unit.
fn find_key(
    lines: &[String],
    start: usize,
    end: usize,
    key: &str,
) -> Result<Option<(usize, usize, String)>, String> {
    for (index, line) in lines.iter().enumerate().take(end).skip(start) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((name, value)) = trimmed.split_once('=') else {
            continue;
        };
        if bare_key(name.trim()) != key {
            continue;
        }
        let mut raw = value.trim().to_string();
        let mut last = index;
        if raw.starts_with('[') {
            while array_bounds(&raw).is_err() {
                last += 1;
                if last >= end {
                    return Err(format!(
                        ".cargo/config.toml:{}: unterminated array for `{key}`",
                        index + 1
                    ));
                }
                raw.push('\n');
                raw.push_str(lines[last].trim_end());
            }
        }
        return Ok(Some((index, last, raw)));
    }
    Ok(None)
}

fn array_bounds(raw: &str) -> Result<(usize, usize), String> {
    let open = raw
        .find('[')
        .ok_or_else(|| "expected an array".to_string())?;
    let bytes = raw.as_bytes();
    let mut quote = None;
    let mut escaped = false;
    let mut comment = false;
    for (index, byte) in bytes.iter().enumerate().skip(open + 1) {
        let ch = *byte as char;
        if comment {
            if ch == '\n' {
                comment = false;
            }
            continue;
        }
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
            '#' => comment = true,
            ']' => return Ok((open, index)),
            _ => {}
        }
    }
    Err("unterminated array".into())
}

fn array_values(raw: &str) -> Result<Vec<String>, String> {
    let (open, close) = array_bounds(raw)?;
    let body = &raw[open + 1..close];
    let mut values = Vec::new();
    let mut chars = body.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() || ch == ',' {
            chars.next();
            continue;
        }
        if ch == '#' {
            for next in chars.by_ref() {
                if next == '\n' {
                    break;
                }
            }
            continue;
        }
        if ch != '"' && ch != '\'' {
            return Err(format!("expected a quoted string, found `{ch}`"));
        }
        chars.next();
        let mut value = String::new();
        let mut closed = false;
        while let Some(next) = chars.next() {
            if next == ch {
                closed = true;
                break;
            }
            if ch == '"' && next == '\\' {
                let escaped = chars
                    .next()
                    .ok_or_else(|| "unterminated escape in a string".to_string())?;
                value.push(match escaped {
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    '"' => '"',
                    '\\' => '\\',
                    other => other,
                });
            } else {
                value.push(next);
            }
        }
        if !closed {
            return Err("unterminated string in the array".into());
        }
        values.push(value);
    }
    Ok(values)
}

/// `#` starts a comment only outside a quoted value; a flag may legitimately
/// contain one (for example a linker `--defsym` value).
fn has_comment(raw: &str) -> bool {
    let mut quote = None;
    let mut escaped = false;
    for ch in raw.chars() {
        if let Some(active) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' && active == '"' {
                escaped = true;
            } else if ch == active {
                quote = None;
            }
        } else {
            match ch {
                '"' | '\'' => quote = Some(ch),
                '#' => return true,
                _ => {}
            }
        }
    }
    false
}

fn has_crt_static(values: &[String]) -> bool {
    values.iter().enumerate().any(|(index, value)| {
        (value.contains("target-feature") && value.contains("+crt-static"))
            || (value == "-C"
                && values
                    .get(index + 1)
                    .is_some_and(|next| next.contains("+crt-static")))
    })
}

/// Keep the user's array shape: insert the missing pair before the closing bracket.
fn add_flags(raw: &str) -> Result<String, String> {
    let (_, close) = array_bounds(raw)?;
    let body = &raw[..close];
    if has_comment(body) {
        return Err(
            "cannot add the static CRT flag to a rustflags array containing comments".into(),
        );
    }
    if body.contains('\n') {
        return Ok(add_flags_multiline(raw, close));
    }
    let trimmed = body.trim_end();
    let empty = trimmed.trim_end().ends_with('[');
    let separator = if empty {
        ""
    } else if trimmed.ends_with(',') {
        " "
    } else {
        ", "
    };
    let mut out = String::with_capacity(raw.len() + 48);
    out.push_str(body);
    out.push_str(separator);
    out.push_str(TARGET_FLAGS);
    out.push_str(&raw[close..]);
    Ok(out)
}

/// Multi-line arrays keep one value per line; reuse the indentation of the first
/// item so the inserted pair matches the user's style.
fn add_flags_multiline(raw: &str, close: usize) -> String {
    let body = &raw[..close];
    let content = body.trim_end();
    let trailing = &body[content.len()..];
    let indent = raw
        .lines()
        .skip(1)
        .find_map(|line| {
            let trimmed = line.trim_start();
            let is_item = trimmed.starts_with('"') || trimmed.starts_with('\'');
            is_item.then(|| &line[..line.len() - trimmed.len()])
        })
        .unwrap_or("    ");
    let mut out = String::with_capacity(raw.len() + 64);
    out.push_str(content);
    if !content.ends_with(',') && !content.ends_with('[') {
        out.push(',');
    }
    out.push('\n');
    out.push_str(indent);
    out.push_str("\"-C\",\n");
    out.push_str(indent);
    out.push_str("\"target-feature=+crt-static\",\n");
    out.push_str(trailing.trim_start_matches('\n'));
    out.push_str(&raw[close..]);
    out
}

fn before_trailing_blanks(lines: &[String], start: usize, end: usize) -> usize {
    let mut at = end;
    while at > start && lines[at - 1].trim().is_empty() {
        at -= 1;
    }
    at
}

/// Keep one blank line between the new table and whatever follows it.
fn ensure_blank_line(lines: &mut Vec<String>) {
    if lines.last().is_some_and(|line| !line.trim().is_empty()) {
        lines.push(String::new());
    }
}

pub(crate) fn bare_key(key: &str) -> &str {
    for quote in ['"', '\''] {
        if key.len() >= 2 && key.starts_with(quote) && key.ends_with(quote) {
            return &key[1..key.len() - 1];
        }
    }
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_target_table_is_updated_not_duplicated() {
        let text =
            "[target.'x86_64-pc-windows-msvc']\nrustflags = [\"-C\", \"target-feature=+sse2\"]\n";
        let merged = merge(text, "rune-pkg").expect("quoted table is valid TOML");
        assert_eq!(
            merged.matches("[target").count(),
            1,
            "a quoted key names the same table; appending it again would break cargo: {merged}"
        );
        assert!(merged.contains("target-feature=+crt-static"), "{merged}");
    }
}
