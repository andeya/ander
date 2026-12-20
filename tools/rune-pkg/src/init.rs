//! `cargo rune-pkg init`：在 Rune 应用 crate 根生成 `rune.toml` 与最小 `packaging/`。
//!
//! 生成物是模板，不是运行时资源：用户可以直接改；再次运行只会补缺失文件，
//! `--force` 才覆盖。默认图标由本模块直接写成 PNG/ICO/ICNS，不依赖 sips/iconutil。

use std::fs;
use std::path::Path;

use crate::prelude::*;

pub(crate) fn init(root: &Path, args: &[String]) -> Result<(), String> {
    let mut force = false;
    let mut dry_run = false;
    for arg in args {
        match arg.as_str() {
            "--force" => force = true,
            "--dry-run" => dry_run = true,
            other => {
                return Err(format!(
                    "未知参数 `{other}`（cargo rune-pkg init [--force] [--dry-run]）"
                ));
            }
        }
    }

    let cargo = read_text(root, "Cargo.toml")?;
    let package = package_key(&cargo, "name")
        .ok_or_else(|| "Cargo.toml 的 [package] 段里没有 name".to_string())?;
    let version = cargo_version(root)?;
    let lib = table_key(&cargo, "lib", "name").unwrap_or_else(|| package.clone());
    let bin = first_bin_name(&cargo).unwrap_or_else(|| package.clone());
    let config_path = root.join("rune.toml");
    let has_config = config_path.is_file();

    if !has_config && !is_rune_app(&cargo) {
        return Err(
            "这里不像 Rune 应用 crate：Cargo.toml 的 [dependencies] 里没有 rune 或 rune-kit。\
             请进入应用 crate 根后重试，或用 --manifest-path 指向它的 Cargo.toml"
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
    if has_config && !force {
        // 已有配置是用户资产：只补缺失模板，不重写 rune.toml。
        files.retain(|(path, _)| path != "rune.toml");
    }

    let total = files.len();
    let mut skipped = 0;
    for (relative, bytes) in files {
        let path = root.join(&relative);
        if path.exists() && !force {
            skipped += 1;
            continue;
        }
        if dry_run {
            println!("将写入 {relative}");
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let written = total - skipped;

    let action = if dry_run { "可写入" } else { "写入" };
    println!(
        "初始化 {}：{action} {written} 个文件，跳过 {skipped} 个已存在文件{}",
        root.display(),
        if force { "（--force 覆盖）" } else { "" }
    );
    Ok(())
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

    // 默认图标：一套同源的图形，用户之后替换 assets/icon-1024.png 再跑 `icons` 即可。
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

/// 两份平台清单共享同一组转义值：name、id、version、versionCode、lib、min iOS。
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

const RUNE_TOML: &str = r#"# Rune 官方 CLI 的打包配置。cargo rune-pkg 只转发，不重复这里的一切。
# 读取者：rune bundle（[bundle]）与 rune android build（[android]）。

[bundle]
bin = "{0}"
name = "{1}"
id = "{2}"
icon = "packaging/macos/AppIcon.icns"
category = "public.app-category.utilities"
copyright = "© {1}"
formats = ["app", "dmg"]
out_dir = "dist"
# 默认 13.0 会被 LaunchServices 挡在 12.x 之外；Rune 在 12.x 上自动退到 CPU 渲染器。
min_macos = "12.0"

[android]
manifest = "packaging/android/AndroidManifest.xml"
res = "packaging/android/res"
abis = ["arm64-v8a"]
out_dir = "dist"

# rune-pkg 自己的项目 glue（Rune 官方 CLI 不读这段）；未写的项用工具默认值。
[rune-pkg]
all = ["mac", "windows", "android", "ios"]

[rune-pkg.icons]
source = "assets/icon-1024.png"

[rune-pkg.windows]
icon = "packaging/windows/{0}.ico"
manifest = "packaging/windows/{0}.manifest"

[rune-pkg.verify]
scenes = []
"#;

const WEB_INDEX: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{0}</title>
<style>
  html, body { margin: 0; height: 100%; background: #111; color: #ddd;
    font: 14px/1.5 -apple-system, "Segoe UI", sans-serif; }
</style>
</head>
<body>
<script type="module">
  import init from "./%LIB%.js";
  init().catch((err) => {
    document.body.textContent = String(err);
    console.error(err);
  });
</script>
</body>
</html>
"#;

const ANDROID_MANIFEST: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android"
    package="{1}"
    android:versionCode="{3}"
    android:versionName="{2}">

    <uses-sdk
        android:minSdkVersion="26"
        android:targetSdkVersion="35" />

    <application
        android:label="{0}"
        android:icon="@mipmap/ic_launcher"
        android:theme="@android:style/Theme.DeviceDefault.NoActionBar"
        android:hasCode="true">
        <uses-library
            android:name="androidx.window.extensions"
            android:required="false" />
        <activity
            android:name="dev.rune.RuneActivity"
            android:exported="true"
            android:windowSoftInputMode="adjustNothing"
            android:configChanges="orientation|screenSize|screenLayout|smallestScreenSize|uiMode|keyboard|keyboardHidden|navigation|density|fontScale|locale|layoutDirection">
            <meta-data
                android:name="dev.rune.lib_name"
                android:value="{4}" />
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>
        <provider
            android:name="dev.rune.RuneClipboardProvider"
            android:authorities="{1}.rune.clipboard"
            android:exported="false"
            android:grantUriPermissions="true" />
    </application>
</manifest>
"#;

const IOS_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>{0}</string>
    <key>CFBundleExecutable</key>
    <string>$(EXECUTABLE_NAME)</string>
    <key>CFBundleIdentifier</key>
    <string>{1}</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>$(PRODUCT_NAME)</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>{2}</string>
    <key>CFBundleVersion</key>
    <string>{3}</string>
    <key>LSRequiresIPhoneOS</key>
    <true/>
    <key>UILaunchScreen</key>
    <dict/>
    <key>UISupportedInterfaceOrientations</key>
    <array>
        <string>UIInterfaceOrientationPortrait</string>
        <string>UIInterfaceOrientationLandscapeLeft</string>
        <string>UIInterfaceOrientationLandscapeRight</string>
    </array>
    <key>MinimumOSVersion</key>
    <string>{5}</string>
</dict>
</plist>
"#;

const IOS_VIEW: &str = r#"// iOS 宿主视图：把 Rune 的 UIView 嵌进 SwiftUI。
//
// 用法：把本文件加入 Xcode 工程（与 lib{0}.a / {0}.xcframework 一起），
// 在 ContentView 里 `AnderView()`。应用需导出 `{1}_create_view`，
// 返回 +1 retain 的 UIView*，例如：
//
//   #[cfg(target_os = "ios")]
//   #[unsafe(no_mangle)]
//   pub extern "C" fn {1}_create_view() -> *mut std::ffi::c_void {
//       rune::ios::view_app(app::app())
//   }
import SwiftUI

@_silgen_name("{1}_create_view")
private func {1}_create_view() -> UnsafeMutableRawPointer

@_silgen_name("rune_ios_view_destroy")
private func rune_ios_view_destroy(_ view: UnsafeMutableRawPointer)

struct AnderView: UIViewRepresentable {
    func makeUIView(context: Context) -> UIView {
        let ptr = {1}_create_view()
        return Unmanaged<UIView>.fromOpaque(ptr).takeUnretainedValue()
    }

    func updateUIView(_ uiView: UIView, context: Context) {}

    static func dismantleUIView(_ uiView: UIView, coordinator: ()) {
        rune_ios_view_destroy(Unmanaged.passUnretained(uiView).toOpaque())
    }
}
"#;

const APPSET_JSON: &str = r#"{
  "images" : [
    {
      "filename" : "icon-1024.png",
      "idiom" : "universal",
      "platform" : "ios",
      "size" : "1024x1024"
    }
  ],
  "info" : {
    "author" : "{0}",
    "version" : 1
  }
}
"#;

const WINDOWS_MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<!-- {0} 的应用程序清单：TaskDialog 需要 comctl32 v6，并声明支持的 Windows 版本。 -->
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="{0}" version="1.0.0.0"/>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
</assembly>
"#;

const ICON_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 256 256">
  <rect width="256" height="256" fill="#2f6feb" stroke="#ffffff" stroke-width="2"/>
  <circle cx="128" cy="128" r="64" fill="#ffffff"/>
</svg>
"##;

// ---------------------------------------------------------------- 项目探测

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

// ---------------------------------------------------------------- 默认图标

/// 默认图的几何：蓝色底 + 白色圆。1-bit 索引 PNG 让默认图标保持几百 KB。
pub(crate) fn in_circle(x: u32, y: u32, size: u32) -> bool {
    // 1px 白边让图标在深色 Dock/任务栏上有轮廓，也让默认图的两个字节可验证。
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
        let mut byte = 0u8;
        for x in 0..size {
            byte = (byte << 1) | u8::from(in_circle(x, y, size));
            if x % 8 == 7 {
                raw.push(byte);
                byte = 0;
            }
        }
        if !size.is_multiple_of(8) {
            raw.push(byte << (8 - size % 8));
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
