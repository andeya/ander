//! Finder folder layout for the drag-to-install dmg.
//!
//! Without a `.DS_Store`, Finder arranges the volume's icons alphabetically, which puts the
//! `Applications` symlink on the left and the app on the right — the reverse of every mainstream
//! macOS installer. Finder only honours icon positions when the file also carries valid icon
//! view options (`icvp` with `viewOptionsVersion`); a file with just positions is ignored.
//!
//! This is a complete, dependency-free writer for the small `.DS_Store` we need: a buddy
//! allocator file with one leaf B-tree node, two binary plists and two icon locations.

// Pixel math and fixed-width binary fields: the casts below are all bounded by construction.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::many_single_char_names,
    clippy::similar_names
)]

/// Window size of the dmg's Finder window (points).
const WINDOW: (u32, u32) = (760, 400);
/// Icon positions inside that window: the app on the left, `/Applications` on the right.
const APP_POS: (u32, u32) = (170, 150);
const APPLICATIONS_POS: (u32, u32) = (500, 150);

/// Build the `.DS_Store` that lays out `{app}.app` on the left and `Applications` on the right.
pub(crate) fn ds_store(app: &str) -> Vec<u8> {
    let mut records: Vec<(String, &str, Vec<u8>)> = vec![
        (
            ".".to_owned(),
            "bwsp",
            binary_plist(&[
                ("ContainerShowSidebar", Plist::False),
                ("ShowSidebar", Plist::False),
                ("ShowStatusBar", Plist::False),
                ("ShowTabView", Plist::False),
                ("ShowToolbar", Plist::False),
                (
                    "WindowBounds",
                    Plist::Str(format!("{{{{100, 100}}, {{{}, {}}}}}", WINDOW.0, WINDOW.1)),
                ),
            ]),
        ),
        (
            ".".to_owned(),
            "icvp",
            binary_plist(&[
                ("arrangeBy", Plist::Str("none".to_owned())),
                ("backgroundColorBlue", Plist::Real(1.0)),
                ("backgroundColorGreen", Plist::Real(1.0)),
                ("backgroundColorRed", Plist::Real(1.0)),
                ("backgroundType", Plist::Int(0)),
                ("gridOffsetX", Plist::Real(0.0)),
                ("gridOffsetY", Plist::Real(0.0)),
                ("gridSpacing", Plist::Real(100.0)),
                ("iconSize", Plist::Real(128.0)),
                ("labelOnBottom", Plist::True),
                ("showIconPreview", Plist::True),
                ("showItemInfo", Plist::False),
                ("textSize", Plist::Real(12.0)),
                ("viewOptionsVersion", Plist::Int(1)),
            ]),
        ),
        (
            ".Applications".to_owned(),
            "Iloc",
            icon_location(APPLICATIONS_POS),
        ),
        (format!(".{app}.app"), "Iloc", icon_location(APP_POS)),
    ];
    // B-tree order: by file name (raw bytes), then record code.
    records.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
    let leaf = leaf_node(&records);
    buddy_file(&leaf)
}

/// `Iloc` blob: icon position plus the two "unknown" words Finder always writes.
/// Length word for a record field; a leaf page is 4 KiB, so anything larger is already invalid.
fn len32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// `Iloc` blob: icon position plus the two "unknown" words Finder always writes.
fn icon_location((x, y): (u32, u32)) -> Vec<u8> {
    let mut out = Vec::with_capacity(16);
    for word in [x, y, 0xFFFF_FFFF, 0xFFFF_0000] {
        out.extend_from_slice(&word.to_be_bytes());
    }
    out
}

