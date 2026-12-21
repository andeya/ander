//! `cargo rune-pkg init`: generate `rune.toml` and a minimal `packaging/` at the root
//! of a Rune app crate.
//!
//! The generated files are templates, not runtime assets: users may edit them directly;
//! rerunning only fills in missing files, and only `--force` overwrites. Default icons
//! are embedded PNGs, with ICO/ICNS assembled in-process, so no rasterizer or
//! sips/iconutil is needed. `.cargo/config.toml` is the exception: it is merged
//! structurally so user aliases, comments, and rustflags survive.
//!
//! Every template lives in this crate's `templates/` directory and is embedded with
//! `include_str!`, so the installed crate is self-contained: `init` reads only the
//! target crate's `Cargo.toml` (and an existing `rune.toml`).
//!
//! A crate that does not depend on Rune yet is not an error: `init` adds `rune` and
//! `rune-kit` to `[dependencies]`, pinned to one rev — the latest Rune commit, or the
//! rev this release was tested with when that cannot be resolved — before scaffolding.
//! The edit is additive (existing keys, comments, and other tables survive) and
//! idempotent. Scaffolding also pins `rust-toolchain.toml` to the channel Rune
//! requires, so the machine's default cargo cannot resolve the pinned Rune rev with
//! an older toolchain.

use std::fs;
use std::path::Path;

use crate::prelude::*;

pub(crate) fn init(root: &Path, args: &[String]) -> Result<(), String> {
    println!("{}", init_report(root, args)?);
    Ok(())
}

