//! Windows：cargo xwin 构建、PE 清单校验、产物检查。

use std::fs;
use std::path::{Path, PathBuf};

use crate::prelude::*;

pub(crate) const WINDOWS_TRIPLE: &str = "x86_64-pc-windows-msvc";

/// `[rune-pkg.windows]` 显式路径优先，否则按 bin 名落到约定目录。
pub(crate) fn win_asset(root: &Path, configured: &str, bin: &str, ext: &str) -> PathBuf {
    if configured.is_empty() {
        root.join(format!("packaging/windows/{bin}.{ext}"))
    } else {
        root.join(configured)
    }
}

/// Windows：交叉编译产物存在时直接打包，否则交给 rune 在当前主机上构建。
pub(crate) fn windows(root: &Path, args: &[String]) -> Result<(), String> {
    let cfg = load_config(root)?;
    let profile = profile_of(args)?.dir();
    let (args, out) = take_out(args)?;
    let layout = Layout::new(root, &cfg, Platform::Windows, out.as_deref(), profile);
    let dry_run = args.iter().any(|a| a == "--dry-run");
    let triple = required_value(&args, "--target")?.unwrap_or(WINDOWS_TRIPLE);
    let exe = root
        .join("target")
        .join(triple)
        .join(profile)
        .join(format!("{}.exe", cfg.bin));

    let mut argv = vec!["bundle".to_string()];
    if !args
        .iter()
        .any(|a| a == "--target" || a.starts_with("--target="))
    {
        argv.push("--target".to_string());
        argv.push(WINDOWS_TRIPLE.to_string());
    }
    if !args
        .iter()
        .any(|a| a == "--format" || a.starts_with("--format="))
    {
        argv.push("--format".to_string());
        argv.push("win-zip,win-setup".to_string());
    }
    // `--release` 是 bundle 的默认 profile，上游不认这个开关；其余原样传。
    for arg in &args {
        if arg != "--release" {
            argv.push(arg.to_string());
        }
    }
    argv.push("--out-dir".to_string());
    argv.push(layout.dir().to_string_lossy().into_owned());

    let explicit_bin = required_value(&args, "--bin-path")?;
    let bundled = explicit_bin
        .map(PathBuf::from)
        .or_else(|| exe.is_file().then(|| exe.clone()));
    // 懒人路径：缺 exe 就地编译一次（macOS/Linux 上走 cargo-xwin），已有时不碰。
    let mut bundled = bundled;
    if bundled.is_none() && !dry_run {
        let (program, plan) = windows_build_plan(profile, triple);
        let borrow: Vec<&str> = plan.iter().map(String::as_str).collect();
        run(&program, &borrow, root)
            .map_err(|why| format!("{why}（交叉编译需要 cargo install cargo-xwin --locked）"))?;
        if !exe.is_file() {
            return Err(format!("编译后仍找不到 {}", exe.display()));
        }
        bundled = Some(exe.clone());
    }
    if let Some(bin) = &bundled {
        // `--dry-run` 只打计划：不读 33 MB 的 exe，也不因为产物缺席就判失败。
        if !dry_run {
            check_windows_bin(root, bin)?;
        }
        if explicit_bin.is_none() {
            argv.push("--bin-path".to_string());
            argv.push(bin.to_string_lossy().into_owned());
        }
    }
    // rune.toml 的图标是 macOS 的 .icns；Windows 包里该放 .ico。
    if !argv
        .iter()
        .any(|a| a == "--icon" || a.starts_with("--icon="))
    {
        let icon = win_asset(root, &cfg.windows.icon, &cfg.bin, "ico");
        if icon.is_file() {
            argv.push("--icon".to_string());
            argv.push(icon.to_string_lossy().into_owned());
        }
    }
    rune(root, &argv, &[])?;
    if !dry_run {
        layout.record(&cfg)?;
    }
    Ok(())
}

/// 缺 exe 时的编译命令：Windows 主机直接 `cargo build`，其它主机用 `cargo xwin`。
pub(crate) fn windows_build_plan(profile: &str, triple: &str) -> (String, Vec<String>) {
    let mut args = vec!["build".to_string()];
    if profile == "release" {
        args.push("--release".to_string());
    }
    args.push("--target".to_string());
    args.push(triple.to_string());
    if cfg!(windows) {
        ("cargo".into(), args)
    } else {
        let mut with_xwin = vec!["xwin".to_string()];
        with_xwin.extend(args);
        ("cargo".into(), with_xwin)
    }
}

/// 打包前校验 exe：资源树里必须能取到 RT_MANIFEST/1，且内容与源码清单逐字节一致。
/// 少了语言级的资源树（旧的 `.rsrc` 生成器只写 类型→名字→数据 两层）Windows 查不到
/// 图标与清单；清单不生效时 `TaskDialogIndirect` 的静态导入会让进程加载即失败
/// （0xC0000139）。
pub(crate) fn check_windows_bin(root: &Path, bin: &Path) -> Result<(), String> {
    let bytes = fs::read(bin).map_err(|err| format!("{}: {err}", bin.display()))?;
    let manifest = embedded_manifest(&bytes).ok_or_else(|| {
        format!(
            "{} 里找不到 RT_MANIFEST/1（资源树缺语言级时 Windows 查不到清单与图标）：\
             重新 cargo xwin build --release --target {WINDOWS_TRIPLE}",
            bin.display()
        )
    })?;
    let cfg = load_config(root)?;
    let path = win_asset(root, &cfg.windows.manifest, &cfg.bin, "manifest");
    if !path.is_file() {
        return Ok(());
    }
    let manifest_path = path.display().to_string();
    let expected = fs::read(&path).map_err(|err| format!("{manifest_path}: {err}"))?;
    if manifest != expected.as_slice() {
        return Err(format!(
            "{} 里的清单与 {manifest_path} 不一致：comctl32 v6 不会生效，\
             重新 cargo xwin build --release --target {WINDOWS_TRIPLE}",
            bin.display()
        ));
    }
    Ok(())
}

