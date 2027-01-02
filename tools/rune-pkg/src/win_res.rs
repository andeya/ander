//! Windows `.res` resource file generation (zero third-party dependencies).
//!
//! Cross-bundling from macOS/Linux has no `rc.exe`/`llvm-rc`, but the Windows artifact of
//! `rune bundle` requires the exe to embed a manifest and icons (`check_windows_bin` compares
//! byte for byte). This module writes the resource tree directly in the Microsoft `.res`
//! binary format; both `lld-link` and MSVC `link.exe` accept `.res` as linker input.
//!
//! The format matches upstream `rune-update::win_install::resources` (the `win-resources`
//! feature); both use the layout accepted by the LLVM
//! `llvm/lib/Object/WindowsResource.cpp` parser:
//! - The file header is a 32-byte empty entry (`DataSize=0 HeaderSize=0x20` plus a `0xffff`
//!   escaped ID 0), skipped whole by the parser (`WIN_RES_MAGIC_SIZE` +
//!   `WIN_RES_NULL_ENTRY_SIZE`);
//! - Each resource: `DataSize(4) HeaderSize(4)=0x20`, Type/Name each a `0xffff` escape +
//!   u16 ID, then
//!   `DataVersion(4) MemoryFlags(2) LanguageId(2)=0(language-neutral) Version(4) Characteristics(4)`,
//!   followed by the data, 4-byte aligned;
//! - Numeric IDs do not set the high bit: the u16 right after a `0xffff` u16 is the ID; any
//!   other value is treated as the first code unit of a UTF-16 string (`readStringOrId`).

/// 32-byte file header: an empty entry, skipped whole by the parser.
const RES_HEADER_SIZE: u32 = 32;
const ORDINAL_MARKER: u16 = 0xffff;

const RT_ICON: u16 = 3;
pub(crate) const RT_GROUP_ICON: u16 = 14;
const RT_MANIFEST: u16 = 24;

/// Win32 resource memory flags (MOVEABLE=0x0010, PURE=0x0020, DISCARDABLE=0x1000), as upstream.
const MEM_ICON: u16 = 0x1010;
const MEM_GROUP_ICON: u16 = 0x1030;
const MEM_FIXED_DATA: u16 = 0x0030;

/// One ICO directory entry.
struct IconFrame {
    width: u8,
    height: u8,
    planes: u16,
    bit_count: u16,
    size: u32,
    offset: u32,
}

/// Compile the manifest (required) and ICO (optional) into `.res` bytes.
///
/// The ICO is the standard format: `u16 reserved=0, u16 type=1, u16 count`, followed by
/// `count` 16-byte directory entries; image payloads may be PNG or DIB and are embedded as-is
/// (`check_windows_bin` compares payload bytes).
pub(crate) fn generate(manifest: &[u8], icon: Option<&[u8]>) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(manifest.len() + icon.map_or(0, <[u8]>::len) + 64);
    // 32-byte empty-entry file header.
    write_header(&mut out, 0, 0, 0, 0);
    if let Some(icon) = icon {
        write_icon_resources(&mut out, icon)?;
    }
    write_entry(&mut out, RT_MANIFEST, 1, MEM_FIXED_DATA, manifest)?;
    Ok(out)
}

/// ICO directory frames → `RT_ICON` payloads + an `RT_GROUP_ICON` group.
fn write_icon_resources(out: &mut Vec<u8>, icon: &[u8]) -> Result<(), String> {
    let frames = parse_ico(icon)?;
    for (i, frame) in frames.iter().enumerate() {
        let start = frame.offset as usize;
        let end = start + frame.size as usize;
        let data = icon.get(start..end).ok_or_else(|| {
            format!(
                "ICO frame {} out of bounds: offset={} size={} file length {}",
                i + 1,
                frame.offset,
                frame.size,
                icon.len()
            )
        })?;
        write_entry(
            out,
            RT_ICON,
            u16::try_from(i + 1).map_err(|_| "ICO frame count exceeds 65535".to_string())?,
            MEM_ICON,
            data,
        )?;
    }
    let group = group_icon(&frames)?;
    write_entry(out, RT_GROUP_ICON, 1, MEM_GROUP_ICON, &group)?;
    Ok(())
}