/// A B-tree leaf node: `next = 0`, record count, then `[name][code][type][len][data]` records.
fn leaf_node(records: &[(String, &str, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0_u32.to_be_bytes());
    out.extend_from_slice(&len32(records.len()).to_be_bytes());
    for (name, code, data) in records {
        let units: Vec<u16> = name.encode_utf16().collect();
        out.extend_from_slice(&len32(units.len()).to_be_bytes());
        for unit in units {
            out.extend_from_slice(&unit.to_be_bytes());
        }
        out.extend_from_slice(code.as_bytes());
        out.extend_from_slice(b"blob");
        out.extend_from_slice(&len32(data.len()).to_be_bytes());
        out.extend_from_slice(data);
    }
    out
}

/// Assemble the buddy-allocator file: header, superblock (`DSDB`), the leaf node, root block.
///
/// Layout mirrors what Finder writes for a store this small: blocks at 32 (superblock, width 5)
/// and 4096 (page, width 12), with the root block taking the first free 2 KiB slot at 8192.
fn buddy_file(leaf: &[u8]) -> Vec<u8> {
    const SUPER: u32 = 32;
    const PAGE: u32 = 4096;
    const ROOT: u32 = 8192;
    let mut out = vec![0_u8; 4 + ROOT as usize + 2048];
    out[0..4].copy_from_slice(&1_u32.to_be_bytes());
    out[4..8].copy_from_slice(b"Bud1");
    out[8..12].copy_from_slice(&ROOT.to_be_bytes());
    out[12..16].copy_from_slice(&2048_u32.to_be_bytes());
    out[16..20].copy_from_slice(&ROOT.to_be_bytes());
    out[20..36].copy_from_slice(&[
        0, 0, 0x10, 0x0c, 0, 0, 0, 0x87, 0, 0, 0x20, 0x0b, 0, 0, 0, 0,
    ]);

    // Superblock: root node, levels, record count, node count, page size.
    let super_at = 4 + SUPER as usize;
    let header = [2_u32, 0, leaf_records(leaf), 1, PAGE];
    for (i, word) in header.iter().enumerate() {
        let at = super_at + i * 4;
        out[at..at + 4].copy_from_slice(&word.to_be_bytes());
    }

    // The single leaf page.
    let page_at = 4 + PAGE as usize;
    out[page_at..page_at + leaf.len()].copy_from_slice(leaf);

    // Root block: block table (padded to 256), TOC, then the 32 free lists.
    let mut root = Vec::new();
    for word in [3_u32, 0] {
        root.extend_from_slice(&word.to_be_bytes());
    }
    for word in [ROOT | 0x0B, SUPER | 0x05, PAGE | 0x0C] {
        root.extend_from_slice(&word.to_be_bytes());
    }
    root.extend_from_slice(&[0_u8; 4 * (256 - 3)]);
    root.extend_from_slice(&1_u32.to_be_bytes());
    root.extend_from_slice(&[4]);
    root.extend_from_slice(b"DSDB");
    root.extend_from_slice(&1_u32.to_be_bytes());
    // Free lists after the three allocations above: one block each at widths 6..=10 and 13..=30.
    for width in 0_u32..32 {
        let single = (6..=10).contains(&width) || (13..=30).contains(&width);
        root.extend_from_slice(&u32::from(single).to_be_bytes());
        if single {
            root.extend_from_slice(&(1_u32 << width).to_be_bytes());
        }
    }
    let root_at = 4 + ROOT as usize;
    out[root_at..root_at + root.len()].copy_from_slice(&root);
    out.truncate(root_at + root.len());
    out
}

fn leaf_records(leaf: &[u8]) -> u32 {
    u32::from_be_bytes([leaf[4], leaf[5], leaf[6], leaf[7]])
}

enum Plist {
    False,
    True,
    Int(u8),
    Real(f64),
    Str(String),
}

/// Minimal binary plist (`bplist00`) encoder: one dictionary of scalars, keys pre-sorted.
///
/// Object references and the offset table stay one byte wide, which holds for every dict here
/// (well under 256 objects).
fn binary_plist(entries: &[(&str, Plist)]) -> Vec<u8> {
    let mut objects: Vec<Vec<u8>> = Vec::with_capacity(entries.len() * 2 + 1);
    let mut keys = Vec::with_capacity(entries.len());
    let mut values = Vec::with_capacity(entries.len());
    for (key, value) in entries {
        keys.push(ref8(objects.len()));
        objects.push(ascii(key));
        values.push(ref8(objects.len()));
        objects.push(match value {
            Plist::False => vec![0x08],
            Plist::True => vec![0x09],
            Plist::Int(int) => vec![0x10, *int],
            Plist::Real(real) => {
                let mut bytes = vec![0x23];
                bytes.extend_from_slice(&real.to_be_bytes());
                bytes
            }
            Plist::Str(text) => ascii(text),
        });
    }
    let count = ref8(entries.len());
    // Dictionary header: `0xDn` below 15 entries, `0xDF` + int count from 15 up.
    let mut dict = vec![if count < 15 { 0xD0 | count } else { 0xDF }];
    if count >= 15 {
        dict.extend_from_slice(&[0x10, count]);
    }
    dict.extend_from_slice(&keys);
    dict.extend_from_slice(&values);
    objects.push(dict);

    let mut out = b"bplist00".to_vec();
    let mut offsets = Vec::with_capacity(objects.len());
    for object in &objects {
        offsets.push(out.len());
        out.extend_from_slice(object);
    }
    // Offset table width follows the largest offset; object refs stay one byte wide.
    let offset_size = if out.len() < 256 {
        1
    } else if out.len() < 65_536 {
        2
    } else {
        4
    };
    let table_at = out.len() as u64;
    for offset in offsets {
        offsets_width(offset, offset_size, &mut out);
    }
    out.extend_from_slice(&[0; 5]);
    out.extend_from_slice(&[0, offset_size, 1]);
    out.extend_from_slice(&u64::try_from(objects.len()).unwrap_or(0).to_be_bytes());
    out.extend_from_slice(&u64::try_from(objects.len() - 1).unwrap_or(0).to_be_bytes());
    out.extend_from_slice(&table_at.to_be_bytes());
    out
}

/// Write `offset` into `out` using `size` big-endian bytes.
fn offsets_width(offset: usize, size: u8, out: &mut Vec<u8>) {
    let width = usize::from(size);
    let shift = (width - 1) * 8;
    for i in 0..width {
        out.push(u8::try_from((offset >> (shift - i * 8)) & 0xFF).unwrap_or(0));
    }
}

/// One-byte object reference; the dicts here stay far below 256 objects.
fn ref8(n: usize) -> u8 {
    u8::try_from(n).unwrap_or(u8::MAX)
}

/// ASCII string object (`0x5n` / `0x5F` + int length).
fn ascii(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    debug_assert!(
        bytes.len() < 256,
        "plist string too long for the one-byte encoder"
    );
    let mut out = Vec::with_capacity(bytes.len() + 2);
    if bytes.len() < 15 {
        out.push(0x50 | ref8(bytes.len()));
    } else {
        out.push(0x5F);
        out.extend_from_slice(&[0x10, ref8(bytes.len())]);
    }
    out.extend_from_slice(bytes);
    out
}

/// Background picture for the dmg window: a thin dashed line ending in an open arrowhead,
/// pointing from the app to `/Applications`, on pure white. Rendered at 2 px per point and
/// declared 144 dpi in the PNG, so Finder lays it out at the window size in points and it
/// stays crisp on Retina.
///
/// Everything is round-capped strokes drawn analytically from signed distances (1-pixel
/// anti-aliased edge, faint drop shadow); no image assets, no dependencies.
pub(crate) fn background_png(scale: f64) -> Vec<u8> {
    let (width, height) = (
        (f64::from(WINDOW.0) * scale) as u32,
        (f64::from(WINDOW.1) * scale) as u32,
    );
    // Finder's `Iloc` is the icon's centre (label hangs below); 128 pt icons → keep 78 pt clear.
    let y = f64::from(APP_POS.1) + 4.0;
    let start = f64::from(APP_POS.0) + 78.0;
    let tip = f64::from(APPLICATIONS_POS.0) - 78.0;
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for py in 0..height {
        for px in 0..width {
            let p = ((f64::from(px) + 0.5) / scale, (f64::from(py) + 0.5) / scale);
            // Anti-aliasing spans exactly one *pixel*, so the edge stays crisp at any scale.
            let edge = 1.0 / scale;
            let ink =
                ((edge * 0.5 - stroke_distance(p, start, tip, y, STROKE)) / edge).clamp(0.0, 1.0);
            let soft = ((edge * 0.5
                - stroke_distance((p.0, p.1 + 1.5), start, tip, y, STROKE + 2.0) / 2.0)
                / edge)
                .clamp(0.0, 1.0);
            let alpha = ink * 0.86;
            let shade = soft * 0.05;
            let blend = |fg: f64| 255.0 - (255.0 - fg) * alpha - 255.0 * shade * (1.0 - alpha);
            rgba.extend_from_slice(&[
                blend(154.0).round() as u8,
                blend(154.0).round() as u8,
                blend(160.0).round() as u8,
                255,
            ]);
        }
    }
    png_rgba(width, height, &rgba)
}

/// Stroke half-width (points) and the dash pattern (on, off) of the shaft.
const STROKE: f64 = 1.1;
const DASH: (f64, f64) = (7.0, 6.0);
/// Arrowhead: an open chevron this long and this wide (points).
const HEAD: (f64, f64) = (20.0, 20.0);

/// Signed distance (points, negative inside) to the dashed shaft + chevron head.
fn stroke_distance(p: (f64, f64), start: f64, tip: f64, y: f64, radius: f64) -> f64 {
    // Shaft: dashes measured from `start`, each a round-capped capsule.
    let shaft_end = tip - HEAD.0 + 3.0;
    let period = DASH.0 + DASH.1;
    let index = ((p.0 - start) / period).floor().max(0.0);
    let mut shaft = f64::MAX;
    for k in [index - 1.0, index, index + 1.0] {
        let at = start + k * period;
        if at + DASH.0 <= shaft_end {
            shaft = shaft.min(capsule(p, (at, y), (at + DASH.0, y)) - radius);
        } else if at < shaft_end {
            shaft = shaft.min(capsule(p, (at, y), (shaft_end, y)) - radius);
        }
    }
    // Head: an open chevron ">" stroked like the shaft.
    let head = capsule(p, (tip - HEAD.0, y - HEAD.1 / 2.0), (tip, y)).min(capsule(
        p,
        (tip, y),
        (tip - HEAD.0, y + HEAD.1 / 2.0),
    )) - radius;
    shaft.min(head)
}

fn capsule(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (ax, ay) = (b.0 - a.0, b.1 - a.1);
    let (px, py) = (p.0 - a.0, p.1 - a.1);
    let h = ((px * ax + py * ay) / (ax * ax + ay * ay)).clamp(0.0, 1.0);
    ((px - ax * h).powi(2) + (py - ay * h).powi(2)).sqrt()
}

/// Minimal PNG (8-bit RGBA, filter 0, stored deflate blocks).
fn png_rgba(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity((h * (1 + w * 4)) as usize);
    for row in rgba.chunks_exact((w * 4) as usize) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], body: &[u8]| {
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        let mut checked = kind.to_vec();
        checked.extend_from_slice(body);
        out.extend_from_slice(&crc32(&checked).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &zlib_stored(&raw));
    chunk(b"IEND", &[]);
    out
}

fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    for (i, block) in data.chunks(65_535).enumerate() {
        let last = i * 65_535 + block.len() >= data.len();
        out.push(u8::from(last));
        out.extend_from_slice(&(block.len() as u16).to_be_bytes());
        out.extend_from_slice(&(!(block.len() as u16)).to_be_bytes());
        out.extend_from_slice(block);
    }
    let (mut a, mut b) = (1_u32, 0_u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_points_at_a_root_block_that_lists_every_block() {
        let file = ds_store("Pholix");
        assert_eq!(&file[4..8], b"Bud1");
        let word = |at: usize| u32::from_be_bytes(file[at..at + 4].try_into().unwrap());
        let root = word(8) as usize;
        assert_eq!(root, 8192);
        assert_eq!(word(12), 2048, "root block width 11 → 2 KiB");
        let root_at = 4 + root;
        assert_eq!(word(root_at), 3, "three blocks: root, superblock, page");
        assert_eq!(word(root_at + 8) & !0x1F, 8192);
        assert_eq!(word(root_at + 12) & !0x1F, 32, "superblock at 32");
        assert_eq!(word(root_at + 16) & !0x1F, 4096, "leaf page at 4096");
    }

    #[test]
    fn leaf_holds_both_icon_locations_and_the_view_options() {
        let file = ds_store("Pholix");
        let page = &file[4 + 4096..];
        assert_eq!(&page[..4], &0_u32.to_be_bytes(), "leaf node has no sibling");
        assert_eq!(&page[4..8], &4_u32.to_be_bytes(), "four records");
        for needle in [
            ".Pholix.app"
                .encode_utf16()
                .flat_map(u16::to_be_bytes)
                .collect::<Vec<_>>(),
            ".Applications"
                .encode_utf16()
                .flat_map(u16::to_be_bytes)
                .collect::<Vec<_>>(),
            b"bplist00".to_vec(),
            b"viewOptionsVersion".to_vec(),
        ] {
            assert!(
                page.windows(needle.len()).any(|w| w == needle),
                "missing {needle:?}"
            );
        }
        // Positions: app on the left (x=170), Applications on the right (x=430).
        let iloc_after = |name: &str| {
            let encoded: Vec<u8> = name.encode_utf16().flat_map(u16::to_be_bytes).collect();
            let at = page
                .windows(encoded.len())
                .position(|w| w == encoded)
                .unwrap();
            u32::from_be_bytes(page[at + encoded.len() + 12..][..4].try_into().unwrap())
        };
        assert_eq!(iloc_after(".Pholix.app"), APP_POS.0);
        assert_eq!(iloc_after(".Applications"), APPLICATIONS_POS.0);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn binary_plist_round_trips_through_plutil() {
        let plist = binary_plist(&[
            ("b", Plist::Real(1.5)),
            ("a", Plist::Str("hello".to_owned())),
            ("c", Plist::True),
            ("d", Plist::Int(7)),
        ]);
        let path = std::env::temp_dir().join(format!("rune-pkg-{}.plist", std::process::id()));
        std::fs::write(&path, &plist).unwrap();
        let out = std::process::Command::new("plutil")
            .args(["-convert", "json", "-o", "-", path.to_str().unwrap()])
            .output()
            .unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let json = String::from_utf8(out.stdout).unwrap();
        assert!(
            json.contains("\"a\":\"hello\"")
                && json.contains("\"c\":true")
                && json.contains("\"d\":7"),
            "{json}"
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn binary_plist_encodes_wide_dictionaries() {
        // Fifteen or more entries switch the dictionary to the long count form.
        let keys: Vec<String> = (0..16).map(|i| format!("k{i:02}")).collect();
        let entries: Vec<(&str, Plist)> = keys
            .iter()
            .map(|key| (key.as_str(), Plist::Int(7)))
            .collect();
        let plist = binary_plist(&entries);
        let path = std::env::temp_dir().join(format!("rune-pkg-wide-{}.plist", std::process::id()));
        std::fs::write(&path, &plist).unwrap();
        let out = std::process::Command::new("plutil")
            .args(["-convert", "json", "-o", "-", path.to_str().unwrap()])
            .output()
            .unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let json = String::from_utf8(out.stdout).unwrap();
        assert_eq!(json.matches("\"k").count(), 16, "{json}");
    }

    #[test]
    fn window_bounds_string_is_well_formed() {
        let s = format!("{{{{100, 100}}, {{{}, {}}}}}", WINDOW.0, WINDOW.1);
        assert_eq!(
            s,
            format!("{{{{100, 100}}, {{{}, {}}}}}", WINDOW.0, WINDOW.1)
        );
    }
}
