//! Windows `.res` 资源文件生成（零第三方依赖）。
//!
//! macOS/Linux 交叉打包没有 `rc.exe`/`llvm-rc`，但 `rune bundle` 的 Windows 产物要求
//! exe 内嵌 manifest 与图标（`check_windows_bin` 按字节比对）。本模块直接按微软
//! `.res` 二进制格式写出资源树，`lld-link` 与 MSVC `link.exe` 都接受 `.res` 作为链接输入。
//!
//! 格式与上游 `rune-update::win_install::resources`（`win-resources` feature）一致，均为
//! LLVM `llvm/lib/Object/WindowsResource.cpp` 解析器接受的布局：
//! - 文件头是 32 字节空条目（`DataSize=0 HeaderSize=0x20` + `0xffff` 转义 ID 0），解析器
//!   整体跳过（`WIN_RES_MAGIC_SIZE` + `WIN_RES_NULL_ENTRY_SIZE`）；
//! - 每条资源：`DataSize(4) HeaderSize(4)=0x20`，Type/Name 各为 `0xffff` 转义 + u16 ID，
//!   `DataVersion(4) MemoryFlags(2) LanguageId(2)=0(语言中立) Version(4) Characteristics(4)`，
//!   然后数据与 4 字节对齐；
//! - 数字 ID 不是高位置位：u16 值 `0xffff` 之后紧跟的 u16 才是 ID，其余值被当作 UTF-16
//!   字符串的第一个码元（`readStringOrId`）。

/// 32 字节文件头：空条目，被解析器整体跳过。
const RES_HEADER_SIZE: u32 = 32;
const ORDINAL_MARKER: u16 = 0xffff;

const RT_ICON: u16 = 3;
pub(crate) const RT_GROUP_ICON: u16 = 14;
const RT_MANIFEST: u16 = 24;

/// Win32 资源内存标志（MOVEABLE=0x0010, PURE=0x0020, DISCARDABLE=0x1000），与上游一致。
const MEM_ICON: u16 = 0x1010;
const MEM_GROUP_ICON: u16 = 0x1030;
const MEM_FIXED_DATA: u16 = 0x0030;

/// 一条 ICO 目录项。
struct IconFrame {
    width: u8,
    height: u8,
    planes: u16,
    bit_count: u16,
    size: u32,
    offset: u32,
}

/// 把 manifest（必选）与 ICO（可选）编译为 `.res` 字节。
///
/// ICO 为标准格式：`u16 reserved=0, u16 type=1, u16 count`，随后 count 条 16 字节目录项；
/// 图像载荷可以是 PNG 或 DIB，原样嵌入（`check_windows_bin` 按载荷字节比对）。
pub(crate) fn generate(manifest: &[u8], icon: Option<&[u8]>) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(manifest.len() + icon.map_or(0, <[u8]>::len) + 64);
    // 32 字节空条目文件头。
    write_header(&mut out, 0, 0, 0, 0);
    if let Some(icon) = icon {
        write_icon_resources(&mut out, icon)?;
    }
    write_entry(&mut out, RT_MANIFEST, 1, MEM_FIXED_DATA, manifest)?;
    Ok(out)
}

/// ICO 目录帧 → `RT_ICON` 载荷 + `RT_GROUP_ICON` 组。
fn write_icon_resources(out: &mut Vec<u8>, icon: &[u8]) -> Result<(), String> {
    let frames = parse_ico(icon)?;
    for (i, frame) in frames.iter().enumerate() {
        let start = frame.offset as usize;
        let end = start + frame.size as usize;
        let data = icon.get(start..end).ok_or_else(|| {
            format!(
                "ICO 第 {} 帧越界：offset={} size={} 文件长度 {}",
                i + 1,
                frame.offset,
                frame.size,
                icon.len()
            )
        })?;
        write_entry(
            out,
            RT_ICON,
            u16::try_from(i + 1).map_err(|_| "ICO 帧数超过 65535".to_string())?,
            MEM_ICON,
            data,
        )?;
    }
    let group = group_icon(&frames)?;
    write_entry(out, RT_GROUP_ICON, 1, MEM_GROUP_ICON, &group)?;
    Ok(())
}