pub(crate) fn init_report(root: &Path, args: &[String]) -> Result<String, String> {
    let mut force = false;
    let mut dry_run = false;
    let rune_rev = required_value(args, "--rune-rev")?;
    if let Some(rev) = rune_rev
        && !is_rune_rev(rev)
    {
        return Err(format!(
            "--rune-rev `{rev}` is not a commit, tag, or branch name"
        ));
    }
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--force" => force = true,
            "--dry-run" => dry_run = true,
            // The value already went through `required_value`; skip it here.
            "--rune-rev" => i += 1,
            other if other.starts_with("--rune-rev=") => {}
            other => {
                return Err(format!(
                    "Unknown argument `{other}` (usage: cargo rune-pkg init [--force] [--dry-run] [--rune-rev REV])"
                ));
            }
        }
        i += 1;
    }

    let mut cargo = read_text(root, "Cargo.toml")?;
    let package = package_key(&cargo, "name")
        .ok_or_else(|| "no name field in the [package] section of Cargo.toml".to_string())?;
    let version = cargo_version(root)?;
    let lib = table_key(&cargo, "lib", "name").unwrap_or_else(|| package.replace('-', "_"));
    let bin = first_bin_name(&cargo).unwrap_or_else(|| package.clone());
    let config_path = root.join("rune.toml");
    let has_config = config_path.is_file();

    // A plain crate becoming a Rune app: add the crates it needs instead of refusing
    // to run. Existing Rune dependencies (including a target-specific pin) are the
    // project's own wiring, so only the "neither present" case is touched.
    let adding_deps = !has_config && !is_rune_app(&cargo);
    let mut deps_note = None;
    if adding_deps {
        deps_note = Some(add_rune_dependencies(&mut cargo, rune_rev, dry_run)?);
    } else if rune_rev.is_some() {
        deps_note = Some(
            "--rune-rev ignored: the project already has rune.toml or Rune dependencies".into(),
        );
    }

    let meta = if has_config && !force {
        let cfg = load_config(root)?;
        Meta {
            package: cfg.package,
            name: cfg.name,
            bin: cfg.bin,
            lib: cfg.lib,
            version: cfg.version,
            id: table_key(&read_text(root, "rune.toml")?, "bundle", "id")
                .unwrap_or_else(|| derived_id(&package)),
            min_ios: cfg.ios.min,
        }
    } else {
        Meta {
            package: package.clone(),
            name: display_name(&package),
            bin,
            lib,
            version,
            id: derived_id(&package),
            min_ios: "16.0".to_string(),
        }
    };
    let code = version_code(&meta.version)?;

    let mut files = scaffold_files(&meta, code);
    let total = files.len();
    let mut skipped = 0;
    if has_config && !force {
        // An existing config is user-owned: only fill in missing templates, never rewrite rune.toml.
        files.retain(|(path, _)| path != "rune.toml");
        skipped += 1;
    }

    for (relative, bytes) in files {
        let path = root.join(&relative);
        if path.exists() && !force {
            skipped += 1;
            continue;
        }
        if dry_run {
            println!("would write {relative}");
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let written = total - skipped;
    let config = crate::cargo_config::ensure(root, dry_run)?;
    // Write the manifest last: a rejected `.cargo/config.toml` must not leave a
    // half-applied edit behind a failed command.
    if adding_deps && !dry_run {
        fs::write(root.join("Cargo.toml"), &cargo).map_err(|e| format!("Cargo.toml: {e}"))?;
    }

    let action = if dry_run { "would write" } else { "wrote" };
    let deps = deps_note
        .map(|note| format!("; {note}"))
        .unwrap_or_default();
    Ok(format!(
        "initialized {}: {action} {written} files, skipped {skipped} existing files{}; {}{deps}",
        root.display(),
        if force { " (--force overwrites)" } else { "" },
        config.label(dry_run)
    ))
}

struct Meta {
    package: String,
    name: String,
    bin: String,
    lib: String,
    version: String,
    id: String,
    min_ios: String,
}

fn scaffold_files(meta: &Meta, code: u32) -> Vec<(String, Vec<u8>)> {
    let bin = slug(&meta.bin);
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    push_text(&mut files, "rune.toml", rune_toml(meta));
    // Rune needs a Cargo new enough to read its workspace dependency inheritance from
    // a git source; without this pin a machine's default toolchain decides, and an
    // older one makes `cargo build` report `no matching package named rune`.
    push_text(
        &mut files,
        "rust-toolchain.toml",
        RUST_TOOLCHAIN.to_string(),
    );
    push_text(&mut files, "assets/icon.svg", icon_svg());
    push_text(
        &mut files,
        "packaging/web/index.html",
        web_index(&meta.name),
    );
    push_text(
        &mut files,
        "packaging/android/AndroidManifest.xml",
        android_manifest(meta, code),
    );
    push_text(
        &mut files,
        "packaging/ios/Info.plist",
        ios_plist(meta, code),
    );
    push_text(
        &mut files,
        "packaging/ios/AnderView.swift",
        ios_view(&meta.lib),
    );
    push_text(
        &mut files,
        "packaging/ios/AppIcon.appiconset/Contents.json",
        appiconset_json(&meta.package),
    );
    push_text(
        &mut files,
        &format!("packaging/windows/{bin}.manifest"),
        windows_manifest(&meta.name),
    );
    push_text(
        &mut files,
        &format!("packaging/windows/{bin}.rc"),
        format!("1 ICON \"{bin}.ico\"\n1 24 \"{bin}.manifest\"\n"),
    );

    // Default icons: one matching set; later users can replace assets/icon-1024.png and rerun `icons`.
    files.push(("assets/icon-1024.png".into(), default_icon(1024).to_vec()));
    files.push(("assets/icon-256.png".into(), default_icon(256).to_vec()));
    files.push((
        "packaging/macos/AppIcon.icns".into(),
        icns(&[
            (16, "icp4"),
            (32, "icp5"),
            (64, "icp6"),
            (128, "ic07"),
            (256, "ic08"),
            (512, "ic09"),
            (1024, "ic10"),
        ]),
    ));
    files.push((
        format!("packaging/windows/{bin}.ico"),
        ico(&[16, 24, 32, 48, 64, 128, 256]
            .into_iter()
            .map(|size| (size, default_icon(size).to_vec()))
            .collect::<Vec<_>>()),
    ));
    for (density, size) in [
        ("mdpi", 48),
        ("hdpi", 72),
        ("xhdpi", 96),
        ("xxhdpi", 144),
        ("xxxhdpi", 192),
    ] {
        files.push((
            format!("packaging/android/res/mipmap-{density}/ic_launcher.png"),
            default_icon(size).to_vec(),
        ));
    }
    files.push((
        "packaging/ios/AppIcon.appiconset/icon-1024.png".into(),
        default_icon(1024).to_vec(),
    ));
    files
}

fn push_text(files: &mut Vec<(String, Vec<u8>)>, path: &str, body: String) {
    files.push((path.to_string(), body.into_bytes()));
}

fn rune_toml(meta: &Meta) -> String {
    let bin = slug(&meta.bin);
    let name = toml_escape(&meta.name);
    let id = toml_escape(&meta.id);
    render(RUNE_TOML, &[&bin, &name, &id])
}

fn web_index(name: &str) -> String {
    render(WEB_INDEX, &[&html_escape(name)])
}

fn android_manifest(meta: &Meta, code: u32) -> String {
    render_meta(ANDROID_MANIFEST, meta, code)
}

fn ios_plist(meta: &Meta, code: u32) -> String {
    render_meta(IOS_PLIST, meta, code)
}

/// Both platform manifests share one set of escaped values: name, id, version, versionCode, lib, min iOS.
fn render_meta(template: &str, meta: &Meta, code: u32) -> String {
    let name = xml_escape(&meta.name);
    let id = xml_escape(&meta.id);
    let version = xml_escape(&meta.version);
    let code = code.to_string();
    let lib = xml_escape(&meta.lib);
    let min = xml_escape(&meta.min_ios);
    render(template, &[&name, &id, &version, &code, &lib, &min])
}

fn ios_view(lib: &str) -> String {
    let symbol = swift_ident(lib);
    render(IOS_VIEW, &[lib, &symbol])
}

fn appiconset_json(author: &str) -> String {
    render(APPSET_JSON, &[&json_escape(author)])
}

fn windows_manifest(name: &str) -> String {
    render(WINDOWS_MANIFEST, &[&xml_escape(name)])
}

fn icon_svg() -> String {
    ICON_SVG.to_string()
}

pub(crate) fn render(template: &str, values: &[&str]) -> String {
    // One pass over the template: a replacement value containing `{1}` must not be
    // expanded again by a later step.
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        let index = (digits > 0 && after[digits..].starts_with('}'))
            .then(|| after[..digits].parse::<usize>().ok())
            .flatten();
        if let Some(value) = index.and_then(|i| values.get(i)) {
            out.push_str(value);
            rest = &after[digits + 1..];
        } else {
            out.push('{');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

const RUNE_TOML: &str = include_str!("../templates/rune.toml");

pub(crate) const RUST_TOOLCHAIN: &str = include_str!("../templates/rust-toolchain.toml");

const WEB_INDEX: &str = include_str!("../templates/web/index.html");

const ANDROID_MANIFEST: &str = include_str!("../templates/android/AndroidManifest.xml");

const IOS_PLIST: &str = include_str!("../templates/ios/Info.plist");

const IOS_VIEW: &str = include_str!("../templates/ios/AnderView.swift");

const APPSET_JSON: &str = include_str!("../templates/ios/AppIcon.appiconset/Contents.json");

const WINDOWS_MANIFEST: &str = include_str!("../templates/windows/manifest.xml");

const ICON_SVG: &str = include_str!("../templates/icon.svg");

// ---------------------------------------------------------------- Project detection

/// The Rune revision `init` falls back to when the latest commit cannot be resolved
/// (offline, no `git`, or tests).
///
/// It must stay identical to the repository's own pin (`../../Cargo.toml`, enforced by
/// a test) so the repo still has a single Rune rev; `--rune-rev` overrides it per run.
pub(crate) const DEFAULT_RUNE_REV: &str = "12d3a1cf84400808fc11e4a1e84951d82df16f8c";

const RUNE_REPO: &str = "https://github.com/anomalyco/rune";

/// Add `rune` and `rune-kit` to the crate-level dependencies with one shared rev.
///
/// The caller only reaches this for a plain crate (no `rune.toml`, no Rune dependency).
/// The rev comes from `--rune-rev`, else from an existing `anomalyco/rune` pin elsewhere
/// in the file (a target-specific `rune-update` counts), so a project never carries two
/// revs; a plain crate with no pin gets the latest Rune commit, and only an unreachable
/// remote falls back to `DEFAULT_RUNE_REV`. A pin that exists but cannot be reused is an
/// error, not a silent second rev.
fn add_rune_dependencies(
    cargo: &mut String,
    requested: Option<&str>,
    dry_run: bool,
) -> Result<String, String> {
    let pinned = rev_in(cargo);
    if let Some(pinned) = pinned.as_deref()
        && !is_rune_rev(pinned)
    {
        return Err(format!(
            "Cargo.toml pins a Rune rev `{pinned}` that cannot be reused; pass --rune-rev explicitly"
        ));
    }
    let (rev, fallback) = match requested {
        Some(rev) => {
            if let Some(pinned) = pinned.as_deref()
                && pinned != rev
            {
                return Err(format!(
                    "Cargo.toml already pins Rune rev `{pinned}`; pass `--rune-rev {pinned}` \
                     or edit that pin instead of adding a second rev"
                ));
            }
            (rev.to_string(), false)
        }
        None => match pinned {
            Some(pinned) => (pinned, false),
            None => match latest_rune_rev() {
                Some(latest) => (latest, false),
                None => (DEFAULT_RUNE_REV.to_string(), true),
            },
        },
    };
    let lines = [
        format!("rune = {{ git = \"{RUNE_REPO}\", rev = \"{rev}\" }}"),
        format!("rune-kit = {{ git = \"{RUNE_REPO}\", rev = \"{rev}\" }}"),
    ];
    if !dry_run {
        *cargo = with_dependencies(cargo, &lines);
    }
    let action = if dry_run { "would add" } else { "added" };
    let short: String = rev.chars().take(12).collect();
    let fallback = if fallback {
        "; could not resolve the latest Rune commit, pinned the rev this release was tested with"
    } else {
        ""
    };
    Ok(format!(
        "{action} rune and rune-kit (rev {short}) to Cargo.toml{fallback}"
    ))
}

/// The newest Rune commit. `None` when `git` or the network is unavailable.
///
/// Unit tests must stay offline and deterministic, so the lookup is skipped there;
/// `latest_commit` is covered directly against a local repository.
fn latest_rune_rev() -> Option<String> {
    if cfg!(test) {
        return None;
    }
    latest_commit(RUNE_REPO).filter(|rev| is_rune_rev(rev))
}

/// A rev, tag, or branch name: anything that Cargo.toml can hold in a basic string.
/// `/` is legal in refs (`refs/tags/v1`, `feature/x`); quotes, `#`, and backslashes
/// would break the emitted line.
fn is_rune_rev(rev: &str) -> bool {
    !rev.is_empty()
        && rev.len() <= 128
        && !rev
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '#' | '\\'))
}

/// Insert `lines` at the end of the crate-level `[dependencies]` table, creating that
/// table when absent. Existing bytes (comments included) are kept; a missing trailing
/// newline is added rather than having the new table glued to the last line.
fn with_dependencies(cargo: &str, lines: &[String]) -> String {
    let newline = if cargo.contains("\r\n") { "\r\n" } else { "\n" };
    let original: Vec<&str> = cargo.lines().collect();
    let mut in_deps = false;
    let mut insert_at = None;
    for (at, line) in original.iter().enumerate() {
        // Only a real header ends the table; a continuation line such as `["a"],`
        // inside a multi-line array value must not.
        let Some(section) = table_header(line) else {
            continue;
        };
        if in_deps {
            insert_at = Some(end_of_section(&original, at));
            in_deps = false;
        }
        if section == "dependencies" {
            in_deps = true;
        }
    }
    if in_deps {
        insert_at = Some(end_of_section(&original, original.len()));
    }

    let mut out: Vec<String> = original.into_iter().map(str::to_string).collect();
    if let Some(at) = insert_at {
        for (offset, line) in lines.iter().enumerate() {
            out.insert(at + offset, line.clone());
        }
    } else {
        if out.last().is_some_and(|line| !line.trim().is_empty()) {
            out.push(String::new());
        }
        out.push("[dependencies]".to_string());
        out.extend(lines.iter().cloned());
    }
    let mut text = out.join(newline);
    text.push_str(newline);
    text
}

/// The offset after the last non-blank line before `limit`, so new keys land inside the
/// table rather than after its separating blank line.
fn end_of_section(lines: &[&str], mut limit: usize) -> usize {
    while limit > 0 && lines[limit - 1].trim().is_empty() {
        limit -= 1;
    }
    limit
}

pub(crate) fn is_rune_app(cargo: &str) -> bool {
    let mut section = String::new();
    for line in cargo.lines() {
        let trimmed = line.trim();
        // `table_header`, not `starts_with('[')`: a continuation line such as `["a"],`
        // inside a multi-line array must not hide the keys that follow it.
        if let Some(header) = table_header(trimmed) {
            section = header;
            // `[dependencies.rune]` is Cargo's table form of `rune = { ... }`.
            if let Some((table, dep)) = section.rsplit_once('.')
                && table.ends_with("dependencies")
                && matches!(dep, "rune" | "rune-kit")
            {
                return true;
            }
            continue;
        }
        let Some((key, _)) = trimmed.split_once('=') else {
            continue;
        };
        let parts: Vec<&str> = key
            .split('.')
            .map(|part| part.trim().trim_matches(['"', '\'']))
            .collect();
        let is_rune = |name: &&str| matches!(*name, "rune" | "rune-kit");
        // A dotted key (`rune.git = "..."`) is the same dependency; comparing the whole
        // key would miss it and later append a duplicate `rune`.
        if (section == "dependencies" || section.ends_with(".dependencies"))
            && parts.first().is_some_and(is_rune)
        {
            return true;
        }
        // Root-level dotted paths reach the same table, e.g. `dependencies.rune = …` or
        // `target.'cfg(windows)'.dependencies.rune = …`.
        if parts.len() >= 2
            && parts.last().is_some_and(is_rune)
            && parts[..parts.len() - 1].contains(&"dependencies")
        {
            return true;
        }
    }
    false
}

pub(crate) fn first_bin_name(cargo: &str) -> Option<String> {
    let mut in_bin = false;
    for line in cargo.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_bin = section_of(trimmed) == "bin";
            continue;
        }
        if in_bin
            && let Some((key, value)) = trimmed.split_once('=')
            && key.trim() == "name"
        {
            return value
                .trim()
                .strip_prefix('"')?
                .split('"')
                .next()
                .map(str::to_owned);
        }
    }
    None
}

