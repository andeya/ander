//! `cargo rune-pkg init`: generate `rune.toml` and a minimal `packaging/` at the root
//! of a Rune app crate.
//!
//! The generated files are templates, not runtime assets: users may edit them directly;
//! rerunning only fills in missing files, and only `--force` overwrites. Default icons
//! are written directly as PNG/ICO/ICNS by this module, with no dependency on
//! sips/iconutil.
//!
//! Every template lives in this crate's `templates/` directory and is embedded with
//! `include_str!`, so the installed crate is self-contained: `init` reads only the
//! target crate's `Cargo.toml` (and an existing `rune.toml`).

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
    for arg in args {
        match arg.as_str() {
            "--force" => force = true,
            "--dry-run" => dry_run = true,
            other => {
                return Err(format!(
                    "Unknown argument `{other}` (usage: cargo rune-pkg init [--force] [--dry-run])"
                ));
            }
        }
    }

    let cargo = read_text(root, "Cargo.toml")?;
    let package = package_key(&cargo, "name")
        .ok_or_else(|| "no name field in the [package] section of Cargo.toml".to_string())?;
    let version = cargo_version(root)?;
    let lib = table_key(&cargo, "lib", "name").unwrap_or_else(|| package.clone());
    let bin = first_bin_name(&cargo).unwrap_or_else(|| package.clone());
    let config_path = root.join("rune.toml");
    let has_config = config_path.is_file();

    if !has_config && !is_rune_app(&cargo) {
        return Err(
            "this does not look like a Rune app crate: Cargo.toml has no rune or rune-kit in [dependencies]. \
             cd into the app crate root and retry, or point --manifest-path at its Cargo.toml"
                .into(),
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

    let action = if dry_run { "would write" } else { "wrote" };
    Ok(format!(
        "initialized {}: {action} {written} files, skipped {skipped} existing files{}",
        root.display(),
        if force { " (--force overwrites)" } else { "" }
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
    let source = png(1024);
    files.push(("assets/icon-1024.png".into(), source.clone()));
    files.push(("assets/icon-256.png".into(), png(256)));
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
            .map(|size| (size, png(size)))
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
            png(size),
        ));
    }
    files.push((
        "packaging/ios/AppIcon.appiconset/icon-1024.png".into(),
        source,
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

fn render(template: &str, values: &[&str]) -> String {
    let mut out = template.to_string();
    for (index, value) in values.iter().enumerate() {
        out = out.replace(&format!("{{{index}}}"), value);
    }
    out
}

const RUNE_TOML: &str = include_str!("../templates/rune.toml");

const WEB_INDEX: &str = include_str!("../templates/web/index.html");

const ANDROID_MANIFEST: &str = include_str!("../templates/android/AndroidManifest.xml");

const IOS_PLIST: &str = include_str!("../templates/ios/Info.plist");

const IOS_VIEW: &str = include_str!("../templates/ios/AnderView.swift");

const APPSET_JSON: &str = include_str!("../templates/ios/AppIcon.appiconset/Contents.json");

const WINDOWS_MANIFEST: &str = include_str!("../templates/windows/manifest.xml");

const ICON_SVG: &str = include_str!("../templates/icon.svg");

// ---------------------------------------------------------------- Project detection

pub(crate) fn is_rune_app(cargo: &str) -> bool {
    let mut section = "";
    for line in cargo.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = section_of(trimmed);
            continue;
        }
        if section != "dependencies" && !section.ends_with(".dependencies") {
            continue;
        }
        let Some((key, _)) = trimmed.split_once('=') else {
            continue;
        };
        if matches!(key.trim(), "rune" | "rune-kit") {
            return true;
        }
    }
    false
}

fn first_bin_name(cargo: &str) -> Option<String> {
    let mut in_bin = false;
    for line in cargo.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_bin = trimmed == "[[bin]]";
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
    let segment = swift_ident(package).to_lowercase();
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

/// Geometry of the default icon: blue background + white circle. The 1-bit indexed PNG keeps the default icons to a few hundred KB.
pub(crate) fn in_circle(x: u32, y: u32, size: u32) -> bool {
    // A 1px white border gives the icon an outline on dark Docks/taskbars and keeps two bytes of the default icon verifiable.
    if x == 0 || y == 0 || x + 1 == size || y + 1 == size {
        return true;
    }
    let s = size as i64;
    let dx = x as i64 - s / 2;
    let dy = y as i64 - s / 2;
    let radius = s * 30 / 100;
    dx * dx + dy * dy <= radius * radius
}

pub(crate) fn png_scanlines(size: u32) -> Vec<u8> {
    let mut raw = Vec::new();
    for y in 0..size {
        raw.push(0);
        let mut x = 0;
        while x < size {
            let mut byte = 0u8;
            for _ in 0..8 {
                byte = (byte << 1) | u8::from(x < size && in_circle(x, y, size));
                x += 1;
            }
            raw.push(byte);
        }
    }
    raw
}

pub(crate) fn png(size: u32) -> Vec<u8> {
    let raw = png_scanlines(size);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&size.to_be_bytes());
    ihdr.extend_from_slice(&size.to_be_bytes());
    ihdr.extend_from_slice(&[1, 3, 0, 0, 0]);
    png_chunk(b"IHDR", &ihdr, &mut out);
    png_chunk(b"PLTE", &[47, 111, 235, 255, 255, 255], &mut out);
    png_chunk(b"IDAT", &zlib_store(&raw), &mut out);
    png_chunk(b"IEND", &[], &mut out);
    out
}

fn png_chunk(kind: &[u8; 4], data: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

pub(crate) fn zlib_store(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut rest = data;
    while !rest.is_empty() {
        let take = rest.len().min(65_535);
        let final_block = take == rest.len();
        out.push(u8::from(final_block));
        out.extend_from_slice(&(take as u16).to_le_bytes());
        out.extend_from_slice(&(!(take as u16)).to_le_bytes());
        out.extend_from_slice(&rest[..take]);
        rest = &rest[take..];
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

pub(crate) fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for byte in data {
        a = (a + u32::from(*byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

fn icns(sizes: &[(u32, &str)]) -> Vec<u8> {
    let mut body = Vec::new();
    for (size, kind) in sizes {
        let data = png(*size);
        body.extend_from_slice(kind.as_bytes());
        body.extend_from_slice(&((8 + data.len()) as u32).to_be_bytes());
        body.extend_from_slice(&data);
    }
    let mut out = b"icns".to_vec();
    out.extend_from_slice(&((8 + body.len()) as u32).to_be_bytes());
    out.extend_from_slice(&body);
    out
}
