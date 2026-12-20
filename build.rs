// Windows 目标的 exe 资源：图标（packaging/windows/ander.ico）与应用程序清单
// （packaging/windows/ander.manifest：comctl32 v6 + 支持的 Windows 版本）。
// 非 Windows 目标不做任何事；macOS 上交叉编译到 Windows 仍会生成 `.rsrc` 资源。
//
// 两步：有资源编译器时交给 embed-resource（Windows 原生 rc.exe、或装了 llvm-rc 的
// 环境）；没有时（macOS 上 cargo xwin 只提供 clang-cl/lld-link）用本文件的 `.rsrc`
// 生成器兜底。embed-resource 在缺编译器时只会返回 NotAttempted，不会让构建失败——
// 之前就是这么静默丢掉了整个资源段，exe 在资源管理器里没有图标。

use std::fs;
use std::path::{Path, PathBuf};

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const RT_MANIFEST: u32 = 24;
/// 资源语言：`rc.exe` 默认写 1033（en-US），这里保持一致。
const LANG_EN_US: u32 = 0x0409;

fn main() {
    println!("cargo:rerun-if-changed=packaging/windows/ander.rc");
    println!("cargo:rerun-if-changed=packaging/windows/ander.ico");
    println!("cargo:rerun-if-changed=packaging/windows/ander.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    match embed_resource::compile("packaging/windows/ander.rc", embed_resource::NONE) {
        embed_resource::CompilationResult::Ok | embed_resource::CompilationResult::NotWindows => {
            return;
        }
        embed_resource::CompilationResult::Failed(why) => {
            panic!("Windows 资源编译失败：{why}");
        }
        embed_resource::CompilationResult::NotAttempted(why) => {
            eprintln!("windows 资源编译器不可用（{why}），改用内置 .rsrc 生成器");
        }
    }

    match builtin_rsrc() {
        Ok(object) => println!("cargo:rustc-link-arg={}", object.display()),
        Err(why) => panic!("生成 Windows 图标资源失败：{why}"),
    }
}

/// 把 `.ico` 包成 lld-link 能直接链接的 COFF 对象：`.rsrc` 段里是资源树，
/// 数据条目的 RVA 用 ADDR32NB 重定位交给链接器填。
fn builtin_rsrc() -> Result<PathBuf, String> {
    let ico = fs::read("packaging/windows/ander.ico")
        .map_err(|e| format!("读不到 packaging/windows/ander.ico: {e}"))?;
    let icons = parse_ico(&ico)?;
    let manifest = fs::read("packaging/windows/ander.manifest")
        .map_err(|e| format!("读不到 packaging/windows/ander.manifest: {e}"))?;

    let mut entries: Vec<(u32, u32, Vec<u8>)> = icons
        .iter()
        .enumerate()
        .map(|(i, icon)| (RT_ICON, i as u32 + 1, icon.png.to_vec()))
        .collect();
    entries.push((RT_GROUP_ICON, 1, group_icon(&icons)));
    entries.push((RT_MANIFEST, 1, manifest));
    entries.sort_by_key(|(kind, id, _)| (*kind, *id));

    let out_dir = std::env::var("OUT_DIR").map_err(|e| format!("没有 OUT_DIR: {e}"))?;
    let path = Path::new(&out_dir).join("ander-rsrc.o");
    fs::write(&path, resource_object(&entries)).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

struct Icon<'a> {
    width: u8,
    height: u8,
    bpp: u16,
    png: &'a [u8],
}

/// ICONDIR + ICONDIRENTRY[]：只取宽度/高度/位深与 PNG 负载，尺寸字节原样保留
/// （256 在 ICO 里存成 0）。
fn parse_ico(bytes: &[u8]) -> Result<Vec<Icon<'_>>, String> {
    let count = bytes
        .get(4..6)
        .map(|b| u16::from_le_bytes([b[0], b[1]]) as usize)
        .ok_or("ICO 目录被截断")?;
    if count == 0 {
        return Err("ICO 里没有图像".into());
    }
    let mut icons = Vec::with_capacity(count);
    for i in 0..count {
        let at = 6 + 16 * i;
        let entry = bytes.get(at..at + 16).ok_or("ICO 目录被截断")?;
        let size = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let off = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        let png = bytes
            .get(off..off + size)
            .ok_or_else(|| format!("ICO 第 {i} 张图的数据越界"))?;
        icons.push(Icon {
            width: entry[0],
            height: entry[1],
            bpp: u16::from_le_bytes([entry[6], entry[7]]),
            png,
        });
    }
    Ok(icons)
}

