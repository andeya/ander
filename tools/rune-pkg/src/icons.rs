//! 从一张 1024 PNG 派生 macOS/Windows/Android/iOS 图标。

use std::fs;
use std::path::Path;

use crate::prelude::*;

// ---------------------------------------------------------------- 图标

pub(crate) const ICON_SIZES: [u32; 6] = [16, 32, 64, 128, 256, 512];

/// 从 `assets/icon-1024.png` 派生所有平台图标。只依赖 macOS 自带的 sips / iconutil。
pub(crate) fn icons(root: &Path) -> Result<(), String> {
    let cfg = bundle_config(root)?;
    let src = root.join(&cfg.paths.icon_source);
    if !src.is_file() {
        return Err(format!(
            "缺少图标源 {}（在 rune.toml 的 [rune-pkg] icon_source 指定）",
            src.display()
        ));
    }
    if !in_path("sips") || !in_path("iconutil") {
        return Err("重生成图标需要 macOS 自带的 sips 与 iconutil".into());
    }
    // 带 pid：两个终端同时跑 `cargo pkg icons` 不会互删对方的中间产物。
    let tmp = std::env::temp_dir().join(format!("{}-iconset-{}", cfg.bin, std::process::id()));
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
            &root.join(&cfg.paths.mac_icon).to_string_lossy(),
        ],
        root,
    )?;

    // 运行时 / 文档用 256。
    resize(256, &root.join(&cfg.paths.runtime_icon))?;

    // Android mipmap（mdpi..xxxhdpi）。
    for (density, size) in [
        ("mdpi", 48),
        ("hdpi", 72),
        ("xhdpi", 96),
        ("xxhdpi", 144),
        ("xxxhdpi", 192),
    ] {
        let dir = root
            .join(&cfg.paths.android_res)
            .join(format!("mipmap-{density}"));
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        resize(size, &dir.join("ic_launcher.png"))?;
    }

    // iOS：单张 1024。
    let ios_icon = root.join(&cfg.paths.ios_iconset).join("icon-1024.png");
    if let Some(parent) = ios_icon.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::copy(&src, ios_icon).map_err(|e| e.to_string())?;

    // Windows .ico：PNG 内嵌的多尺寸图标。
    let mut images = Vec::new();
    for size in [16u32, 24, 32, 48, 64, 128, 256] {
        let png = tmp.join(format!("win-{size}.png"));
        resize(size, &png)?;
        images.push((size, fs::read(&png).map_err(|e| e.to_string())?));
    }
    fs::write(
        win_asset(root, &cfg.paths.win_icon, &cfg.bin, "ico"),
        ico(&images),
    )
    .map_err(|e| e.to_string())?;

    let _ = fs::remove_dir_all(&tmp);
    println!("图标已重生成：icns / 256 png / android mipmap / ios appiconset / windows ico");
    Ok(())
}

/// 最小 ICO 写入：ICONDIR + 每张图一条 16 字节的 ICONDIRENTRY，负载是 PNG。
pub(crate) fn ico(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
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