/// 解析 ICO 目录，校验头与边界。
fn parse_ico(icon: &[u8]) -> Result<Vec<IconFrame>, String> {
    if icon.len() < 6 || icon[0..4] != [0, 0, 1, 0] {
        return Err(format!("ICO 头无效（长度 {}）", icon.len()));
    }
    let count = u16::from_le_bytes([icon[4], icon[5]]) as usize;
    if count == 0 {
        return Err("ICO 不含任何图像".to_string());
    }
    let entries_end = 6 + count * 16;
    let bytes = icon
        .get(6..entries_end)
        .ok_or_else(|| format!("ICO 目录越界：{count} 帧需要 {entries_end} 字节"))?;
    let mut frames = Vec::with_capacity(count);
    for (i, entry) in bytes.as_chunks::<16>().0.iter().enumerate() {
        let size = u32::from_le_bytes(entry[8..12].try_into().expect("16 字节目录项"));
        let offset = u32::from_le_bytes(entry[12..16].try_into().expect("16 字节目录项"));
        if size == 0
            || offset
                .checked_add(size)
                .is_none_or(|end| end as usize > icon.len())
        {
            return Err(format!(
                "ICO 第 {} 帧越界：offset={offset} size={size} 文件长度 {}",
                i + 1,
                icon.len()
            ));
        }
        frames.push(IconFrame {
            width: entry[0],
            height: entry[1],
            planes: u16::from_le_bytes([entry[4], entry[5]]),
            bit_count: u16::from_le_bytes([entry[6], entry[7]]),
            size,
            offset,
        });
    }
    Ok(frames)
}

/// `GRPICONDIR`：图标组资源，`Explorer` 用它把 `RT_ICON` 载荷拼成显示用的图标。
fn group_icon(frames: &[IconFrame]) -> Result<Vec<u8>, String> {
    let n = u16::try_from(frames.len()).map_err(|_| "ICO 帧数超过 65535".to_string())?;
    let mut group = Vec::with_capacity(6 + frames.len() * 14);
    group.extend_from_slice(&0u16.to_le_bytes()); // reserved
    group.extend_from_slice(&1u16.to_le_bytes()); // type: icon
    group.extend_from_slice(&n.to_le_bytes());
    for (i, frame) in frames.iter().enumerate() {
        group.push(frame.width);
        group.push(frame.height);
        group.push(0); // color count
        group.push(0); // reserved
        group.extend_from_slice(&frame.planes.to_le_bytes());
        group.extend_from_slice(&frame.bit_count.to_le_bytes());
        group.extend_from_slice(&frame.size.to_le_bytes());
        group.extend_from_slice(
            &u16::try_from(i + 1)
                .map_err(|_| "ICO 帧数超过 65535".to_string())?
                .to_le_bytes(),
        );
    }
    Ok(group)
}