fn align4(n: usize) -> usize {
    (n + 3) & !3
}

fn le16(v: u16) -> [u8; 2] {
    v.to_le_bytes()
}

fn le32(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

/// GRPICONDIR：把 RT_ICON 的各尺寸登记成一组，资源管理器据此挑尺寸。
fn group_icon(icons: &[Icon<'_>]) -> Vec<u8> {
    let mut group = Vec::with_capacity(6 + 14 * icons.len());
    group.extend(le16(0));
    group.extend(le16(1));
    group.extend(le16(icons.len() as u16));
    for (i, icon) in icons.iter().enumerate() {
        group.push(icon.width);
        group.push(icon.height);
        group.push(0);
        group.push(0);
        group.extend(le16(1));
        group.extend(le16(icon.bpp));
        group.extend(le32(icon.png.len() as u32));
        group.extend(le16(i as u16 + 1));
    }
    group
}

/// `.rsrc` 布局：根目录 → 类型目录 → 名字目录 → 语言目录 → 数据条目，随后是各资源负载。
/// Windows 只认这四级树；类型/条目 id 升序（调用方排好序），偏移相对段起点。
fn resource_object(entries: &[(u32, u32, Vec<u8>)]) -> Vec<u8> {
    let mut types: Vec<(u32, usize, usize)> = Vec::new(); // (类型, 起始下标, 条目数)
    for (i, (kind, _, _)) in entries.iter().enumerate() {
        match types.last_mut() {
            Some((current, _, count)) if current == kind => *count += 1,
            _ => types.push((*kind, i, 1)),
        }
    }

    let mut type_dirs = Vec::with_capacity(types.len());
    let mut cursor = 16 + 8 * types.len();
    for (_, _, count) in &types {
        type_dirs.push(cursor);
        cursor += 16 + 8 * count;
    }
    // 每个名字再带一个语言目录：Windows 按 类型 → 名字 → 语言 → 数据 逐级查找，
    // 少了语言这一级，任务栏图标和应用程序清单都查不到。
    let mut name_dirs = Vec::with_capacity(entries.len());
    for _ in entries {
        name_dirs.push(cursor);
        cursor += 16 + 8;
    }
    let leaf_base = cursor;
    let mut blobs = Vec::with_capacity(entries.len());
    cursor = align4(leaf_base + 16 * entries.len());
    for (_, _, payload) in entries {
        blobs.push(cursor);
        cursor = align4(cursor + payload.len());
    }
    let mut data = vec![0u8; cursor];

    let dir_header = |data: &mut [u8], at: usize, count: usize| {
        data[at + 14..at + 16].copy_from_slice(&le16(count as u16));
    };
    let dir_entry = |data: &mut [u8], at: usize, id: u32, offset: usize, is_dir: bool| {
        data[at..at + 4].copy_from_slice(&le32(id));
        let encoded = offset as u32 | if is_dir { 0x8000_0000 } else { 0 };
        data[at + 4..at + 8].copy_from_slice(&le32(encoded));
    };

    dir_header(&mut data, 0, types.len());
    for (i, (kind, _, _)) in types.iter().enumerate() {
        dir_entry(&mut data, 16 + 8 * i, *kind, type_dirs[i], true);
    }
    for (i, (_, start, count)) in types.iter().enumerate() {
        let at = type_dirs[i];
        dir_header(&mut data, at, *count);
        for j in 0..*count {
            dir_entry(
                &mut data,
                at + 16 + 8 * j,
                entries[start + j].1,
                name_dirs[start + j],
                true,
            );
        }
    }

    // 语言级：一个名字下挂一个语言目录（资源都标成 en-US，和 rc.exe 的默认一致）。
    for (i, _) in entries.iter().enumerate() {
        let at = name_dirs[i];
        dir_header(&mut data, at, 1);
        dir_entry(&mut data, at + 16, LANG_EN_US, leaf_base + 16 * i, false);
    }

    let mut leaves = Vec::with_capacity(entries.len());
    for (i, (_, _, payload)) in entries.iter().enumerate() {
        let leaf = leaf_base + 16 * i;
        leaves.push(leaf);
        data[leaf..leaf + 4].copy_from_slice(&le32(blobs[i] as u32));
        data[leaf + 4..leaf + 8].copy_from_slice(&le32(payload.len() as u32));
        let at = blobs[i];
        data[at..at + payload.len()].copy_from_slice(payload);
    }

    coffer_section(".rsrc", &data, &leaves)
}

/// 单段 COFF：段头 + 原始数据 + ADDR32NB 重定位（指向 `.rsrc` 段符号）+ 符号表。
fn machine_type() -> u16 {
    match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => 0x8664,
        Ok("aarch64") => 0xAA64,
        Ok("x86") => 0x014C,
        other => panic!("unsupported Windows target architecture for .rsrc: {other:?}"),
    }
}

fn coffer_section(name: &str, data: &[u8], reloc_at: &[usize]) -> Vec<u8> {
    let header_len = 20 + 40;
    let raw_ptr = header_len;
    let reloc_ptr = raw_ptr + data.len();
    let reloc_len = 10 * reloc_at.len();
    let sym_ptr = align4(reloc_ptr + reloc_len);
    let sym_count = 2u32; // 段符号 + 它的 aux 记录

    let mut out = Vec::with_capacity(sym_ptr + 18 * sym_count as usize + 4);
    // IMAGE_FILE_HEADER：目标 Windows 架构、1 个段、无时间戳。
    out.extend(le16(machine_type()));
    out.extend(le16(1));
    out.extend(le32(0));
    out.extend(le32(sym_ptr as u32));
    out.extend(le32(sym_count));
    out.extend(le16(0));
    out.extend(le16(0));

    // IMAGE_SECTION_HEADER：名字 8 字节左对齐补零。
    let mut section_name = [0u8; 8];
    for (slot, byte) in section_name.iter_mut().zip(name.bytes()) {
        *slot = byte;
    }
    out.extend(section_name);
    out.extend(le32(data.len() as u32)); // VirtualSize
    out.extend(le32(0)); // VirtualAddress
    out.extend(le32(data.len() as u32)); // SizeOfRawData
    out.extend(le32(raw_ptr as u32));
    out.extend(le32(reloc_ptr as u32));
    out.extend(le32(0)); // PointerToLinenumbers
    out.extend(le16(reloc_at.len() as u16));
    out.extend(le16(0));
    out.extend(le32(0x4000_0040)); // INITIALIZED_DATA | MEM_READ

    out.extend(data);
    // IMAGE_RELOCATION：ADDR32NB(0x0003) 指向段符号第 0 条。
    for at in reloc_at {
        out.extend(le32(*at as u32));
        out.extend(le32(0));
        out.extend(le16(0x0003));
    }
    out.resize(sym_ptr, 0);

    out.extend(section_name);
    out.extend(le32(0)); // Value
    out.extend(le16(1)); // SectionNumber
    out.extend(le16(0)); // Type
    out.push(3); // IMAGE_SYM_CLASS_STATIC
    out.push(1); // NumberOfAuxSymbols

    // 段符号的 aux 记录：长度、重定位数、行号数、校验和、关联段号、选择、填充。
    out.extend(le32(data.len() as u32));
    out.extend(le16(reloc_at.len() as u16));
    out.extend(le16(0));
    out.extend(le32(0));
    out.extend(le16(0));
    out.push(0);
    out.extend([0u8; 3]);

    out.extend(le32(4)); // 空字符串表（只有长度前缀）
    out
}