/// 资源段数据条目里的清单负载：只认标准的 类型→名字→语言→数据 四级树。
/// 资源目录条目的最高位为 1 表示指向子目录，否则直接指向数据。
pub(crate) fn entry_is_dir(target: u32) -> bool {
    target & 0x8000_0000 != 0
}

pub(crate) fn embedded_manifest(bytes: &[u8]) -> Option<&[u8]> {
    let (sections, rsrc_rva) = pe_layout(bytes)?;
    let rsrc = rva_to_offset(&sections, rsrc_rva)?;
    let entry = |dir: usize, want: u32| -> Option<(usize, bool)> {
        let at = rsrc + dir;
        // NumberOfIdEntries 才是数字 id 的条目数（+12 是命名条目的数量）。
        let count = u16::from_le_bytes(bytes.get(at + 14..at + 16)?.try_into().ok()?) as usize;
        (0..count).find_map(|i| {
            let rec = at + 16 + 8 * i;
            let id = u32::from_le_bytes(bytes.get(rec..rec + 4)?.try_into().ok()?);
            if id != want {
                return None;
            }
            let target = u32::from_le_bytes(bytes.get(rec + 4..rec + 8)?.try_into().ok()?);
            Some(((target & 0x7fff_ffff) as usize, entry_is_dir(target)))
        })
    };

    let (types, is_dir) = entry(0, 24)?;
    if !is_dir {
        return None;
    }
    let (names, is_dir) = entry(types, 1)?;
    if !is_dir {
        return None;
    }
    // 语言目录的第一条就是负载；语言级若又是个目录，树就是坏的。
    let languages = rsrc + names;
    let count = u16::from_le_bytes(bytes.get(languages + 14..languages + 16)?.try_into().ok()?);
    if count == 0 {
        return None;
    }
    let target = u32::from_le_bytes(bytes.get(languages + 20..languages + 24)?.try_into().ok()?);
    if target & 0x8000_0000 != 0 {
        return None;
    }
    let leaf = rsrc + (target & 0x7fff_ffff) as usize;
    let data_rva = u32::from_le_bytes(bytes.get(leaf..leaf + 4)?.try_into().ok()?);
    let size = u32::from_le_bytes(bytes.get(leaf + 4..leaf + 8)?.try_into().ok()?) as usize;
    let offset = rva_to_offset(&sections, data_rva)?;
    bytes.get(offset..offset + size)
}

/// PE 里校验清单需要的两样东西：段表与资源目录 RVA。
/// (VirtualAddress, VirtualSize, PointerToRawData, SizeOfRawData)
pub(crate) type PeSection = (u32, u32, u32, u32);

/// PE 里校验清单需要的两样东西：段表与资源目录 RVA。
pub(crate) fn pe_layout(bytes: &[u8]) -> Option<(Vec<PeSection>, u32)> {
    let lfanew = u32::from_le_bytes(bytes.get(0x3c..0x40)?.try_into().ok()?) as usize;
    let header = bytes.get(lfanew..lfanew + 24)?;
    if &header[..4] != b"PE\0\0" {
        return None;
    }
    let count = u16::from_le_bytes([header[6], header[7]]) as usize;
    let optional = lfanew + 24;
    let optional_size = u16::from_le_bytes([header[20], header[21]]) as usize;
    let magic = u16::from_le_bytes([*bytes.get(optional)?, *bytes.get(optional + 1)?]);
    let dirs = optional + if magic == 0x20b { 112 } else { 96 };
    let rsrc_rva = u32::from_le_bytes(bytes.get(dirs + 16..dirs + 20)?.try_into().ok()?);
    let table = optional + optional_size;
    let mut sections = Vec::with_capacity(count);
    for i in 0..count {
        let at = table + 40 * i;
        let vsize = u32::from_le_bytes(bytes.get(at + 8..at + 12)?.try_into().ok()?);
        let va = u32::from_le_bytes(bytes.get(at + 12..at + 16)?.try_into().ok()?);
        let raw_size = u32::from_le_bytes(bytes.get(at + 16..at + 20)?.try_into().ok()?);
        let raw = u32::from_le_bytes(bytes.get(at + 20..at + 24)?.try_into().ok()?);
        sections.push((va, vsize, raw, raw_size));
    }
    Some((sections, rsrc_rva))
}

pub(crate) fn rva_to_offset(sections: &[PeSection], rva: u32) -> Option<usize> {
    sections.iter().find_map(|&(va, vsize, raw, raw_size)| {
        (rva >= va && rva < va + vsize.max(raw_size)).then(|| raw as usize + (rva - va) as usize)
    })
}
