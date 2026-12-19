//! `cargo pkg` 的实现：把各平台的打包、图标与版本号收敛到一个入口。
//!
//! 只做三件事：定位仓库根、调用 `scripts/` 里的脚本、维护「版本号只有一个来源」。
//! 不引入第三方依赖，保证 `cargo pkg` 在任何机器上都能先跑起来。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("tools/xtask 位于仓库根下")
        .to_path_buf();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((cmd, rest)) = args.split_first() else {
        usage();
        std::process::exit(2);
    };

    let result = match cmd.as_str() {
        "mac" => script(&root, "scripts/package-macos.sh", rest),
        "android" => script(&root, "scripts/package-android.sh", rest),
        "ios" => script(&root, "scripts/package-ios.sh", rest),
        "windows" => windows(&root, rest),
        "icons" => icons(&root),
        "version" => version(&root, rest),
        "verify" => verify(&root),
        "-h" | "--help" | "help" => {
            usage();
            Ok(())
        }
        other => Err(format!("未知子命令 `{other}`（cargo pkg --help 看用法）")),
    };

    if let Err(why) = result {
        eprintln!("error: {why}");
        std::process::exit(1);
    }
}

fn usage() {
    print!(
        "\
cargo pkg — Ander 的脚本入口

  cargo pkg mac     [--release] [--dmg] [--out DIR]   打包 macOS .app / dmg
  cargo pkg android [--abi arm64-v8a] [--release]     打包 APK
  cargo pkg ios     [--release] [--out DIR]           产出 iOS 静态库 + Xcode 模板
  cargo pkg windows [--release]                       打包 exe（需在 Windows 上执行）
  cargo pkg icons                                     从 assets/icon-1024.png 重生成各平台图标
  cargo pkg version X.Y.Z                             同步 Cargo.toml 与各平台清单里的版本号
  cargo pkg verify                                    跑测试 + 三个场景的无头快照
"
    );
}

// ---------------------------------------------------------------- 脚本转发

fn script(root: &Path, rel: &str, args: &[String]) -> Result<(), String> {
    let path = root.join(rel);
    if !path.is_file() {
        return Err(format!("找不到脚本 {}", path.display()));
    }
    let mut argv = vec![path.to_string_lossy().into_owned()];
    argv.extend(args.iter().cloned());
    run("bash", &borrow(&argv), root)
}

fn windows(root: &Path, args: &[String]) -> Result<(), String> {
    if !cfg!(windows) {
        return Err("Windows 包要在 Windows 上打（MSVC 工具链）：\
            在仓库根执行 `pwsh scripts/package-windows.ps1 -Release`"
            .into());
    }
    let script = root.join("scripts/package-windows.ps1");
    let mut argv = vec![
        "-NoProfile".to_owned(),
        "-File".to_owned(),
        script.to_string_lossy().into_owned(),
    ];
    if args.is_empty() {
        argv.push("-Release".to_owned());
    } else {
        argv.extend(args.iter().cloned());
    }
    run("pwsh", &borrow(&argv), root)
}

fn borrow(args: &[String]) -> Vec<&str> {
    args.iter().map(String::as_str).collect()
}

fn run(program: &str, args: &[&str], cwd: &Path) -> Result<(), String> {
    println!("+ {program} {}", args.join(" "));
    let status = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .status()
        .map_err(|e| format!("无法执行 {program}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} 退出码 {status}"))
    }
}

// ---------------------------------------------------------------- 版本号

/// `version` 是唯一的版本来源：Cargo.toml。其余清单只被同步，不被手工编辑。
fn version(root: &Path, args: &[String]) -> Result<(), String> {
    let Some(next) = args.first() else {
        return Err("用法：cargo pkg version X.Y.Z".into());
    };
    let parts: Vec<&str> = next.split('.').collect();
    if parts.len() != 3 || parts.iter().any(|p| p.parse::<u32>().is_err()) {
        return Err(format!("版本号要写成 X.Y.Z：{next}"));
    }
    let code = version_code(next)?;

    let cargo = root.join("Cargo.toml");
    let text = fs::read_to_string(&cargo).map_err(|e| e.to_string())?;
    let text = set_cargo_version(&text, next)?;
    fs::write(&cargo, text).map_err(|e| e.to_string())?;

    for plist in ["packaging/macos/Info.plist", "packaging/ios/Info.plist"] {
        let path = root.join(plist);
        let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let text = set_plist_string(&text, "CFBundleShortVersionString", next);
        let text = set_plist_string(&text, "CFBundleVersion", &code.to_string());
        fs::write(&path, text).map_err(|e| e.to_string())?;
    }

    let manifest = root.join("packaging/android/AndroidManifest.xml");
    let text = fs::read_to_string(&manifest).map_err(|e| e.to_string())?;
    let text = set_xml_attr(&text, "android:versionCode", &code.to_string())?;
    let text = set_xml_attr(&text, "android:versionName", next)?;
    fs::write(&manifest, text).map_err(|e| e.to_string())?;

    println!("版本 → {next}（versionCode {code}）");
    Ok(())
}

/// 只改 `[package]` 段里的 `version`，依赖表里的版本号不动；其余字节原样保留。
fn set_cargo_version(text: &str, next: &str) -> Result<String, String> {
    let header_end = text
        .find("\n[")
        .ok_or_else(|| "Cargo.toml 缺少 [package] 段".to_string())?;
    let package = &text[..header_end];
    let key = "version = \"";
    let start = match package.find(&format!("\n{key}")) {
        Some(i) => i + 1,
        None if package.starts_with(key) => 0,
        None => return Err("Cargo.toml 的 [package] 段里没有 version".into()),
    };
    let value_start = start + key.len();
    let value_end = text[value_start..]
        .find('"')
        .map(|i| value_start + i)
        .ok_or_else(|| "version 的值没有闭合引号".to_string())?;
    Ok(format!(
        "{}version = \"{next}{}",
        &text[..start],
        &text[value_end..]
    ))
}

