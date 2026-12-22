//! Derive macOS/Windows/Android/iOS icons from a single 1024 PNG.

use std::fs;
use std::path::{Path, PathBuf};

use crate::prelude::*;

// ---------------------------------------------------------------- Icons

pub(crate) const ICON_SIZES: [u32; 6] = [16, 32, 64, 128, 256, 512];

/// Every file `icons` writes, relative to the project root: mac `.icns`, 256 PNG,
/// five Android mipmaps, iOS 1024, Windows `.ico`.
pub(crate) fn planned_icon_paths(cfg: &Config) -> Vec<PathBuf> {
    let mut paths = vec![
        PathBuf::from(&cfg.icons.mac),
        PathBuf::from(&cfg.icons.runtime),
    ];
    for density in ["mdpi", "hdpi", "xhdpi", "xxhdpi", "xxxhdpi"] {
        paths.push(
            Path::new(&cfg.icons.android)
                .join(format!("mipmap-{density}"))
                .join("ic_launcher.png"),
        );
    }
    paths.push(Path::new(&cfg.icons.ios).join("icon-1024.png"));
    paths.push(if cfg.windows.icon.is_empty() {
        PathBuf::from(format!("packaging/windows/{}.ico", cfg.bin))
    } else {
        PathBuf::from(&cfg.windows.icon)
    });
    paths
}

/// Derive all platform icons from `assets/icon-1024.png`. Depends only on macOS's built-in
/// sips / iconutil.
pub(crate) fn icons(root: &Path, args: &[String]) -> Result<(), String> {
    let mut dry_run = false;
    for arg in args {
        match arg.as_str() {
            "--dry-run" => dry_run = true,
            other => return Err(unknown_arg("icons", other)),
        }
    }
    let cfg = load_config(root)?;
    let src = root.join(&cfg.icons.source);
    if !src.is_file() {
        return Err(format!(
            "missing icon source {} (set it via source in [rune-pkg.icons] in rune.toml)",
            src.display()
        ));
    }
    // The plan lists the paths from config alone: no sips call is needed to know them.
    if dry_run {
        for path in planned_icon_paths(&cfg) {
            println!("would write: {}", root.join(path).display());
        }
        return Ok(());
    }
    if !in_path("sips") || !in_path("iconutil") {
        return Err("regenerating icons needs macOS's built-in sips and iconutil".into());
    }
    let mac_icon = root.join(&cfg.icons.mac);
    let runtime_icon = root.join(&cfg.icons.runtime);
    let win_icon = win_asset(root, &cfg.windows.icon, &cfg.bin, "ico");
    for path in [&mac_icon, &runtime_icon, &win_icon] {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
    }
    // Include the pid so two terminals running `cargo pkg icons` at once don't delete each
    // other's intermediate files.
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

    // macOS .icns: 16..512 each with an @2x variant.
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
            &mac_icon.to_string_lossy(),
        ],
        root,
    )?;

    // 256 for the runtime / docs.
    resize(256, &runtime_icon)?;

    // Android mipmap (mdpi..xxxhdpi).
    for (density, size) in [
        ("mdpi", 48),
        ("hdpi", 72),
        ("xhdpi", 96),
        ("xxhdpi", 144),
        ("xxxhdpi", 192),
    ] {
        let dir = root
            .join(&cfg.icons.android)
            .join(format!("mipmap-{density}"));
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        resize(size, &dir.join("ic_launcher.png"))?;
    }

    // iOS: a single 1024.
    let ios_icon = root.join(&cfg.icons.ios).join("icon-1024.png");
    if let Some(parent) = ios_icon.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::copy(&src, ios_icon).map_err(|e| e.to_string())?;

    // Windows .ico: a multi-size icon with embedded PNGs.
    let mut images = Vec::new();
    for size in [16u32, 24, 32, 48, 64, 128, 256] {
        let png = tmp.join(format!("win-{size}.png"));
        resize(size, &png)?;
        images.push((size, fs::read(&png).map_err(|e| e.to_string())?));
    }
    fs::write(win_icon, ico(&images)).map_err(|e| e.to_string())?;

    let _ = fs::remove_dir_all(&tmp);
    println!("icons regenerated: icns / 256 png / android mipmap / ios appiconset / windows ico");
    Ok(())
}

/// Minimal ICO writer: ICONDIR + one 16-byte ICONDIRENTRY per image, with PNG payloads.
pub(crate) fn ico(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let count = u16::try_from(images.len()).expect("an ICO holds at most 65535 images");
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    let mut offset =
        6 + 16 * u32::try_from(images.len()).expect("an ICO holds at most 65535 images");
    for (size, png) in images {
        let dim = if *size >= 256 {
            0
        } else {
            u8::try_from(*size).expect("ICO dimensions are at most 256")
        };
        let len = u32::try_from(png.len()).expect("an ICO image fits in 4 GiB");
        out.push(dim);
        out.push(dim);
        out.push(0);
        out.push(0);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset = offset
            .checked_add(len)
            .expect("ICO image offsets fit in u32");
    }
    for (_, png) in images {
        out.extend_from_slice(png);
    }
    out
}