/// Parse the ICO directory, validating the header and bounds.
fn parse_ico(icon: &[u8]) -> Result<Vec<IconFrame>, String> {
    if icon.len() < 6 || icon[0..4] != [0, 0, 1, 0] {
        return Err(format!("invalid ICO header (length {})", icon.len()));
    }
    let count = u16::from_le_bytes([icon[4], icon[5]]) as usize;
    if count == 0 {
        return Err("ICO contains no images".to_string());
    }
    let entries_end = 6 + count * 16;
    let bytes = icon
        .get(6..entries_end)
        .ok_or_else(|| format!("ICO directory out of bounds: {count} frames need {entries_end} bytes"))?;
    let mut frames = Vec::with_capacity(count);
    for (i, entry) in bytes.as_chunks::<16>().0.iter().enumerate() {
        let size = u32::from_le_bytes(entry[8..12].try_into().expect("16-byte directory entry"));
        let offset = u32::from_le_bytes(entry[12..16].try_into().expect("16-byte directory entry"));
        if size == 0
            || offset
                .checked_add(size)
                .is_none_or(|end| end as usize > icon.len())
        {
            return Err(format!(
                "ICO frame {} out of bounds: offset={offset} size={size} file length {}",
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

/// `GRPICONDIR`: the icon group resource; `Explorer` uses it to assemble `RT_ICON` payloads
/// into the displayed icon.
fn group_icon(frames: &[IconFrame]) -> Result<Vec<u8>, String> {
    let n = u16::try_from(frames.len()).map_err(|_| "ICO frame count exceeds 65535".to_string())?;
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
                .map_err(|_| "ICO frame count exceeds 65535".to_string())?
                .to_le_bytes(),
        );
    }
    Ok(group)
}

/// Write one resource: 32-byte header + data + 4-byte alignment.
fn write_entry(
    out: &mut Vec<u8>,
    typ: u16,
    name: u16,
    flags: u16,
    data: &[u8],
) -> Result<(), String> {
    let size = u32::try_from(data.len()).map_err(|_| "resource data exceeds 4 GiB".to_string())?;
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
    #![allow(clippy::unwrap_used, reason = "in tests a failing unwrap assertion is the failure")]

    use super::*;

    /// Hand-assemble a two-frame PNG ico.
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

    /// Minimal test-side parser: mirrors the LLVM `WindowsResource` layout, checking entry by
    /// entry.
    fn parse_entries(res: &[u8]) -> Vec<(u16, u16, u16, Vec<u8>)> {
        let mut pos = 32; // 32-byte empty-entry file header
        let mut entries = Vec::new();
        while pos < res.len() {
            let data_size = u32::from_le_bytes(res[pos..pos + 4].try_into().unwrap());
            let header_size = u32::from_le_bytes(res[pos + 4..pos + 8].try_into().unwrap());
            assert_eq!(header_size, 0x20);
            pos += 8;
            let read_id = |pos: &mut usize| -> u16 {
                let flag = u16::from_le_bytes(res[*pos..*pos + 2].try_into().unwrap());
                assert_eq!(flag, 0xffff, "numeric IDs must be escaped with 0xffff");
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
        assert_eq!(&res[8..12], &[0xff, 0xff, 0, 0], "type is 0xffff-escaped ID 0");
        assert_eq!(&res[12..16], &[0xff, 0xff, 0, 0], "name is 0xffff-escaped ID 0");
    }

    #[test]
    fn entries_round_trip_manifest_and_icons() {
        let manifest = b"<assembly manifestVersion=\"1.0\"/>";
        let ico = sample_ico();
        let res = generate(manifest, Some(&ico)).unwrap();
        let entries = parse_entries(&res);

        assert_eq!(entries.len(), 4, "two icon frames + icon group + manifest");
        assert_eq!(entries[0].0, RT_ICON);
        assert_eq!(entries[0].1, 1);
        assert_eq!(
            entries[1].1, 2,
            "each icon frame gets its own ID: duplicate names make lld-link report a duplicate resource"
        );
        assert_eq!(entries[0].2, MEM_ICON);
        assert_eq!(entries[0].3, b"\x89PNG-frame-one-payload");
        assert_eq!(entries[1].3, b"\x89PNG-frame-two-payload");
        assert_eq!(entries[2].0, RT_GROUP_ICON);
        // The name is fixed to 1: the app loads the window icon by this ID via
        // `set_app_icon_resource(1)`.
        assert_eq!(entries[2].1, 1);
        assert_eq!(entries[2].2, MEM_GROUP_ICON);
        assert_eq!(entries[3].0, RT_MANIFEST);
        assert_eq!(entries[3].2, MEM_FIXED_DATA);
        assert_eq!(entries[3].3, manifest);

        // Icon group: reserved=0, type=1, count=2, two 14-byte directory entries pointing at
        // RT_ICON ids 1/2.
        let group = &entries[2].3;
        assert_eq!(&group[0..2], &[0, 0]);
        assert_eq!(&group[2..4], &[1, 0]);
        assert_eq!(&group[4..6], &[2, 0]);
        assert_eq!(
            u16::from_le_bytes([group[18], group[19]]),
            1,
            "the first points at RT_ICON 1"
        );
        assert_eq!(
            u16::from_le_bytes([group[32], group[33]]),
            2,
            "the second points at RT_ICON 2"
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
            "an out-of-bounds directory must error"
        );
        let mut bad = sample_ico();
        bad[21] = 0xFF; // move the first frame's offset high byte outside the file
        assert!(generate(b"x", Some(&bad)).is_err());
        assert!(generate(b"x", Some(&[])).is_err(), "an empty ICO must error");
    }

    #[test]
    fn odd_sized_data_still_parses() {
        // Neither the manifest nor the second PNG frame is a multiple of 4; the parser walking
        // every entry to EOF proves the alignment is correct.
        let manifest = b"abc";
        let ico = sample_ico();
        let res = generate(manifest, Some(&ico)).unwrap();
        let entries = parse_entries(&res);
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[3].3, manifest);
    }
}