/// 0.1.0 → 100，与 scripts/lib.sh 的 `ander_version_code` 一致。
fn version_code(v: &str) -> Result<u32, String> {
    let mut it = v.split('.');
    let mut num = || -> Result<u32, String> {
        it.next()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| format!("版本号要写成 X.Y.Z：{v}"))
    };
    Ok(num()? * 10_000 + num()? * 100 + num()?)
}

fn set_plist_string(text: &str, key: &str, value: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        out.push_str(line);
        out.push('\n');
        if line.trim() == format!("<key>{key}</key>") {
            if let Some(old) = lines.next() {
                let indent: String = old.chars().take_while(|c| c.is_whitespace()).collect();
                out.push_str(&format!("{indent}<string>{value}</string>\n"));
            }
        }
    }
    out
}

/// 把 `attr="..."` 的值换成 `value`，不依赖旧值（幂等）。
fn set_xml_attr(text: &str, attr: &str, value: &str) -> Result<String, String> {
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

// ---------------------------------------------------------------- 图标

const ICON_SIZES: [u32; 6] = [16, 32, 64, 128, 256, 512];

/// 从 `assets/icon-1024.png` 派生所有平台图标。只依赖 macOS 自带的 sips / iconutil。
fn icons(root: &Path) -> Result<(), String> {
    let src = root.join("assets/icon-1024.png");
    if !src.is_file() {
        return Err("缺少 assets/icon-1024.png（先用 SVG 工具从 assets/icon.svg 导出）".into());
    }
    let tmp = std::env::temp_dir().join("ander-iconset");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;

    let resize = |size: u32, out: &Path| -> Result<(), String> {
        run(
            "sips",
            &[
                "-z",
                &size.to_string(),
                &size.to_string(),
                &src.to_string_lossy(),
                "--out",
                &out.to_string_lossy(),
            ],
            root,
        )
    };

    // macOS .icns：16..512 各带 @2x。
    let iconset = tmp.join("AppIcon.iconset");
    fs::create_dir_all(&iconset).map_err(|e| e.to_string())?;
    for size in ICON_SIZES {
        resize(size, &iconset.join(format!("icon_{size}x{size}.png")))?;
        resize(
            size * 2,
            &iconset.join(format!("icon_{size}x{size}@2x.png")),
        )?;
    }
    run(
        "iconutil",
        &[
            "-c",
            "icns",
            &iconset.to_string_lossy(),
            "-o",
            &root.join("packaging/macos/AppIcon.icns").to_string_lossy(),
        ],
        root,
    )?;

    // 运行时 / 文档用 256。
    resize(256, &root.join("assets/icon-256.png"))?;

    // Android mipmap（mdpi..xxxhdpi）。
    for (density, size) in [
        ("mdpi", 48),
        ("hdpi", 72),
        ("xhdpi", 96),
        ("xxhdpi", 144),
        ("xxxhdpi", 192),
    ] {
        let dir = root
            .join("packaging/android/res")
            .join(format!("mipmap-{density}"));
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        resize(size, &dir.join("ic_launcher.png"))?;
    }

    // iOS：单张 1024。
    fs::copy(
        &src,
        root.join("packaging/ios/AppIcon.appiconset/icon-1024.png"),
    )
    .map_err(|e| e.to_string())?;

    // Windows .ico：PNG 内嵌的多尺寸图标。
    let mut images = Vec::new();
    for size in [16u32, 24, 32, 48, 64, 128, 256] {
        let png = tmp.join(format!("win-{size}.png"));
        resize(size, &png)?;
        images.push((size, fs::read(&png).map_err(|e| e.to_string())?));
    }
    fs::write(root.join("packaging/windows/ander.ico"), ico(&images)).map_err(|e| e.to_string())?;

    println!("图标已重生成：icns / 256 png / android mipmap / ios appiconset / windows ico");
    Ok(())
}

/// 最小 ICO 写入：ICONDIR + 每张图一条 16 字节的 ICONDIRENTRY，负载是 PNG。
fn ico(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, png) in images {
        let dim = if *size >= 256 { 0 } else { *size as u8 };
        out.push(dim);
        out.push(dim);
        out.push(0);
        out.push(0);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in images {
        out.extend_from_slice(png);
    }
    out
}

// ---------------------------------------------------------------- 验证

/// 测试 + 三个场景的无头快照；快照强制 CPU 渲染（老 macOS 的 Metal 探测会崩）。
fn verify(root: &Path) -> Result<(), String> {
    run("cargo", &["test"], root)?;
    let out = std::env::temp_dir();
    for scene in ["home", "settings", "rent"] {
        let png = out.join(format!("ander-verify-{scene}.png"));
        let _ = fs::remove_file(&png);
        let status = Command::new("cargo")
            .args([
                "run",
                "--quiet",
                "--",
                "--snap",
                &png.to_string_lossy(),
                "--scene",
                scene,
                "--size",
                "1120x736",
                "--scale",
                "1",
            ])
            .env(
                "RUNE_CPU_FIRST",
                std::env::var("RUNE_CPU_FIRST").unwrap_or_else(|_| "only".into()),
            )
            .current_dir(root)
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("场景 {scene} 快照失败"));
        }
        let bytes = fs::metadata(&png).map(|m| m.len()).unwrap_or(0);
        if bytes < 5_000 {
            return Err(format!(
                "场景 {scene} 快照只有 {bytes} 字节，疑似空白：{}",
                png.display()
            ));
        }
        println!("==> {scene}: {} KiB", bytes / 1024);
    }
    Ok(())
}