pub(crate) fn derived_id(package: &str) -> String {
    // CFBundleIdentifier only allows ASCII alphanumerics, `-`, and `.`; Android also
    // requires each segment to start with a letter. Underscores from Rust package names
    // must not leak into either store's identifier.
    let mut segment: String = package
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if segment.is_empty() {
        segment.push_str("app");
    } else if segment.starts_with(|c: char| c.is_ascii_digit()) {
        segment.insert_str(0, "app");
    }
    format!("dev.{segment}.app")
}

pub(crate) fn display_name(package: &str) -> String {
    let mut out = String::new();
    for (i, part) in package
        .split(['_', '-', '.'])
        .filter(|part| !part.is_empty())
        .enumerate()
    {
        if i > 0 {
            out.push(' ');
        }
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    if out.is_empty() {
        package.to_string()
    } else {
        out
    }
}

pub(crate) fn slug(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() { "app".into() } else { out }
}

pub(crate) fn swift_ident(text: &str) -> String {
    let mut out = slug(text).replace('-', "_");
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    out
}

fn replace_pairs(text: &str, pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .fold(text.to_string(), |out, (from, to)| out.replace(from, to))
}

pub(crate) fn toml_escape(text: &str) -> String {
    replace_pairs(text, &[("\\", "\\\\"), ("\"", "\\\"")])
}

pub(crate) fn xml_escape(text: &str) -> String {
    replace_pairs(
        text,
        &[
            ("&", "&amp;"),
            ("<", "&lt;"),
            (">", "&gt;"),
            ("\"", "&quot;"),
        ],
    )
}

fn html_escape(text: &str) -> String {
    xml_escape(text)
}

pub(crate) fn json_escape(text: &str) -> String {
    replace_pairs(text, &[("\\", "\\\\"), ("\"", "\\\""), ("\n", "\\n")])
}

// ---------------------------------------------------------------- Default icons

/// The designed default mark is embedded at every size the platform writers need, so a
/// published crate does not depend on a rasterizer or on the app repository.
pub(crate) fn default_icon(size: u32) -> &'static [u8] {
    match size {
        16 => include_bytes!("../templates/icons/icon-16.png"),
        24 => include_bytes!("../templates/icons/icon-24.png"),
        32 => include_bytes!("../templates/icons/icon-32.png"),
        48 => include_bytes!("../templates/icons/icon-48.png"),
        64 => include_bytes!("../templates/icons/icon-64.png"),
        72 => include_bytes!("../templates/icons/icon-72.png"),
        96 => include_bytes!("../templates/icons/icon-96.png"),
        128 => include_bytes!("../templates/icons/icon-128.png"),
        144 => include_bytes!("../templates/icons/icon-144.png"),
        192 => include_bytes!("../templates/icons/icon-192.png"),
        256 => include_bytes!("../templates/icons/icon-256.png"),
        512 => include_bytes!("../templates/icons/icon-512.png"),
        1024 => include_bytes!("../templates/icons/icon-1024.png"),
        _ => panic!("no embedded default icon for {size}px"),
    }
}

fn icns(sizes: &[(u32, &str)]) -> Vec<u8> {
    let mut body = Vec::new();
    for (size, kind) in sizes {
        let data = default_icon(*size);
        let len = u32::try_from(8 + data.len()).expect("an ICNS entry fits in u32");
        body.extend_from_slice(kind.as_bytes());
        body.extend_from_slice(&len.to_be_bytes());
        body.extend_from_slice(data);
    }
    let total = u32::try_from(8 + body.len()).expect("an ICNS file fits in u32");
    let mut out = b"icns".to_vec();
    out.extend_from_slice(&total.to_be_bytes());
    out.extend_from_slice(&body);
    out
}