/// 写一条资源：32 字节头 + 数据 + 4 字节对齐。
fn write_entry(
    out: &mut Vec<u8>,
    typ: u16,
    name: u16,
    flags: u16,
    data: &[u8],
) -> Result<(), String> {
    let size = u32::try_from(data.len()).map_err(|_| "资源数据超过 4 GiB".to_string())?;
    write_header(out, size, typ, name, flags);
    out.extend_from_slice(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
    Ok(())
}

fn write_header(out: &mut Vec<u8>, size: u32, typ: u16, name: u16, flags: u16) {
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&RES_HEADER_SIZE.to_le_bytes());
    out.extend_from_slice(&ORDINAL_MARKER.to_le_bytes());
    out.extend_from_slice(&typ.to_le_bytes());
    out.extend_from_slice(&ORDINAL_MARKER.to_le_bytes());
    out.extend_from_slice(&name.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // data version
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // language-neutral
    out.extend_from_slice(&0u32.to_le_bytes()); // version
    out.extend_from_slice(&0u32.to_le_bytes()); // characteristics
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "测试断言用 unwrap 失败即失败")]

    use super::*;

    /// 手工拼一个两帧 PNG ico。
    fn sample_ico() -> Vec<u8> {
        let png1 = b"\x89PNG-frame-one-payload";
        let png2 = b"\x89PNG-frame-two-payload";
        let mut ico = Vec::new();
        ico.extend_from_slice(&[0, 0, 1, 0, 2, 0]); // reserved, type=1, count=2 (LE)
        // ICONDIRENTRY ×2：width/height/colorCount/reserved/planes/bitCount/bytesInRes/imageOffset
        ico.extend_from_slice(&[16, 16, 0, 0, 1, 0, 32, 0]);
        ico.extend_from_slice(&u32::try_from(png1.len()).unwrap().to_le_bytes());
        ico.extend_from_slice(&38u32.to_le_bytes());
        ico.extend_from_slice(&[0, 0, 0, 0, 1, 0, 32, 0]);
        ico.extend_from_slice(&u32::try_from(png2.len()).unwrap().to_le_bytes());
        ico.extend_from_slice(&(38 + u32::try_from(png1.len()).unwrap()).to_le_bytes());
        ico.extend_from_slice(png1);
        ico.extend_from_slice(png2);
        ico
    }

    /// 测试端最小解析器：镜像 LLVM `WindowsResource` 的布局，逐条核对。
    fn parse_entries(res: &[u8]) -> Vec<(u16, u16, u16, Vec<u8>)> {
        let mut pos = 32; // 32 字节空条目文件头
        let mut entries = Vec::new();
        while pos < res.len() {
            let data_size = u32::from_le_bytes(res[pos..pos + 4].try_into().unwrap());
            let header_size = u32::from_le_bytes(res[pos + 4..pos + 8].try_into().unwrap());
            assert_eq!(header_size, 0x20);
            pos += 8;
            let read_id = |pos: &mut usize| -> u16 {
                let flag = u16::from_le_bytes(res[*pos..*pos + 2].try_into().unwrap());
                assert_eq!(flag, 0xffff, "数字 ID 必须用 0xffff 转义");
                *pos += 2;
                let id = u16::from_le_bytes(res[*pos..*pos + 2].try_into().unwrap());
                *pos += 2;
                id
            };
            let typ = read_id(&mut pos);
            let name = read_id(&mut pos);
            pos += 4; // data version
            let flags = u16::from_le_bytes(res[pos..pos + 2].try_into().unwrap());
            let _lang = u16::from_le_bytes(res[pos + 2..pos + 4].try_into().unwrap());
            pos += 2 + 2 + 4 + 4; // memory flags + language + version + characteristics
            let data = res[pos..pos + data_size as usize].to_vec();
            pos += data_size as usize;
            while pos % 4 != 0 {
                pos += 1;
            }
            entries.push((typ, name, flags, data));
        }
        entries
    }

    #[test]
    fn header_is_32_byte_empty_entry() {
        let res = generate(b"<assembly/>", None).unwrap();
        assert_eq!(&res[0..4], &0u32.to_le_bytes(), "DataSize=0");
        assert_eq!(&res[4..8], &0x20u32.to_le_bytes(), "HeaderSize=0x20");
        assert_eq!(&res[8..12], &[0xff, 0xff, 0, 0], "类型是 0xffff 转义 ID 0");
        assert_eq!(&res[12..16], &[0xff, 0xff, 0, 0], "名称是 0xffff 转义 ID 0");
    }

    #[test]
    fn entries_round_trip_manifest_and_icons() {
        let manifest = b"<assembly manifestVersion=\"1.0\"/>";
        let ico = sample_ico();
        let res = generate(manifest, Some(&ico)).unwrap();
        let entries = parse_entries(&res);

        assert_eq!(entries.len(), 4, "两帧图标 + 图标组 + manifest");
        assert_eq!(entries[0].0, RT_ICON);
        assert_eq!(entries[0].1, 1);
        assert_eq!(
            entries[1].1, 2,
            "每帧图标用自己的序号：重名会被 lld-link 判重复资源"
        );
        assert_eq!(entries[0].2, MEM_ICON);
        assert_eq!(entries[0].3, b"\x89PNG-frame-one-payload");
        assert_eq!(entries[1].3, b"\x89PNG-frame-two-payload");
        assert_eq!(entries[2].0, RT_GROUP_ICON);
        // 名称固定为 1：应用侧 `set_app_icon_resource(1)` 按这个序号加载窗口图标。
        assert_eq!(entries[2].1, 1);
        assert_eq!(entries[2].2, MEM_GROUP_ICON);
        assert_eq!(entries[3].0, RT_MANIFEST);
        assert_eq!(entries[3].2, MEM_FIXED_DATA);
        assert_eq!(entries[3].3, manifest);

        // 图标组：reserved=0, type=1, count=2, 两条 14 字节目录项指向 RT_ICON id 1/2。
        let group = &entries[2].3;
        assert_eq!(&group[0..2], &[0, 0]);
        assert_eq!(&group[2..4], &[1, 0]);
        assert_eq!(&group[4..6], &[2, 0]);
        assert_eq!(
            u16::from_le_bytes([group[18], group[19]]),
            1,
            "第一条指向 RT_ICON 1"
        );
        assert_eq!(
            u16::from_le_bytes([group[32], group[33]]),
            2,
            "第二条指向 RT_ICON 2"
        );
    }

    #[test]
    fn manifest_only_without_icon() {
        let res = generate(b"<assembly/>", None).unwrap();
        let entries = parse_entries(&res);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, RT_MANIFEST);
    }

    #[test]
    fn rejects_truncated_ico_and_bad_frames() {
        assert!(
            generate(b"x", Some(&[0, 0, 1, 0, 0, 2])).is_err(),
            "目录越界必须报错"
        );
        let mut bad = sample_ico();
        bad[21] = 0xFF; // 第一帧 offset 最高字节改到文件外
        assert!(generate(b"x", Some(&bad)).is_err());
        assert!(generate(b"x", Some(&[])).is_err(), "空 ICO 必须报错");
    }

    #[test]
    fn odd_sized_data_still_parses() {
        // manifest 与第二帧 PNG 都不是 4 的倍数；解析器逐条走到 EOF 即证明对齐正确。
        let manifest = b"abc";
        let ico = sample_ico();
        let res = generate(manifest, Some(&ico)).unwrap();
        let entries = parse_entries(&res);
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[3].3, manifest);
    }
}
