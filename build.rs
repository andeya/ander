// Windows 目标的 exe 图标：把 packaging/windows/ander.ico 编进二进制。
// 其他平台（含 macOS 上交叉编译到 Windows 的宿主编译器）不做任何事。
//
// 两步：有资源编译器时交给 embed-resource（Windows 原生 rc.exe、或装了 llvm-rc 的
// 环境）；没有时（macOS 上 cargo xwin 只提供 clang-cl/lld-link）用本文件的 `.rsrc`
// 生成器兜底。embed-resource 在缺编译器时只会返回 NotAttempted，不会让构建失败——
// 之前就是这么静默丢掉了整个资源段，exe 在资源管理器里没有图标。

use std::fs;
use std::path::{Path, PathBuf};

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;

fn main() {
    println!("cargo:rerun-if-changed=packaging/windows/ander.rc");
    println!("cargo:rerun-if-changed=packaging/windows/ander.ico");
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
    let out_dir = std::env::var("OUT_DIR").map_err(|e| format!("没有 OUT_DIR: {e}"))?;
    let path = Path::new(&out_dir).join("ander-rsrc.o");
    fs::write(&path, icon_object(&icons)).map_err(|e| format!("{}: {e}", path.display()))?;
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

/// `.rsrc` 布局：根目录 → RT_ICON 目录（每张图一个数据条目）+ RT_GROUP_ICON 目录，
/// 随后是各图 PNG 与 GRPICONDIR。目录/条目 id 升序，偏移相对段起点。
fn icon_object(icons: &[Icon<'_>]) -> Vec<u8> {
    let n = icons.len();
    let root = 0;
    let icon_dir = 16 + 2 * 8;
    let group_dir = icon_dir + 16 + 8 * n;
    let leaf_base = group_dir + 16 + 8;
    let mut cursor = align4(leaf_base + 16 * (n + 1));
    let mut icon_blobs = Vec::with_capacity(n);
    for icon in icons {
        icon_blobs.push(cursor);
        cursor = align4(cursor + icon.png.len());
    }
    let group_blob = cursor;
    let mut group = Vec::with_capacity(6 + 14 * n);
    group.extend(le16(0));
    group.extend(le16(1));
    group.extend(le16(n as u16));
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
    let total = align4(group_blob + group.len());
    let mut data = vec![0u8; total];

    let dir_header = |data: &mut [u8], at: usize, count: u16| {
        data[at + 14..at + 16].copy_from_slice(&le16(count));
    };
    let dir_entry = |data: &mut [u8], at: usize, id: u32, offset: usize, is_dir: bool| {
        data[at..at + 4].copy_from_slice(&le32(id));
        let encoded = offset as u32 | if is_dir { 0x8000_0000 } else { 0 };
        data[at + 4..at + 8].copy_from_slice(&le32(encoded));
    };
    dir_header(&mut data, root, 2);
    dir_entry(&mut data, root + 16, RT_ICON, icon_dir, true);
    dir_entry(&mut data, root + 24, RT_GROUP_ICON, group_dir, true);

    dir_header(&mut data, icon_dir, n as u16);
    for i in 0..n {
        dir_entry(
            &mut data,
            icon_dir + 16 + 8 * i,
            i as u32 + 1,
            leaf_base + 16 * i,
            false,
        );
    }
    dir_header(&mut data, group_dir, 1);
    dir_entry(&mut data, group_dir + 16, 1, leaf_base + 16 * n, false);

    let mut leaves = Vec::with_capacity(n + 1);
    for i in 0..n {
        let leaf = leaf_base + 16 * i;
        leaves.push(leaf);
        data[leaf..leaf + 4].copy_from_slice(&le32(icon_blobs[i] as u32));
        data[leaf + 4..leaf + 8].copy_from_slice(&le32(icons[i].png.len() as u32));
    }
    let group_leaf = leaf_base + 16 * n;
    leaves.push(group_leaf);
    data[group_leaf..group_leaf + 4].copy_from_slice(&le32(group_blob as u32));
    data[group_leaf + 4..group_leaf + 8].copy_from_slice(&le32(group.len() as u32));

    for (i, icon) in icons.iter().enumerate() {
        let at = icon_blobs[i];
        data[at..at + icon.png.len()].copy_from_slice(icon.png);
    }
    data[group_blob..group_blob + group.len()].copy_from_slice(&group);

    coffer_section(".rsrc", &data, &leaves)
}

/// 单段 COFF：段头 + 原始数据 + ADDR32NB 重定位（指向 `.rsrc` 段符号）+ 符号表。
fn coffer_section(name: &str, data: &[u8], reloc_at: &[usize]) -> Vec<u8> {
    let header_len = 20 + 40;
    let raw_ptr = header_len;
    let reloc_ptr = raw_ptr + data.len();
    let reloc_len = 10 * reloc_at.len();
    let sym_ptr = align4(reloc_ptr + reloc_len);
    let sym_count = 2u32; // 段符号 + 它的 aux 记录

    let mut out = Vec::with_capacity(sym_ptr + 18 * sym_count as usize + 4);
    // IMAGE_FILE_HEADER：x86-64、1 个段、无时间戳。
    out.extend(le16(0x8664));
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
