// The PE/ICO fixtures below write binary headers, where every count and offset is a
// small literal-derived number by construction; a checked conversion would only add
// noise to the fixtures.
#![expect(
    clippy::cast_possible_truncation,
    reason = "synthetic PE/ICO headers hold indexes below 0x10000 by construction"
)]

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::cargo_config::bare_key;
use crate::invoke_args;
use crate::prelude::*;

const MANIFEST: &str = "[package]\nname = \"ander\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nander = { version = \"9.9.9\" }\n";

#[test]
#[cfg(unix)]
fn in_path_finds_programs_without_running_them() {
    assert!(in_path("sh"));
    assert!(!in_path("ander-no-such-program-xyz"));

    // A same-named directory or a non-executable file is not an executable program: a
    // directory's executable bit is set, so the bit alone is not enough.
    let dir = std::env::temp_dir().join(format!("ander-rune-pkg-path-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("tool")).unwrap();
    fs::write(dir.join("plain"), "").unwrap();
    let only = env::join_paths([&dir]).unwrap();
    assert!(!in_path_at(&only, "tool"));
    assert!(!in_path_at(&only, "plain"));
    let _ = fs::remove_dir_all(&dir);

    let root = Path::new("/work/app");
    assert_eq!(target_dir_from(root, None), root.join("target"));
    assert_eq!(
        target_dir_from(root, Some("build".into())),
        root.join("build")
    );
    assert_eq!(
        target_dir_from(root, Some("/tmp/cargo-target".into())),
        PathBuf::from("/tmp/cargo-target")
    );
}

/// Build a minimal PE32+ that has only a `.rsrc` section. The resource tree is the
/// standard three directory tables (type -> name -> language -> data);
/// `with_language=false` simulates an older generator that omits the language table.
#[test]
fn resource_entry_kind_follows_high_bit() {
    assert!(entry_is_dir(0x8000_0000));
    assert!(!entry_is_dir(0x0000_0010));
}

fn pe_with_manifest(manifest: &[u8], with_language: bool) -> Vec<u8> {
    pe_with_manifest_entries(manifest, with_language, 0)
}

/// `prefix` non-matching root entries, so a broken "step by 8 bytes" implementation
/// misses the correct entry.
fn pe_with_manifest_entries(manifest: &[u8], with_language: bool, prefix: usize) -> Vec<u8> {
    fn put(bytes: &mut [u8], at: usize, value: u32) {
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    let count = 1 + prefix;
    let names = 16 + 8 * count;
    let lang = names + 24;
    let leaf = if with_language { lang + 24 } else { names + 24 };
    let blob = leaf + 16;
    let mut rsrc = vec![0u8; 0x200];
    // Root table: the last type 24 (RT_MANIFEST) -> name table.
    rsrc[14..16].copy_from_slice(&(count as u16).to_le_bytes());
    for i in 0..count {
        let kind = if i + 1 == count { 24 } else { 1 };
        put(&mut rsrc, 16 + 8 * i, kind);
        put(&mut rsrc, 20 + 8 * i, 0x8000_0000 | names as u32);
    }
    // Name table: name 1 -> language table (or directly to the data entry).
    rsrc[names + 14..names + 16].copy_from_slice(&1u16.to_le_bytes());
    put(&mut rsrc, names + 16, 1);
    if with_language {
        put(&mut rsrc, names + 20, 0x8000_0000 | lang as u32);
        // Language table: 1033 -> data entry.
        rsrc[lang + 14..lang + 16].copy_from_slice(&1u16.to_le_bytes());
        put(&mut rsrc, lang + 16, 1033);
        put(&mut rsrc, lang + 20, leaf as u32);
    } else {
        put(&mut rsrc, names + 20, leaf as u32);
    }
    put(&mut rsrc, leaf, 0x1000 + blob as u32);
    put(&mut rsrc, leaf + 4, manifest.len() as u32);
    rsrc[blob..blob + manifest.len()].copy_from_slice(manifest);

    pe_with_rsrc(rsrc)
}

fn pe_with_rsrc(rsrc: Vec<u8>) -> Vec<u8> {
    let raw = 0x400usize;
    let mut pe = vec![0u8; raw];
    pe[0x3c..0x40].copy_from_slice(&0x40u32.to_le_bytes());
    pe[0x40..0x44].copy_from_slice(b"PE\0\0");
    pe[0x44..0x46].copy_from_slice(&0x8664u16.to_le_bytes());
    pe[0x46..0x48].copy_from_slice(&1u16.to_le_bytes());
    pe[0x54..0x56].copy_from_slice(&0xF0u16.to_le_bytes());
    let opt = 0x58;
    pe[opt..opt + 2].copy_from_slice(&0x20bu16.to_le_bytes());
    pe[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes());
    let dirs = opt + 112;
    pe[dirs + 16..dirs + 20].copy_from_slice(&0x1000u32.to_le_bytes());
    pe[dirs + 20..dirs + 24].copy_from_slice(&(rsrc.len() as u32).to_le_bytes());
    let table = opt + 0xF0;
    pe[table..table + 8].copy_from_slice(b".rsrc\0\0\0");
    pe[table + 8..table + 12].copy_from_slice(&(rsrc.len() as u32).to_le_bytes());
    pe[table + 12..table + 16].copy_from_slice(&0x1000u32.to_le_bytes());
    pe[table + 16..table + 20].copy_from_slice(&(rsrc.len() as u32).to_le_bytes());
    pe[table + 20..table + 24].copy_from_slice(&(raw as u32).to_le_bytes());
    pe.extend(rsrc);
    pe
}

/// An `.rsrc` section whose types are laid out exactly like `build.rs`: root -> type ->
/// name -> language -> data entry. Every frame of a type becomes resource 1..=n.
fn rsrc_section(types: &[(u32, &[&[u8]])]) -> Vec<u8> {
    rsrc_section_with_named(types, 0)
}

/// The same tree with `named_count` string-keyed entries before the numeric root ids, the
/// shape a generator produces when any resource type has a string name.
fn rsrc_section_with_named(types: &[(u32, &[&[u8]])], named_count: usize) -> Vec<u8> {
    fn put(bytes: &mut [u8], at: usize, value: u32) {
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    fn align4(at: usize) -> usize {
        (at + 3) & !3
    }

    fn take(cursor: &mut usize, size: usize) -> usize {
        let at = *cursor;
        *cursor = align4(*cursor + size);
        at
    }

    let mut cursor = 16 + 8 * (types.len() + named_count);
    let type_dirs: Vec<usize> = types
        .iter()
        .map(|(_, frames)| take(&mut cursor, 16 + 8 * frames.len()))
        .collect();
    let mut name_dirs = Vec::with_capacity(types.len());
    let mut data_entries = Vec::with_capacity(types.len());
    let mut blobs = Vec::with_capacity(types.len());
    for (_, frames) in types {
        let mut names = Vec::with_capacity(frames.len());
        let mut data = Vec::with_capacity(frames.len());
        let mut blob = Vec::with_capacity(frames.len());
        for frame in *frames {
            names.push(take(&mut cursor, 24));
            data.push(take(&mut cursor, 16));
            blob.push(take(&mut cursor, frame.len()));
        }
        name_dirs.push(names);
        data_entries.push(data);
        blobs.push(blob);
    }

    let mut rsrc = vec![0u8; cursor];
    rsrc[12..14].copy_from_slice(&(named_count as u16).to_le_bytes());
    rsrc[14..16].copy_from_slice(&(types.len() as u16).to_le_bytes());
    for (ti, (kind, frames)) in types.iter().enumerate() {
        put(&mut rsrc, 16 + 8 * named_count + 8 * ti, *kind);
        put(
            &mut rsrc,
            20 + 8 * named_count + 8 * ti,
            0x8000_0000 | type_dirs[ti] as u32,
        );
        let type_dir = type_dirs[ti];
        rsrc[type_dir + 14..type_dir + 16].copy_from_slice(&(frames.len() as u16).to_le_bytes());
        for i in 0..frames.len() {
            put(&mut rsrc, type_dir + 16 + 8 * i, i as u32 + 1);
            put(
                &mut rsrc,
                type_dir + 20 + 8 * i,
                0x8000_0000 | name_dirs[ti][i] as u32,
            );
            let name = name_dirs[ti][i];
            rsrc[name + 14..name + 16].copy_from_slice(&1u16.to_le_bytes());
            put(&mut rsrc, name + 16, 1033);
            // The name directory's language entry points straight at the data entry, which is
            // the shape `embedded_manifest` and the real `.rsrc` share.
            put(&mut rsrc, name + 20, data_entries[ti][i] as u32);
            let data = data_entries[ti][i];
            put(&mut rsrc, data, 0x1000 + blobs[ti][i] as u32);
            put(&mut rsrc, data + 4, frames[i].len() as u32);
            rsrc[blobs[ti][i]..blobs[ti][i] + frames[i].len()].copy_from_slice(frames[i]);
        }
    }
    rsrc
}

/// A PE carrying both the manifest (`RT_MANIFEST`) and the icon frames (`RT_ICON`), like the
/// exe `build.rs` produces.
fn exe_with_resources(manifest: &[u8], frames: &[&[u8]]) -> Vec<u8> {
    // The icon group is fixed to ID 1: the app takes the window icon via
    // `set_app_icon_resource(1)`.
    pe_with_rsrc(rsrc_section(&[
        (3, frames),
        (14, &[b"group-icon"]),
        (24, &[manifest]),
    ]))
}

/// Minimal ICO directory with PNG-ish payloads; only the offsets and sizes matter here.
fn ico_bytes(frames: &[&[u8]]) -> Vec<u8> {
    let mut ico = vec![0u8; 6 + 16 * frames.len()];
    ico[2..4].copy_from_slice(&1u16.to_le_bytes());
    ico[4..6].copy_from_slice(&(frames.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * frames.len();
    for (i, frame) in frames.iter().enumerate() {
        let at = 6 + 16 * i;
        ico[at] = 16;
        ico[at + 1] = 16;
        ico[at + 6..at + 8].copy_from_slice(&32u16.to_le_bytes());
        ico[at + 8..at + 12].copy_from_slice(&(frame.len() as u32).to_le_bytes());
        ico[at + 12..at + 16].copy_from_slice(&(offset as u32).to_le_bytes());
        ico.extend_from_slice(frame);
        offset += frame.len();
    }
    ico
}

#[test]
fn pe_layout_reads_each_section_entry() {
    let mut pe = pe_with_manifest(b"x", true);
    pe[0x46..0x48].copy_from_slice(&2u16.to_le_bytes());
    let table = 0x58 + 0xF0;
    pe[table + 40 + 8..table + 40 + 12].copy_from_slice(&0x200u32.to_le_bytes());
    pe[table + 40 + 12..table + 40 + 16].copy_from_slice(&0x2000u32.to_le_bytes());
    pe[table + 40 + 16..table + 40 + 20].copy_from_slice(&0x300u32.to_le_bytes());
    pe[table + 40 + 20..table + 40 + 24].copy_from_slice(&0x300u32.to_le_bytes());
    let (sections, rsrc) = pe_layout(&pe).unwrap();
    assert_eq!(rsrc, 0x1000);
    assert_eq!(sections.len(), 2);
    assert_eq!(sections[1], (0x2000, 0x200, 0x300, 0x300));
}

#[test]
fn rva_mapping_checks_overflow_and_section_bounds() {
    // `va + size` overflows u32; a malformed PE must not panic in debug builds.
    let overflow = [(0xffff_fff0, 0x20, 0, 0x20)];
    assert_eq!(rva_to_offset(&overflow, 0xffff_fff8), Some(8));
    assert_eq!(rva_to_offset(&overflow, 0xffff_ffef), None);

    let sections = [(0x1000, 0x10, 0, 0)];
    assert_eq!(rva_to_offset(&sections, 0x1000), Some(0));
    assert_eq!(rva_to_offset(&sections, 0x100f), Some(0xf));
    assert_eq!(rva_to_offset(&sections, 0x1010), None);
    // The raw extent can exceed the virtual size; the larger one is the limit.
    let raw = [(0x2000, 0x10, 0, 0x20)];
    assert_eq!(rva_to_offset(&raw, 0x201f), Some(0x1f));
    assert_eq!(rva_to_offset(&raw, 0x2020), None);
}

#[test]
fn windows_manifest_is_read_through_the_language_level() {
    let manifest = br#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1">
        <assemblyIdentity name="Microsoft.Windows.Common-Controls"/>
    </assembly>"#;
    let good = pe_with_manifest(manifest, true);
    assert_eq!(embedded_manifest(&good), Some(manifest.as_slice()));
    // With two root-table entries, we must step by 8 bytes to find the last one.
    assert_eq!(
        embedded_manifest(&pe_with_manifest_entries(manifest, true, 1)),
        Some(manifest.as_slice())
    );
    // Windows cannot look up a two-level type -> name -> data tree: it must be rejected.
    assert_eq!(embedded_manifest(&pe_with_manifest(manifest, false)), None);
    // A non-PE image, an out-of-range lfanew, and a truncated section table must all
    // fail to read a manifest.
    assert_eq!(embedded_manifest(b"MZ"), None);
    let mut beyond = vec![0u8; 0x40];
    beyond[0x3c..0x40].copy_from_slice(&0xffffu32.to_le_bytes());
    assert_eq!(embedded_manifest(&beyond), None);
    let mut cut = good;
    cut.truncate(0x150);
    assert_eq!(embedded_manifest(&cut), None);
}

#[test]
fn named_entries_do_not_hide_numeric_resource_ids() {
    let manifest = b"<assembly/>";
    let frames: &[&[u8]] = &[b"icon-16", b"icon-256"];
    let pe = pe_with_rsrc(rsrc_section_with_named(
        &[(3, frames), (24, &[manifest])],
        1,
    ));
    assert_eq!(
        embedded_manifest(&pe),
        Some(manifest.as_slice()),
        "a named root entry precedes RT_MANIFEST and must be skipped"
    );
    let mut want: Vec<&[u8]> = frames.to_vec();
    want.sort_unstable();
    assert_eq!(
        embedded_icon_payloads(&pe),
        Some(want),
        "RT_ICON ids are found after the named entries too"
    );
}

#[test]
fn resource_issue_decides_rebuilds_and_packaging_errors() {
    let old = [b"old-16".as_slice(), b"old-256".as_slice()];
    let new = [b"new-16".as_slice(), b"new-256".as_slice()];
    let manifest = b"<assembly/>".as_slice();
    let ico = ico_bytes(&new);

    let fresh = exe_with_resources(manifest, &new);
    assert_eq!(resource_issue(&fresh, Some(manifest), Some(&ico)), Ok(None));
    // Resource IDs and ICO directory order must not matter, only the payloads.
    let reordered = ico_bytes(&[new[1], new[0]]);
    assert_eq!(
        resource_issue(&fresh, Some(manifest), Some(&reordered)),
        Ok(None)
    );
    // An unconfigured icon source is not a reason to rebuild.
    assert_eq!(resource_issue(&fresh, Some(manifest), None), Ok(None));

    // The regression: a pre-restyle exe under the current ICO.
    let stale = exe_with_resources(manifest, &old);
    assert_eq!(
        resource_issue(&stale, Some(manifest), Some(&ico)),
        Ok(Some(ResourceIssue::IconsDiffer))
    );
    // The manifest changed after the exe was built.
    assert_eq!(
        resource_issue(&fresh, Some(b"other"), Some(&ico)),
        Ok(Some(ResourceIssue::ManifestDiffers))
    );
    // No icon resources at all: Explorer would fall back to the generic icon.
    let no_icons = pe_with_manifest(manifest, true);
    assert_eq!(
        resource_issue(&no_icons, Some(manifest), Some(&ico)),
        Ok(Some(ResourceIssue::MissingIcons))
    );
    // A two-level tree has no language table, so Windows cannot find the manifest.
    let no_language = pe_with_manifest(manifest, false);
    assert_eq!(
        resource_issue(&no_language, Some(manifest), None),
        Ok(Some(ResourceIssue::MissingManifest))
    );
    assert!(ico_payloads(&[0u8; 4]).is_err());
}

#[test]
fn all_packaging_always_asks_for_the_dmg() {
    assert_eq!(with_dmg(&["--release".into()]), ["--release", "--dmg"]);
    // Do not repeat an already-present dmg: a duplicate flag would reach the downstream
    // command twice.
    assert_eq!(
        with_dmg(&["--release".into(), "--dmg".into()]),
        ["--release", "--dmg"]
    );
}

#[test]
fn all_packaging_accepts_only_global_flags() {
    assert_eq!(all_flags(&[]).unwrap(), Vec::<String>::new());
    assert_eq!(all_flags(&["--debug".into()]).unwrap(), ["--debug"]);
    assert_eq!(all_flags(&["--dry-run".into()]).unwrap(), ["--dry-run"]);
    // `all` always builds the macOS dmg, so an explicit --dmg is accepted and dropped
    // instead of reaching the macOS step twice.
    assert_eq!(all_flags(&["--dmg".into()]).unwrap(), Vec::<String>::new());
    // A platform-specific flag mixed into `all` would hand another platform an unknown
    // argument.
    let err = all_flags(&["--abi".into()]).unwrap_err();
    assert!(err.contains("--abi"), "{err}");
    assert!(err.contains("platform-specific flags"), "{err}");
    assert!(all_flags(&["--release".into(), "--debug".into()]).is_err());
}

#[test]
fn subcommands_default_to_release_and_take_debug_opt_in() {
    // The packaging command's output is the deliverable: no flag means release, and
    // `--debug` opts into a debug build.
    assert_eq!(profile_of(&[]), Ok(Profile::Release));
    assert_eq!(profile_of(&["--debug".into()]), Ok(Profile::Debug));
    assert_eq!(profile_of(&["--release".into()]), Ok(Profile::Release));
    assert!(profile_of(&["--release".into(), "--debug".into()]).is_err());
}

#[test]
fn all_packaging_summarizes_only_real_failures() {
    assert_eq!(failure_summary(&[]), None);
    let one = [("Windows", "missing ander.exe".to_string())];
    assert_eq!(
        failure_summary(&one).as_deref(),
        Some("1 platform(s) failed to package: Windows (missing ander.exe)")
    );
    let two = [
        ("Windows", "missing ander.exe".to_string()),
        ("iOS", "did not generate libander.a".to_string()),
    ];
    assert_eq!(
        failure_summary(&two).as_deref(),
        Some(
            "2 platform(s) failed to package: Windows (missing ander.exe), iOS (did not generate libander.a)"
        )
    );
}

#[test]
fn version_bump_touches_only_the_package_line() {
    let next = set_cargo_version(MANIFEST, "1.2.3").expect("the package section has a version");
    assert_eq!(
        next,
        "[package]\nname = \"ander\"\nversion = \"1.2.3\"\nedition = \"2024\"\n\n[dependencies]\nander = { version = \"9.9.9\" }\n"
    );
    assert_eq!(package_key(&next, "version").as_deref(), Some("1.2.3"));
}

#[test]
fn wasm_version_comparison_is_exact() {
    assert!(wasm_version_matches("0.2.10", "wasm-bindgen 0.2.10"));
    assert!(!wasm_version_matches("0.2.10", "wasm-bindgen 0.2.100"));
    assert!(!wasm_version_matches("0.2.10", "wasm-bindgen 0.2.1"));
    assert!(!wasm_version_matches("0.2.10", "wasm-bindgen"));
}

#[test]
fn wasm_bindgen_version_skips_backend_package() {
    let lock = "[[package]]\nname = \"wasm-bindgen-backend\"\nversion = \"9.9.9\"\n\n[[package]]\nname = \"wasm-bindgen\"\nversion = \"0.2.130\"\n";
    assert_eq!(wasm_bindgen_version_in(lock).as_deref(), Some("0.2.130"));
    assert_eq!(wasm_bindgen_version_in("[[package]]\nname = \"x\"\n"), None);
    // A `version` without a `[[package]]` header belongs to no package, so it cannot be
    // treated as wasm-bindgen.
    assert_eq!(wasm_bindgen_version_in("version = \"9.9.9\"\n"), None);
}

#[test]
fn linux_default_triple_matches_host_arch() {
    assert_eq!(linux_triple_for("x86_64"), "x86_64-unknown-linux-gnu");
    assert_eq!(linux_triple_for("aarch64"), "aarch64-unknown-linux-gnu");
    assert_eq!(linux_triple_for("i686"), "x86_64-unknown-linux-gnu");
    assert_eq!(target_arch(linux_triple_for("aarch64")), Some("aarch64"));
}

#[test]
fn deb_arch_comes_from_target_triple() {
    assert_eq!(target_arch("x86_64-unknown-linux-gnu"), Some("x86_64"));
    assert_eq!(target_arch("aarch64-unknown-linux-gnu"), Some("aarch64"));
    assert_eq!(target_arch("x86_64-pc-windows-msvc"), Some("x86_64"));
    assert_eq!(target_arch("riscv64gc-unknown-linux-gnu"), None);
}

#[test]
fn deb_artifact_name_follows_rune_naming() {
    assert_eq!(
        deb_file_name("ander", "0.1.0", "x86_64").as_deref(),
        Some("ander_0.1.0_amd64.deb")
    );
    assert_eq!(
        deb_file_name("My_App", "1.2.3", "aarch64").as_deref(),
        Some("my-app_1.2.3_arm64.deb")
    );
    assert_eq!(deb_file_name("ander", "0.1.0", "riscv64"), None);
    assert!(linux_wants_deb(&[String::from("--release")]));
    assert!(!linux_wants_deb(&[
        String::from("--format"),
        String::from("appimage")
    ]));
    assert!(linux_wants_deb(&[String::from("--format=deb,appimage")]));
    assert!(linux_wants_deb(&[
        String::from("--format"),
        String::from("deb")
    ]));
    // Only the value immediately after `--format` counts; do not treat a later `deb` as
    // the format.
    assert!(!linux_wants_deb(&[
        String::from("--format"),
        String::from("appimage"),
        String::from("--release"),
        String::from("deb")
    ]));
    assert_eq!(deb_name(" a "), "rune-a");
    assert_eq!(deb_name("???"), "rune-app");
}

#[test]
fn linux_cross_compilation_is_chosen_from_host_and_target_arch() {
    // Native Linux: no zig.
    assert!(!needs_zig("linux", "x86_64", None));
    assert!(!needs_zig(
        "linux",
        "x86_64",
        Some("x86_64-unknown-linux-gnu")
    ));
    assert!(!needs_zig(
        "linux",
        "aarch64",
        Some("aarch64-unknown-linux-gnu")
    ));
    // A different architecture on a Linux host still needs zig.
    assert!(needs_zig(
        "linux",
        "x86_64",
        Some("aarch64-unknown-linux-gnu")
    ));
    assert!(needs_zig(
        "linux",
        "x86_64",
        Some("x86_64-unknown-linux-musl")
    ));
    assert!(needs_zig(
        "linux",
        "aarch64",
        Some("x86_64-unknown-linux-gnu")
    ));
    // Every non-Linux host is a cross build, including the default same-arch target.
    assert!(needs_zig("macos", "x86_64", None));
    assert!(needs_zig(
        "macos",
        "x86_64",
        Some("x86_64-unknown-linux-gnu")
    ));
    assert!(needs_zig(
        "windows",
        "x86_64",
        Some("x86_64-unknown-linux-gnu")
    ));
}

#[test]
fn zig_exe_is_read_from_python_ziglang_env() {
    let text = r#".{
    .zig_exe = "/Users/me/Library/Python/3.9/lib/python/site-packages/ziglang/zig",
    .lib_dir = "/Users/me/Library/Python/3.9/lib/python/site-packages/ziglang/lib",
    .version = "0.16.0",
}"#;
    assert_eq!(
        zig_exe_from_env(text).as_deref(),
        Some("/Users/me/Library/Python/3.9/lib/python/site-packages/ziglang/zig")
    );
    assert_eq!(zig_exe_from_env(".zig_exe = null"), None);
    assert_eq!(zig_exe_from_env("no zig here"), None);
}

#[test]
fn linux_cross_build_carries_features() {
    let root = test_project("linux-cross-args");
    let cfg = load_config(&root).expect("the fixture project loads");
    let plan = linux_cross_args(
        &cfg,
        "aarch64-unknown-linux-gnu",
        "release",
        &["--features".into(), "media".into()],
    );
    assert_eq!(
        plan,
        [
            "zigbuild",
            "--bin",
            "demo",
            "--target",
            "aarch64-unknown-linux-gnu",
            "--release",
            "--features",
            "media"
        ]
        .map(String::from)
        .to_vec(),
        "the ELF is packaged via --bin-path, so features reach only this build"
    );
    assert_eq!(
        shown("cargo", &plan),
        "cargo zigbuild --bin demo --target aarch64-unknown-linux-gnu --release --features media",
        "the dry-run plan names the subcommand once"
    );
    let debug = linux_cross_args(&cfg, "aarch64-unknown-linux-gnu", "debug", &[]);
    assert!(!debug.iter().any(|arg| arg == "--release"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn linux_injects_deb_unless_format_given() {
    let args = [String::from("--dry-run")];
    assert_eq!(linux_formats(&args), ["--format", "deb"]);
    let args = [String::from("--format"), String::from("appimage")];
    assert_eq!(linux_formats(&args), Vec::<String>::new());
    let args = [String::from("--format=appimage")];
    assert_eq!(linux_formats(&args), Vec::<String>::new());
}

#[test]
fn linux_id_override_yields_to_explicit_arguments() {
    assert_eq!(linux_id_arg(&[], "dev.ander"), Some("dev.ander"));
    assert_eq!(linux_id_arg(&[], ""), None);
    assert_eq!(
        linux_id_arg(&["--id".into(), "x.y".into()], "dev.ander"),
        None
    );
    assert_eq!(linux_id_arg(&["--id=x.y".into()], "dev.ander"), None);
}

#[test]
fn windows_plan_matches_host_and_profile() {
    let (program, args) = windows_build_plan("release", "x86_64-pc-windows-msvc", &[], None);
    assert_eq!(program, "cargo");
    assert_eq!(
        args,
        [
            if cfg!(windows) { "build" } else { "xwin" },
            "build",
            "--release",
            "--target",
            "x86_64-pc-windows-msvc"
        ]
        .map(String::from)
        .to_vec()
    );
    let (_, debug) = windows_build_plan("debug", "aarch64-pc-windows-msvc", &[], None);
    assert!(!debug.iter().any(|a| a == "--release"));
    // The prebuilt exe is packaged through `--bin-path`, so features reach only this build.
    let (_, featured) = windows_build_plan(
        "release",
        "x86_64-pc-windows-msvc",
        &["--features".into(), "media".into()],
        None,
    );
    assert_eq!(
        featured[featured.len() - 2..],
        ["--features".to_string(), "media".to_string()],
        "features must be part of the cross build"
    );
}

#[test]
fn version_bump_skips_version_outside_package() {
    let bump =
        |text: &str| set_cargo_version(text, "2.0.0").expect("the package section has a version");
    let text = "[workspace.package]\nversion = \"9.9.9\"\n\n[package]\nname = \"ander\"\nversion = \"0.1.0\"\n";
    let next = bump(text);
    assert!(next.contains("version = \"9.9.9\""));
    assert!(next.contains("version = \"2.0.0\""));

    // A version may also appear before any table header; it does not belong to [package].
    let text = "version = \"9.9.9\"\n[package]\nname = \"ander\"\nversion = \"0.1.0\"\n";
    let next = bump(text);
    assert!(next.starts_with("version = \"9.9.9\"\n"));
    assert!(next.contains("[package]\nname = \"ander\"\nversion = \"2.0.0\""));
}

#[test]
fn version_bump_accepts_a_comment_after_the_table_header() {
    let text = "[package] # app metadata\nname = \"ander\"\nversion = \"0.1.0\"\n";
    let next = set_cargo_version(text, "2.0.0").expect("header comment is valid TOML");
    assert!(next.contains("version = \"2.0.0\""));
}

#[test]
fn version_bump_preserves_comments_crlf_and_rejects_non_literals() {
    let text = "[package]\nname = \"ander\"\nversion = \"0.1.0\" # keep in sync\r\n";
    let next = set_cargo_version(text, "2.0.0").expect("string version");
    assert!(
        next.contains("version = \"2.0.0\" # keep in sync\r\n"),
        "{next:?}"
    );
    assert!(next.ends_with("\r\n"), "CRLF must survive");

    let workspace = "[package]\nname = \"ander\"\nversion = { workspace = true }\n";
    assert!(set_cargo_version(workspace, "2.0.0").is_err());
}

#[test]
fn version_bump_is_idempotent() {
    let once = set_cargo_version(MANIFEST, "0.1.0").expect("the package section has a version");
    assert_eq!(once, MANIFEST);
    let twice = set_cargo_version(&once, "0.1.0").expect("the package section has a version");
    assert_eq!(twice, once);
}

#[test]
fn plist_and_manifest_writes_are_idempotent() {
    let plist = "<key>CFBundleVersion</key>\n    <string>1</string>\n";
    let plist =
        set_plist_string(plist, "CFBundleVersion", "100").expect("the key is followed by a string");
    assert_eq!(
        plist,
        "<key>CFBundleVersion</key>\n    <string>100</string>\n"
    );
    // A key without its <string> line is malformed; replacing the following key would
    // corrupt the plist instead of reporting it.
    let malformed =
        "<key>CFBundleVersion</key>\n    <key>CFBundleIdentifier</key>\n    <string>x</string>\n";
    let err = set_plist_string(malformed, "CFBundleVersion", "100")
        .expect_err("a key must be followed by its own <string>");
    assert!(err.contains("CFBundleIdentifier"), "{err}");
    let truncated = "<key>CFBundleVersion</key>\n";
    assert!(set_plist_string(truncated, "CFBundleVersion", "100").is_err());

    let xml = "<manifest android:versionCode=\"1\" android:versionName=\"0.1.0\">";
    let xml =
        set_xml_attr(xml, "android:versionCode", "100").expect("the manifest has versionCode");
    let xml =
        set_xml_attr(&xml, "android:versionName", "0.1.0").expect("the manifest has versionName");
    assert_eq!(
        xml,
        "<manifest android:versionCode=\"100\" android:versionName=\"0.1.0\">"
    );
}

#[test]
fn mac_dmg_follows_out_dir() {
    let root = test_project("mac-out");
    let parsed = parse_mac(&root, &["--dmg".into(), "--out-dir".into(), "out".into()])
        .expect("valid arguments");
    assert!(parsed.dmg);
    assert_eq!(parsed.out, root.join("out/mac"));
    assert_eq!(parsed.passthrough, Vec::<String>::new());
    assert_eq!(
        parse_mac(&root, &[]).expect("valid arguments").out,
        root.join("dist/mac")
    );
    assert!(parse_mac(&root, &["--out-dir".into()]).is_err());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn bare_key_strips_only_balanced_quotes() {
    assert_eq!(bare_key("\"name\""), "name");
    assert_eq!(bare_key("'name'"), "name");
    assert_eq!(bare_key("name"), "name");
    assert_eq!(bare_key("\""), "\"");
    assert_eq!(bare_key(""), "");
}

#[test]
fn exact_flags_do_not_match_prefixes_or_values() {
    let args = ["--dry-run".to_string(), "--debug".to_string()];
    assert!(has_exact_flag(&args, "--dry-run"));
    assert!(has_exact_flag(&args, "--debug"));
    assert!(!has_exact_flag(&args, "--dmg"));
    assert!(!has_exact_flag(&["--dry-run=1".to_string()], "--dry-run"));
}

#[test]
fn flag_values_never_dangle() {
    assert_eq!(required_value(&[], "--target"), Ok(None));
    assert_eq!(
        required_value(
            &["--target".into(), "aarch64-pc-windows-msvc".into()],
            "--target"
        ),
        Ok(Some("aarch64-pc-windows-msvc"))
    );
    assert_eq!(
        required_value(&["--target=aarch64-pc-windows-msvc".into()], "--target"),
        Ok(Some("aarch64-pc-windows-msvc"))
    );
    let dangling = required_value(&["--bin-path".into()], "--bin-path").expect_err("missing value");
    assert!(dangling.contains("--bin-path"), "{dangling}");
    let swallowed = required_value(&["--target".into(), "--release".into()], "--target")
        .expect_err("next flag must not be a value");
    assert!(swallowed.contains("--target"), "{swallowed}");
}

#[test]
fn logged_commands_quote_arguments_with_spaces() {
    assert_eq!(quote("cargo"), "cargo");
    assert_eq!(quote("/a b/rune"), "\"/a b/rune\"");
    assert_eq!(quote(""), "\"\"");
    assert_eq!(quote("a'b"), "\"a'b\"");
    assert_eq!(
        shown("rune", &["bundle".into(), "a b".into()]),
        "rune bundle \"a b\""
    );
    assert_eq!(
        shown_argv(&["/bin/app".into(), "--scene".into()]),
        "/bin/app --scene"
    );
}

#[test]
fn short_revs_never_split_a_character() {
    assert_eq!(short_rev("45c8ed15007fc", 12), "45c8ed15007f");
    assert_eq!(short_rev("äöü", 2), "äö");
    assert_eq!(short_rev("äöü", 9), "äöü");
}

#[test]
fn version_rejects_flag_typos_instead_of_parsing_them() {
    let root = test_project("version-flag");
    let err = version(&root, &["--bogus".into()]).unwrap_err();
    assert!(err.contains("unknown argument"), "{err}");
    assert!(err.contains("--bogus"), "{err}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn headless_rejects_empty_and_flag_like_values() {
    let root = test_project("headless-values");
    for args in [
        vec!["--scene".to_string(), String::new()],
        vec!["--scene=".to_string()],
        vec!["--theme".to_string(), "--dry-run".to_string()],
        vec!["--size=".to_string()],
        vec!["--baseline".to_string()],
    ] {
        let err = headless(&root, &args).unwrap_err();
        assert!(err.starts_with("--"), "{args:?}: {err}");
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn cargo_home_prefers_the_variable_and_falls_back_to_profile() {
    assert_eq!(
        cargo_home_from(Some("/c".into()), Some("/h".into())),
        Some(PathBuf::from("/c"))
    );
    assert_eq!(
        cargo_home_from(None, Some("/h".into())),
        Some(PathBuf::from("/h/.cargo"))
    );
    assert_eq!(cargo_home_from(None, None), None);
    assert_eq!(
        home_dir_from(None, Some("C:\\Users\\a".into())),
        Some(PathBuf::from("C:\\Users\\a"))
    );
    assert_eq!(
        home_dir_from(Some("/h".into()), Some("C:\\Users\\a".into())),
        Some(PathBuf::from("/h"))
    );
}

#[test]
fn plain_arg_chars_are_identifiers_and_path_punctuation() {
    for c in ['a', 'Z', '0', '-', '_', '.', '/', '=', ':', ',', '@', '+'] {
        assert!(is_plain_arg_char(c), "{c:?}");
    }
    for c in [' ', '"', '\'', '\\', '$', '&', ';'] {
        assert!(!is_plain_arg_char(c), "{c:?}");
    }
}

#[test]
fn mac_flag_parsing_keeps_defaults_and_passthrough() {
    let root = test_project("mac-flags");
    let plain = parse_mac(&root, &[]).expect("valid arguments");
    assert!(!plain.dmg && !plain.debug && !plain.dry_run);
    assert_eq!(plain.out, root.join("dist/mac"));

    let debug =
        parse_mac(&root, &["--debug".into(), "-o".into(), "out".into()]).expect("valid arguments");
    assert!(debug.debug);
    assert_eq!(debug.out, root.join("out/mac"));
    assert_eq!(debug.passthrough, Vec::<String>::new());

    let dry = parse_mac(&root, &["--dry-run".into(), "--dmg".into()]).expect("valid arguments");
    assert!(dry.dry_run && dry.dmg);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn version_codes_match_the_store_formula() {
    assert_eq!(version_code("0.1.0"), Ok(100));
    assert_eq!(version_code("1.2.3"), Ok(10203));
    assert_eq!(version_code("12.34.56"), Ok(123_456));
    assert!(version_code("1.2").is_err());
    assert!(version_code("1.2.x").is_err());
    assert!(
        version_code("1.2.3.4").is_err(),
        "extra components are ambiguous"
    );
}

#[test]
fn version_code_rejects_overflow_instead_of_panicking() {
    assert!(version_code("429497.0.0").is_err());
    assert_eq!(version_code("0.0.0"), Ok(0), "zero is a valid version code");
    assert!(
        version_code("1.100.0").is_err(),
        "minor must stay below 100"
    );
    assert!(
        version_code("1.2.100").is_err(),
        "patch must stay below 100"
    );
}

#[test]
fn version_sync_touches_only_files_whose_text_changed() {
    let root = std::env::temp_dir().join(format!("ander-rune-pkg-version-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("packaging/ios")).unwrap();
    fs::create_dir_all(root.join("packaging/android")).unwrap();
    fs::write(root.join("Cargo.toml"), MANIFEST).unwrap();
    fs::write(
        root.join("packaging/ios/Info.plist"),
        "<key>CFBundleShortVersionString</key>\n    <string>0.1.0</string>\n\
         <key>CFBundleVersion</key>\n    <string>100</string>\n",
    )
    .unwrap();
    fs::write(
        root.join("packaging/android/AndroidManifest.xml"),
        "<manifest android:versionCode=\"100\" android:versionName=\"0.1.0\">",
    )
    .unwrap();

    // Writing the same version should produce no writes: rewriting would bump the mtime
    // and trigger a full rebuild.
    assert_eq!(
        sync_version(&root, "0.1.0").expect("all manifests present"),
        Vec::<&str>::new()
    );

    let changed = sync_version(&root, "0.2.0").expect("all manifests present");
    assert_eq!(changed.len(), 3, "{changed:?}");
    let cargo = fs::read_to_string(root.join("Cargo.toml")).expect("readable");
    assert!(cargo.contains("version = \"0.2.0\""), "{cargo}");
    let manifest =
        fs::read_to_string(root.join("packaging/android/AndroidManifest.xml")).expect("readable");
    assert_eq!(
        manifest,
        "<manifest android:versionCode=\"200\" android:versionName=\"0.2.0\">"
    );
    assert_eq!(
        sync_version(&root, "0.2.0").expect("all manifests present"),
        Vec::<&str>::new()
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn load_config_defaults_to_cargo_and_reads_rune_toml() {
    let root = std::env::temp_dir().join(format!("ander-rune-pkg-config-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"1.2.3\"\n",
    )
    .unwrap();

    let cfg = load_config(&root).expect("readable even with only Cargo.toml");
    assert_eq!(cfg.package, "demo");
    assert_eq!(cfg.name, "demo");
    assert_eq!(cfg.bin, "demo");
    assert_eq!(cfg.lib, "demo");
    assert_eq!(cfg.out_dir, "dist");
    assert_eq!(cfg.version, "1.2.3");

    fs::write(
        root.join("rune.toml"),
        "[bundle]\nname = \"Demo App\"\nbin = \"demo-bin\"\nout_dir = \"out\"\n",
    )
    .unwrap();
    let cfg = load_config(&root).expect("rune.toml overrides");
    assert_eq!(cfg.name, "Demo App");
    assert_eq!(cfg.bin, "demo-bin");
    assert_eq!(cfg.out_dir, "out");
    assert_eq!(cfg.web.assets, Vec::<String>::new());

    fs::write(
        root.join("rune.toml"),
        "[rune-pkg.web]\nassets = [\"packaging/web/sw.js\", \"packaging/web/icons\"]\n",
    )
    .unwrap();
    let cfg = load_config(&root).expect("web assets are recognized");
    assert_eq!(
        cfg.web.assets,
        ["packaging/web/sw.js", "packaging/web/icons"]
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn table_key_handles_tables_and_escaped_values() {
    let text = "name = \"top\"\n[bundle]\nname = \"App\"\nbin = demo\n[android]\nbin = \"x\"\n";
    assert_eq!(table_key(text, "bundle", "name").as_deref(), Some("App"));
    assert_eq!(table_key(text, "bundle", "bin"), None);
    assert_eq!(table_key(text, "android", "bin").as_deref(), Some("x"));
    assert_eq!(table_key(text, "bundle", "missing"), None);

    let text = "[bundle]\nname = \"unterminated\nbin = \"a\\\"b\"\n";
    // The malformed `name` must not hide the later valid `bin`, and an escaped quote
    // belongs to the value instead of ending it.
    assert_eq!(table_key(text, "bundle", "bin").as_deref(), Some("a\"b"));
    assert_eq!(table_key(text, "bundle", "name"), None);
}

#[test]
fn section_names_ignore_key_quoting() {
    assert_eq!(
        section_of("[target.'x86_64-pc-windows-msvc']"),
        "target.x86_64-pc-windows-msvc"
    );
    assert_eq!(section_of("[\"alias\"]"), "alias");
    assert_eq!(section_of("[[bin]]"), "bin");
}

#[test]
fn table_array_ignores_keys_inside_another_multiline_array() {
    let text = "[rune-pkg.verify]\nother = [\nscenes = [\"wrong\"]\n]\nscenes = [\"right\"]\n";
    assert_eq!(
        table_array(text, "rune-pkg.verify", "scenes"),
        Some(vec!["right".to_string()])
    );
}

#[test]
fn table_array_keeps_commas_and_hashes_inside_strings() {
    let text = "[rune-pkg.verify]\nscenes = [\"a,b\", 'c#d', \"e\\u0041\",] # tail\n";
    assert_eq!(
        table_array(text, "rune-pkg.verify", "scenes"),
        Some(vec!["a,b".into(), "c#d".into(), "eA".into()])
    );
    // A multi-line array item may contain `=` without looking like a config key.
    let text = "[rune-pkg.verify]\nscenes = [\n    \"a=b\", # note\n]\n";
    assert_eq!(
        table_array(text, "rune-pkg.verify", "scenes"),
        Some(vec!["a=b".into()])
    );
    assert!(validate_rune_pkg(text).is_ok());
}

#[test]
fn table_array_treats_backslash_as_data_in_literal_strings() {
    // TOML literal strings have no escapes: a trailing backslash is data, not an escaped quote.
    let text = "[rune-pkg.verify]\nscenes = ['C:\\']\n";
    assert_eq!(
        table_array(text, "rune-pkg.verify", "scenes"),
        Some(vec!["C:\\".to_string()])
    );
    assert!(validate_rune_pkg(text).is_ok());
}

#[test]
fn project_paths_come_from_rune_pkg_table_with_sane_defaults() {
    let root = std::env::temp_dir().join(format!("ander-rune-pkg-paths-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();

    let cfg = load_config(&root).expect("readable without rune.toml");
    assert_eq!(cfg.ios.template, "packaging/ios");
    assert_eq!(cfg.ios.min, "16.0");
    assert_eq!(cfg.web.template, "packaging/web/index.html");
    assert_eq!(cfg.icons.source, "assets/icon-1024.png");
    assert_eq!(cfg.linux.id, "");
    assert_eq!(cfg.linux.category, "Utility");
    assert!(
        cfg.verify.scenes.is_empty(),
        "a generic project guesses no scenes by default"
    );
    assert_eq!(cfg.all, ["mac", "windows", "android", "ios"]);

    fs::write(
        root.join("rune.toml"),
        "[rune-pkg]\nall = [\"mac\", \"linux\"]\n\
         [rune-pkg.ios]\ntemplate = \"ios-template\"\nmin = \"17.0\"\n\
         [rune-pkg.icons]\nsource = \"art/icon.png\"\n\
         [rune-pkg.linux]\nid = \"dev.ander\"\ncategory = \"Graphics\"\n\
         [rune-pkg.verify]\nscenes = [\"main\", \"detail\"]\n",
    )
    .unwrap();
    let cfg = load_config(&root).expect("overrides");
    assert_eq!(cfg.ios.template, "ios-template");
    assert_eq!(cfg.ios.min, "17.0");
    assert_eq!(cfg.icons.source, "art/icon.png");
    assert_eq!(cfg.linux.id, "dev.ander");
    assert_eq!(cfg.linux.category, "Graphics");
    assert_eq!(cfg.verify.scenes, ["main", "detail"]);
    assert_eq!(cfg.all, ["mac", "linux"]);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn linux_id_defaults_to_the_bundle_parent_and_accepts_an_override() {
    let root = std::env::temp_dir().join(format!("ander-rune-pkg-linux-id-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();
    fs::write(root.join("rune.toml"), "[bundle]\nid = \"dev.ander.app\"\n").unwrap();
    assert_eq!(load_config(&root).unwrap().linux.id, "dev.ander");

    fs::write(root.join("rune.toml"), "[bundle]\nid = \"dev.ander\"\n").unwrap();
    assert_eq!(load_config(&root).unwrap().linux.id, "dev.ander");

    fs::write(
        root.join("rune.toml"),
        "[bundle]\nid = \"dev.ander.app\"\n[rune-pkg.linux]\nid = \"com.andera.ander\"\n",
    )
    .unwrap();
    assert_eq!(load_config(&root).unwrap().linux.id, "com.andera.ander");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn config_defaults_follow_cargo_target_names() {
    let root = std::env::temp_dir().join(format!("ander-rune-pkg-names-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo-app\"\nversion = \"1.0.0\"\n\n[[bin]]\nname = \"demo\"\npath = \"src/main.rs\"\n",
    )
    .unwrap();

    let cfg = load_config(&root).expect("package metadata is enough");
    assert_eq!(
        cfg.lib, "demo_app",
        "Cargo replaces hyphens in library targets"
    );
    assert_eq!(cfg.bin, "demo", "the binary defaults to the [[bin]] target");

    fs::write(root.join("rune.toml"), "[bundle]\nbin = \"custom\"\n").unwrap();
    assert_eq!(load_config(&root).expect("override").bin, "custom");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn table_array_handles_spaces_quotes_and_missing_keys() {
    let bare = "[rune-pkg.verify]\nscenes = [one]\n";
    assert_eq!(
        table_array(bare, "rune-pkg.verify", "scenes"),
        Some(vec!["one".to_string()])
    );
    let text = "[rune-pkg.verify]\nscenes = [ \"a\", 'b' , \"c\" ]\nempty = []\n";
    assert_eq!(
        table_array(text, "rune-pkg.verify", "scenes"),
        Some(vec!["a".to_string(), "b".to_string(), "c".to_string()])
    );
    assert_eq!(
        table_array(text, "rune-pkg.verify", "empty"),
        Some(Vec::new())
    );
    assert_eq!(table_array(text, "rune-pkg.verify", "missing"), None);

    let multiline = "[rune-pkg.verify]\nscenes = [\n    \"home\",\n    \"settings\", # comment\n]\n[rune-pkg]\nall = [\n    \"mac\",\n    \"wasm\",\n]\n";
    assert_eq!(
        table_array(multiline, "rune-pkg.verify", "scenes"),
        Some(vec!["home".to_string(), "settings".to_string()])
    );
    assert_eq!(
        table_array(multiline, "rune-pkg", "all"),
        Some(vec!["mac".to_string(), "wasm".to_string()])
    );
}

#[test]
fn root_discovery_walks_up_and_honors_manifest_path() {
    let base = std::env::temp_dir().join(format!("ander-rune-pkg-root-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let app = base.join("app");
    let nested = app.join("src/deep");
    fs::create_dir_all(&nested).unwrap();
    fs::write(
        app.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();

    assert_eq!(discover_root(&nested, None).unwrap(), app);
    assert_eq!(
        discover_root(&base, Some(Path::new("app/Cargo.toml"))).unwrap(),
        app
    );
    assert!(discover_root(&base, None).is_err());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn global_args_are_stripped_before_the_subcommand() {
    let cwd = Path::new("/repo/app");
    let (rest, manifest) = extract_global_args(
        &[
            "--manifest-path".into(),
            "Cargo.toml".into(),
            "mac".into(),
            "--debug".into(),
        ],
        cwd,
    )
    .unwrap();
    assert_eq!(rest, ["mac", "--debug"]);
    assert_eq!(manifest.as_deref(), Some(Path::new("/repo/app/Cargo.toml")));

    assert!(extract_global_args(&["mac".into(), "--manifest-path".into()], cwd).is_err());
    assert!(
        extract_global_args(&["--manifest-path".into(), "--debug".into()], cwd).is_err(),
        "another flag must not become the manifest path"
    );
    assert!(extract_global_args(&["--manifest-path=".into()], cwd).is_err());
}

#[test]
fn pinned_rev_accepts_both_quote_styles() {
    let root = std::env::temp_dir().join(format!("ander-rune-pkg-rev-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        "[dependencies]\nrune = { git = 'https://github.com/anomalyco/rune', rev = 'abc123' }\n",
    )
    .unwrap();
    assert_eq!(pinned_rev(&root).unwrap(), "abc123");
    fs::write(
        root.join("Cargo.toml"),
        "[dependencies]\nrune = { git = 'https://github.com/anomalyco/rune' }\n",
    )
    .unwrap();
    assert!(pinned_rev(&root).is_err());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn rune_version_must_match_the_pinned_rev() {
    let rev = "45c8ed15007fc86cc2dbfc76eb2cc37d8cc09516";
    assert!(version_has_rev("rune 0.0.1 (45c8ed15007f)", rev));
    assert!(!version_has_rev("rune 0.0.1 (deadbeef0000)", rev));
    assert!(!version_has_rev("rune 0.0.1", rev));
}

#[test]
fn rune_lookup_prefers_explicit_path_then_path_then_cached_install() {
    let base = std::env::temp_dir().join(format!("ander-rune-pkg-locate-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("bin")).unwrap();
    fs::create_dir_all(base.join("target/rune-cli/bin")).unwrap();
    fs::write(base.join("bin/custom-rune"), "").unwrap();
    fs::write(base.join("target/rune-cli/bin/rune"), "").unwrap();

    let explicit = base.join("bin/custom-rune");
    assert_eq!(
        locate_rune(
            Some(explicit.clone()),
            None,
            &base.join("target/rune-cli/bin/rune")
        )
        .unwrap(),
        explicit
    );
    assert_eq!(
        locate_rune(
            None,
            Some(PathBuf::from("/usr/bin/rune")),
            &base.join("target/rune-cli/bin/rune")
        )
        .unwrap(),
        PathBuf::from("/usr/bin/rune")
    );
    assert_eq!(
        locate_rune(None, None, &base.join("target/rune-cli/bin/rune")).unwrap(),
        base.join("target/rune-cli/bin/rune")
    );
    assert!(locate_rune(Some(base.join("missing")), None, &base.join("nope")).is_err());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn copy_tree_keeps_nested_layout() {
    let base = std::env::temp_dir().join(format!("ander-rune-pkg-copy-{}", std::process::id()));
    let src = base.join("template");
    let dst = base.join("stage/Template");
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(src.join("AppIcon.appiconset")).unwrap();
    fs::write(src.join("Info.plist"), "plist").unwrap();
    fs::write(src.join("AppIcon.appiconset/Contents.json"), "{}").unwrap();
    copy_tree(&src, &dst).unwrap();
    assert_eq!(fs::read_to_string(dst.join("Info.plist")).unwrap(), "plist");
    assert_eq!(
        fs::read_to_string(dst.join("AppIcon.appiconset/Contents.json")).unwrap(),
        "{}"
    );
    assert!(copy_tree(&base.join("missing"), &dst).is_err());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn web_entry_is_rewritten_to_the_crate_lib_name() {
    let html = "<script type=\"module\">import init from \"./ander.js\";</script>";
    assert_eq!(
        rewrite_web_entry(html, "demo"),
        "<script type=\"module\">import init from \"./demo.js\";</script>"
    );
    assert_eq!(
        rewrite_web_entry("import init from \"./%LIB%.js\";", "demo"),
        "import init from \"./demo.js\";"
    );
}

#[test]
fn windows_assets_use_configured_paths_or_bin_convention() {
    let root = Path::new("/app/");
    assert_eq!(
        win_asset(root, "", "demo", "ico"),
        PathBuf::from("/app/packaging/windows/demo.ico")
    );
    assert_eq!(
        win_asset(root, "art/app.ico", "demo", "ico"),
        PathBuf::from("/app/art/app.ico")
    );
}

#[test]
fn all_platforms_follow_config_order_and_reject_typos() {
    let names = ["linux".to_string(), "mac".to_string(), "web".to_string()];
    let platforms = parse_platforms(&names, "test").unwrap();
    assert_eq!(platforms, [Platform::Linux, Platform::Mac, Platform::Wasm]);
    let why = parse_platforms(&["window".into()], "test").unwrap_err();
    assert!(why.contains("window"), "{why}");
    assert!(why.contains("allowed: mac"), "{why}");
}

#[test]
fn android_release_and_debug_map_to_upstream_flags() {
    assert_eq!(
        android_args(
            &["--release".into(), "--dry-run".into()],
            &[],
            &[],
            Profile::Release
        ),
        ["android", "build", "--release", "--dry-run"]
    );
    assert_eq!(
        android_args(
            &["--debug".into(), "--dry-run".into()],
            &[],
            &[],
            Profile::Debug
        ),
        ["android", "build", "--dry-run"]
    );
}

#[test]
fn selected_abi_follows_flag_then_single_config_then_default() {
    let single = AndroidConfig {
        sources: Vec::new(),
        manifest: String::new(),
        abis: vec!["arm64-v8a".into()],
        strip: String::new(),
        compress_native_libs: false,
        min_sdk: None,
        dex: Vec::new(),
    };
    assert_eq!(selected_abi(&single, &[]).as_deref(), Some("arm64-v8a"));
    assert_eq!(
        selected_abi(&single, &["--abi".into(), "armeabi-v7a".into()]).as_deref(),
        Some("armeabi-v7a")
    );
    assert_eq!(
        selected_abi(&single, &["--split-per-abi".into()]).as_deref(),
        Some("arm64-v8a"),
        "a single configured ABI wins over --split-per-abi"
    );

    let multi = AndroidConfig {
        abis: vec!["arm64-v8a".into(), "armeabi-v7a".into()],
        ..single
    };
    assert_eq!(
        selected_abi(&multi, &[]).as_deref(),
        Some("x86_64"),
        "several configured ABIs and no flag falls back to upstream's default"
    );
    assert_eq!(
        selected_abi(&multi, &["--split-per-abi".into()]),
        None,
        "--split-per-abi builds every configured ABI in one command"
    );
}

#[test]
fn android_release_flags_follow_config_unless_passed_explicitly() {
    let android = AndroidConfig {
        sources: Vec::new(),
        manifest: String::new(),
        abis: Vec::new(),
        strip: "symbols".into(),
        compress_native_libs: true,
        min_sdk: None,
        dex: Vec::new(),
    };
    let mut cmd = Vec::new();
    append_release_flags(&mut cmd, &[], &android, Profile::Release);
    assert_eq!(cmd, ["--strip=symbols", "--compress-native-libs"]);

    let mut cmd = Vec::new();
    append_release_flags(
        &mut cmd,
        &["--strip=none".into(), "--compact".into()],
        &android,
        Profile::Release,
    );
    assert!(cmd.is_empty(), "explicit flags win: {cmd:?}");

    let mut cmd = Vec::new();
    append_release_flags(
        &mut cmd,
        &["--keep-debug-symbols".into()],
        &android,
        Profile::Release,
    );
    assert_eq!(
        cmd,
        ["--compress-native-libs"],
        "keep-debug-symbols replaces the strip but still compresses"
    );

    let mut cmd = Vec::new();
    append_release_flags(&mut cmd, &[], &android, Profile::Debug);
    assert!(cmd.is_empty(), "debug builds keep symbols: {cmd:?}");
}

#[test]
fn android_run_forwards_upstream_flags_as_whole_tokens() {
    let args: Vec<String> = [
        "--device=emulator-5554",
        "--serial",
        "R58M",
        "--min-sdk=28",
        "--keystore",
        "keys/release.jks",
        "--inspect",
        "--debug",
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    let request = parse_run_request(&args).expect("the flags are well formed");
    assert_eq!(request.device.as_deref(), Some("emulator-5554"));
    assert_eq!(request.serial.as_deref(), Some("R58M"));
    assert!(request.inspect);
    assert_eq!(
        request.forwarded,
        ["--min-sdk=28", "--keystore", "keys/release.jks"],
        "`--flag=value` must reach upstream as one token"
    );
    let err = parse_run_request(&["--avd".to_string()]).expect_err("--avd needs a value");
    assert!(err.contains("--avd"), "{err}");
}

#[test]
fn android_config_parses_abis_strip_and_compress() {
    let root = test_project("android-config");
    fs::write(
        root.join("rune.toml"),
        "[bundle]\nmin_macos = \"13.0\"\n\n[android]\nabis = [\"arm64-v8a\", \"armeabi-v7a\"]\n\n\
         [rune-pkg.android]\nstrip = \"symbols\"\ncompress_native_libs = true\n",
    )
    .unwrap();
    let cfg = load_config(&root).unwrap();
    assert_eq!(cfg.min_macos, "13.0");
    assert_eq!(cfg.android.abis, ["arm64-v8a", "armeabi-v7a"]);
    assert_eq!(cfg.android.strip, "symbols");
    assert!(cfg.android.compress_native_libs);
    let envs = deployment_target_env(&cfg);
    if env::var_os("MACOSX_DEPLOYMENT_TARGET").is_none() {
        assert_eq!(envs, vec![("MACOSX_DEPLOYMENT_TARGET", "13.0".to_string())]);
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn size_report_reads_profile_and_artifacts() {
    let cargo =
        "[profile.release]\nlto = \"thin\"\nstrip = \"symbols\"\n\n[profile.dev]\nopt-level = 1\n";
    assert_eq!(
        release_profile_keys(cargo),
        ["lto=\"thin\"", "strip=\"symbols\""]
    );
    // A top-level key before the table header does not belong to [profile.release].
    assert_eq!(
        release_profile_keys("strip = \"none\"\n[profile.release]\nlto = true\n"),
        ["lto=true"]
    );
    // A trailing comment on the header must not hide the section.
    assert_eq!(
        release_profile_keys("[profile.release] # optimized\nstrip = \"symbols\"\n"),
        ["strip=\"symbols\""]
    );
    assert_eq!(human_size(512), "512 B");
    assert_eq!(human_size(2048), "2 KB");
    assert_eq!(human_size(3 * 1024 * 1024), "3.0 MB");
    assert_eq!(human_size(3 * 1024 * 1024 + 1007 * 1024), "4.0 MB");

    let dir = std::env::temp_dir().join(format!("ander-rune-pkg-size-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("App.app/Contents")).unwrap();
    fs::write(dir.join("a.zip"), vec![0u8; 100]).unwrap();
    fs::write(dir.join("App.app/Contents/bin"), vec![0u8; 50]).unwrap();
    let sizes = scan(&dir).unwrap();
    assert_eq!(sizes[0], ("App.app".to_string(), 50));
    assert_eq!(sizes[1], ("a.zip".to_string(), 100));
    assert!(scan(&dir.join("missing")).is_err());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
#[cfg(unix)]
fn executable_rejects_missing_and_non_executable_paths() {
    use std::os::unix::fs::PermissionsExt;

    let root = test_project("executable");
    let file = root.join("plain");
    fs::write(&file, "").unwrap();
    assert!(!executable(&file));
    assert!(!executable(&root.join("missing")));
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(executable(&file));
    let _ = fs::remove_dir_all(&root);
}

#[test]
#[cfg(windows)]
fn in_path_at_tries_pathext_on_windows() {
    let dir = std::env::temp_dir().join(format!("ander-rune-pkg-pathext-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("tool.exe"), "").unwrap();
    let only = env::join_paths([&dir]).unwrap();
    assert!(in_path_at(&only, "tool"));
    assert!(!in_path_at(&only, "other"));
    let _ = fs::remove_dir_all(&dir);
}

fn test_project(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("ander-rune-pkg-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    root
}

#[test]
fn rune_pkg_schema_rejects_unknown_and_legacy_keys() {
    assert!(validate_rune_pkg("[rune-pkg]\nall = [\"mac\"]\n").is_ok());
    assert!(validate_rune_pkg("[rune-pkg.linux]\nid = \"dev.ander\"\n").is_ok());
    assert!(
        validate_rune_pkg("[rune-pkg.icons] # icon\nsource = \"x\"\n").is_ok(),
        "a trailing comment on a table header is allowed"
    );
    let legacy = validate_rune_pkg("[rune-pkg]\nios_template = \"x\"\n").unwrap_err();
    assert!(legacy.contains("[rune-pkg.ios]"), "{legacy}");
    let unknown = validate_rune_pkg("[rune-pkg.ios]\ntemplat = \"x\"\n").unwrap_err();
    assert!(unknown.contains("templat"), "{unknown}");
    assert!(
        unknown.contains(":2:"),
        "the error must carry the real line number: {unknown}"
    );
    assert!(validate_rune_pkg("[rune-pkg.nope]\nx = 1\n").is_err());
    assert!(validate_rune_pkg("[rune-pkg]\nall = [\"mac\", \"web\"]\n").is_ok());
    assert!(validate_rune_pkg("[rune-pkg]\nall = [\"window\"]\n").is_err());
    assert!(validate_rune_pkg("[rune-pkg.verify]\nsize = \"1x1\"\n").is_ok());
    assert!(validate_rune_pkg("[rune-pkg.verify]\nsize = \"wide\"\n").is_err());
    assert!(validate_rune_pkg("[rune-pkg.verify]\nsize = \"0x736\"\n").is_err());
}

#[test]
fn doctor_platform_selection_defaults_to_config_and_rejects_typos() {
    let root = test_project("doctor");
    let cfg = load_config(&root).unwrap();
    let (all, strict) = doctor_args(&[], &cfg).unwrap();
    assert!(!strict);
    let ids: Vec<&str> = all.iter().map(|platform| platform.id()).collect();
    assert_eq!(ids, ["mac", "windows", "android", "ios"]);

    let (selected, strict) =
        doctor_args(&["--platform=web,mac".into(), "--strict".into()], &cfg).unwrap();
    assert!(strict);
    assert_eq!(selected[0], Platform::Wasm);
    assert_eq!(selected[1], Platform::Mac);
    assert!(doctor_args(&["--platform=nope".into()], &cfg).is_err());
    assert!(doctor_args(&["--platform=".into()], &cfg).is_err());
    assert!(doctor_args(&["--platform".into()], &cfg).is_err());
    assert!(doctor_args(&["--platform".into(), "--strict".into()], &cfg).is_err());
    assert!(doctor_args(&["--bogus".into()], &cfg).is_err());
    let mut names = Vec::new();
    push_platform_names("mac, web", &mut names).unwrap();
    assert_eq!(names, ["mac", "web"]);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn take_out_normalizes_all_spellings() {
    let (rest, out) = take_out(&[
        "--release".into(),
        "-o".into(),
        "build".into(),
        "--dry-run".into(),
    ])
    .unwrap();
    assert_eq!(rest, ["--release", "--dry-run"]);
    assert_eq!(out.as_deref(), Some("build"));

    let (rest, out) = take_out(&["--out-dir=artifacts".into(), "--debug".into()]).unwrap();
    assert_eq!(rest, ["--debug"]);
    assert_eq!(out.as_deref(), Some("artifacts"));
    assert!(take_out(&["--out-dir".into()]).is_err());
    assert!(take_out(&["-o".into(), "a".into(), "--out".into(), "b".into()]).is_err());
    assert!(take_out(&["-o".into(), "--debug".into()]).is_err());
    assert!(take_out(&["--out-dir=".into()]).is_err());
}

#[test]
fn rune_app_detection_accepts_cargo_table_dependencies() {
    assert!(is_rune_app(
        "[dependencies.rune]\ngit = \"https://example.invalid/rune\"\n"
    ));
    assert!(is_rune_app(
        "[target.'cfg(unix)'.dependencies.rune-kit]\npath = \"../rune-kit\"\n"
    ));
    assert!(!is_rune_app("[dependencies]\nserde = \"1\"\n"));
}

#[test]
fn command_errors_point_at_a_page_that_exists() {
    let why = unknown_arg("ios", "--nope");
    assert!(why.contains("--nope"), "{why}");
    assert!(why.contains("cargo rune-pkg ios --help"), "{why}");
    assert!(crate::help_for(&["ios".into()]).contains("cargo rune-pkg ios"));
    assert!(crate::help_for(&["android".into(), "run".into()]).contains("android run"));
    assert!(crate::help_for(&["nope".into()]).contains("Commands:"));
}

#[test]
fn layout_refuses_to_clobber_a_foreign_directory() {
    let root = std::env::temp_dir().join(format!(
        "ander-rune-pkg-layout-guard-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();
    let cfg = load_config(&root).unwrap();
    let layout = Layout::new(&root, &cfg, Platform::Ios, Some("out"), "debug");
    fs::create_dir_all(layout.dir()).unwrap();
    fs::write(layout.dir().join("keep.txt"), "user data").unwrap();
    assert!(
        layout.prepare().is_err(),
        "no manifest means the directory is not ours"
    );
    assert!(layout.dir().join("keep.txt").is_file());

    fs::write(layout.dir().join("manifest.json"), "{}").unwrap();
    layout
        .prepare()
        .expect("a previous rune-pkg manifest is safe to replace");
    assert!(!layout.dir().join("keep.txt").exists());
    assert!(layout.dir().is_dir());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn wasm_opt_args_enable_only_target_features() {
    let args = wasm_opt_args();
    assert_eq!(args[0], "-Oz", "{args:?}");
    // binaryen by default only enables sign-ext/mutable-globals; reading rustc's bulk-memory
    // module would fail validation
    assert!(args.iter().any(|a| a == "--enable-bulk-memory"), "{args:?}");
    // `--all-features` makes binaryen emit encodings browsers cannot compile
    assert!(!args.iter().any(|a| a == "--all-features"), "{args:?}");
    // Every feature exists in binaryen 123+ (older versions exit with Unknown option)
    for flag in args.iter().skip(1) {
        assert!(flag.starts_with("--enable-"), "{args:?}");
    }
}

#[test]
fn cargo_subcommand_name_is_not_a_platform() {
    assert_eq!(invoke_args(vec!["rune-pkg".into(), "mac".into()]), ["mac"]);
    assert_eq!(invoke_args(vec!["mac".into()]), ["mac"]);
    assert_eq!(invoke_args(Vec::new()), Vec::<String>::new());
}

#[test]
fn layout_writes_only_the_platform_manifest() {
    let root = test_project("layout");
    let cfg = load_config(&root).expect("config readable");
    let layout = Layout::new(&root, &cfg, Platform::Mac, Some("out"), "release");
    assert_eq!(layout.dir(), root.join("out/mac"));
    fs::create_dir_all(layout.dir().join("Demo.app")).unwrap();
    fs::write(layout.dir().join("a.zip"), [1u8, 2, 3]).unwrap();
    fs::write(layout.dir().join("Demo.app/bin"), [0u8; 5]).unwrap();
    fs::write(layout.dir().join("manifest.json"), "stale").unwrap();
    layout.record(&cfg).unwrap();

    let platform = fs::read_to_string(layout.dir().join("manifest.json")).unwrap();
    assert!(platform.contains("\"platform\": \"mac\""), "{platform}");
    assert!(
        platform.contains("\"path\": \"a.zip\", \"bytes\": 3"),
        "{platform}"
    );
    assert!(
        platform.contains("\"path\": \"Demo.app\", \"bytes\": 5"),
        "{platform}"
    );
    assert!(!platform.contains("manifest.json"), "{platform}");

    // A single-platform command must not replace the aggregate written by `all`.
    assert!(!root.join("out/manifest.json").exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn root_manifest_aggregates_successful_platforms() {
    let root = test_project("manifest");
    let cfg = load_config(&root).expect("config readable");
    for platform in [Platform::Mac, Platform::Wasm] {
        fs::create_dir_all(root.join("dist").join(platform.dir())).unwrap();
        fs::write(
            root.join("dist").join(platform.dir()).join("artifact"),
            [0u8; 7],
        )
        .unwrap();
    }
    write_root_manifest(
        &root.join("dist"),
        &cfg,
        &[(Platform::Mac, "release"), (Platform::Wasm, "debug")],
    )
    .unwrap();
    let json = fs::read_to_string(root.join("dist/manifest.json")).unwrap();
    assert!(json.contains("\"platform\": \"mac\""), "{json}");
    assert!(json.contains("\"platform\": \"wasm\""), "{json}");
    assert!(json.contains("\"profile\": \"debug\""), "{json}");
    assert!(json.contains("\"path\": \"web\""), "{json}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn init_scaffolds_a_rune_app_and_keeps_existing_files() {
    let root = rune_project("init-scaffold");
    init(&root, &[]).unwrap();

    let cfg = load_config(&root).expect("generated config readable");
    assert_eq!(cfg.bin, "demo-app");
    assert_eq!(cfg.name, "Demo App");
    assert_eq!(cfg.lib, "demo_core");
    assert_eq!(cfg.version, "1.2.3");
    assert_eq!(cfg.icons.source, "assets/icon-1024.png");

    let toml = fs::read_to_string(root.join("rune.toml")).unwrap();
    assert!(toml.contains("id = \"dev.demoapp.app\""), "{toml}");
    assert!(toml.contains("[rune-pkg.icons]"), "{toml}");
    let toolchain = fs::read_to_string(root.join("rust-toolchain.toml")).unwrap();
    assert!(toolchain.contains("[toolchain]"), "{toolchain}");

    for path in [
        "rust-toolchain.toml",
        "assets/icon-1024.png",
        "assets/icon-256.png",
        "assets/icon.svg",
        "packaging/macos/AppIcon.icns",
        "packaging/windows/demo-app.ico",
        "packaging/windows/demo-app.manifest",
        "packaging/android/AndroidManifest.xml",
        "packaging/android/res/mipmap-xxxhdpi/ic_launcher.png",
        "packaging/ios/Info.plist",
        "packaging/ios/AnderView.swift",
        "packaging/ios/AppIcon.appiconset/icon-1024.png",
        "packaging/web/index.html",
    ] {
        assert!(root.join(path).is_file(), "missing {path}");
    }
    let cargo_config = fs::read_to_string(root.join(".cargo/config.toml")).unwrap();
    assert!(
        cargo_config.contains("target-feature=+crt-static"),
        "{cargo_config}"
    );
    assert!(
        cargo_config.contains("pkg = \"rune-pkg\""),
        "{cargo_config}"
    );
    assert!(
        cargo_config.contains("pkg-init = \"pkg init\""),
        "{cargo_config}"
    );
    let png = fs::read(root.join("assets/icon-1024.png")).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    let icns = fs::read(root.join("packaging/macos/AppIcon.icns")).unwrap();
    assert_eq!(&icns[..4], b"icns");
    let android = fs::read_to_string(root.join("packaging/android/AndroidManifest.xml")).unwrap();
    assert!(android.contains("package=\"dev.demoapp.app\""), "{android}");
    assert!(
        android.contains("android:versionCode=\"10203\""),
        "{android}"
    );
    assert!(android.contains("android:label=\"Demo App\""), "{android}");
    assert!(android.contains("android:value=\"demo_core\""), "{android}");
    assert!(
        android.contains("dev.demoapp.app.rune.clipboard"),
        "{android}"
    );
    let plist = fs::read_to_string(root.join("packaging/ios/Info.plist")).unwrap();
    assert!(
        plist.contains("<string>dev.demoapp.app</string>"),
        "{plist}"
    );
    assert!(plist.contains("<string>10203</string>"), "{plist}");
    assert!(plist.contains("<string>16.0</string>"), "{plist}");
    assert_eq!(
        u32::from_be_bytes(icns[4..8].try_into().unwrap()) as usize,
        icns.len()
    );
    // An existing user file is an asset: without --force it is not overwritten, only
    // missing items are filled in.
    fs::write(root.join("assets/icon.svg"), "custom").unwrap();
    init(&root, &[]).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("assets/icon.svg")).unwrap(),
        "custom"
    );

    init(&root, &["--force".into()]).unwrap();
    assert!(
        fs::read_to_string(root.join("assets/icon.svg"))
            .unwrap()
            .contains("<svg")
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn init_reuses_existing_config_metadata_for_missing_templates() {
    let root = rune_project("init-meta");
    init(&root, &[]).unwrap();
    let toml = fs::read_to_string(root.join("rune.toml")).unwrap();
    fs::write(
        root.join("rune.toml"),
        toml.replace("name = \"Demo App\"", "name = \"Custom App\""),
    )
    .unwrap();
    fs::remove_file(root.join("packaging/web/index.html")).unwrap();
    init(&root, &[]).unwrap();
    let web = fs::read_to_string(root.join("packaging/web/index.html")).unwrap();
    assert!(web.contains("Custom App"), "{web}");

    // Without --force the custom config is preserved; --force rewrites it from scratch.
    init(&root, &["--force".into()]).unwrap();
    let toml = fs::read_to_string(root.join("rune.toml")).unwrap();
    assert!(toml.contains("name = \"Demo App\""), "{toml}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn init_writes_the_complete_embedded_template_set() {
    let root = rune_project("init-complete");
    let summary = init_report(&root, &[]).unwrap();
    assert!(
        summary.contains("wrote 19 files, skipped 0 existing files"),
        "{summary}"
    );
    let mut files = Vec::new();
    for dir in ["assets", "packaging"] {
        collect_files(&root.join(dir), &root, &mut files);
    }
    files.sort();
    assert_eq!(
        files,
        [
            "assets/icon-1024.png",
            "assets/icon-256.png",
            "assets/icon.svg",
            "packaging/android/AndroidManifest.xml",
            "packaging/android/res/mipmap-hdpi/ic_launcher.png",
            "packaging/android/res/mipmap-mdpi/ic_launcher.png",
            "packaging/android/res/mipmap-xhdpi/ic_launcher.png",
            "packaging/android/res/mipmap-xxhdpi/ic_launcher.png",
            "packaging/android/res/mipmap-xxxhdpi/ic_launcher.png",
            "packaging/ios/AnderView.swift",
            "packaging/ios/AppIcon.appiconset/Contents.json",
            "packaging/ios/AppIcon.appiconset/icon-1024.png",
            "packaging/ios/Info.plist",
            "packaging/macos/AppIcon.icns",
            "packaging/web/index.html",
            "packaging/windows/demo-app.ico",
            "packaging/windows/demo-app.manifest",
        ]
    );
    assert!(root.join("rune.toml").is_file());
    let summary = init_report(&root, &[]).unwrap();
    assert!(
        summary.contains("wrote 0 files, skipped 19 existing files"),
        "{summary}"
    );
    let summary = init_report(&root, &["--force".into()]).unwrap();
    assert!(
        summary.contains("wrote 19 files, skipped 0 existing files (--force overwrites)"),
        "{summary}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn init_merges_cargo_config_without_losing_user_entries() {
    let root = rune_project("init-cargo-config");
    fs::create_dir_all(root.join(".cargo")).unwrap();
    let original = r#"[build]
jobs = 2

[alias]
pkg = "my-pkg"
custom = "echo hi"

[target.x86_64-pc-windows-msvc]
# keep this comment
rustflags = [
    "-C",
    "target-feature=+sse2",
    "link-arg=-Wl,--defsym=[foo]]",
    "link-arg=-Wl,--defsym=hash#value",
    "link-arg=-Wl,--defsym=\"quoted\"",
]

[net]
offline = true
"#;
    let path = root.join(".cargo/config.toml");
    fs::write(&path, original).unwrap();

    init(&root, &[]).unwrap();
    let merged = fs::read_to_string(&path).unwrap();
    for kept in [
        "jobs = 2",
        "pkg = \"my-pkg\"",
        "custom = \"echo hi\"",
        "\"target-feature=+sse2\"",
        "link-arg=-Wl,--defsym=[foo]]",
        "link-arg=-Wl,--defsym=hash#value",
        "link-arg=-Wl,--defsym=\\\"quoted\\\"",
        "target-feature=+crt-static",
        "# keep this comment",
        "offline = true",
        "pkg-mac = \"pkg mac --dmg\"",
    ] {
        assert!(merged.contains(kept), "missing {kept:?} in:\n{merged}");
    }
    assert_eq!(merged.matches("pkg = ").count(), 1, "{merged}");
    assert_eq!(
        merged.matches("target-feature=+crt-static").count(),
        1,
        "{merged}"
    );
    assert!(merged.contains("pkg-init = \"pkg init\""), "{merged}");
    assert!(
        merged.contains("pkg-android-run = \"pkg android run\""),
        "{merged}"
    );
    assert!(merged.contains("pkg-dev = \"pkg dev\""), "{merged}");

    // Re-running must be a no-op, and --force must not turn this user-owned file
    // back into a generated template.
    let before = merged.clone();
    init(&root, &[]).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), before);
    init(&root, &["--force".into()]).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), before);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn init_adds_rustflags_to_existing_and_empty_target_tables() {
    for (tag, config) in [
        (
            "init-cargo-config-no-flags",
            "[build]\njobs = 1\n\n[target.x86_64-pc-windows-msvc]\n# keep\n\n[net]\noffline = true\n",
        ),
        (
            "init-cargo-config-empty-target",
            "[target.x86_64-pc-windows-msvc]\n\n[net]\noffline = true\n",
        ),
    ] {
        let root = rune_project(tag);
        fs::create_dir_all(root.join(".cargo")).unwrap();
        let path = root.join(".cargo/config.toml");
        fs::write(&path, config).unwrap();
        init(&root, &[]).unwrap();
        let merged = fs::read_to_string(&path).unwrap();
        let target = merged.find("[target.x86_64-pc-windows-msvc]").unwrap();
        let flags = merged.find("rustflags = [\"-C\"").unwrap();
        let net = merged.find("[net]").unwrap();
        assert!(target < flags && flags < net, "{merged}");
        let _ = fs::remove_dir_all(&root);
    }
}

#[test]
fn init_reports_the_line_of_an_unterminated_rustflags_array() {
    assert_init_refuses_config(
        "init-cargo-config-unterminated",
        "[target.x86_64-pc-windows-msvc]\nrustflags = [\n    \"-C\"\n",
        ".cargo/config.toml:2:",
    );
}

#[test]
fn init_dry_run_leaves_existing_cargo_config_untouched() {
    let root = rune_project("init-cargo-config-dry");
    fs::create_dir_all(root.join(".cargo")).unwrap();
    let path = root.join(".cargo/config.toml");
    fs::write(&path, "[alias]\npkg = \"keep\"\n").unwrap();
    let before = fs::read_to_string(&path).unwrap();
    let report = init_report(&root, &["--dry-run".into()]).unwrap();
    assert!(
        report.contains("would update .cargo/config.toml"),
        "{report}"
    );
    assert!(!root.join("rune.toml").exists());
    assert_eq!(fs::read_to_string(&path).unwrap(), before);
    let _ = fs::remove_dir_all(&root);
}

fn assert_init_refuses_config(name: &str, original: &str, expected: &str) {
    let root = rune_project(name);
    fs::create_dir_all(root.join(".cargo")).unwrap();
    let path = root.join(".cargo/config.toml");
    fs::write(&path, original).unwrap();
    let err = init_report(&root, &[]).unwrap_err();
    assert!(err.contains(expected), "{err}");
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn init_refuses_to_rewrite_a_string_rustflags_value() {
    assert_init_refuses_config(
        "init-cargo-config-string",
        "[target.x86_64-pc-windows-msvc]\nrustflags = \"-C target-feature=+sse2\"\n",
        "must be an array of strings",
    );
}

#[test]
fn init_refuses_a_commented_rustflags_array_instead_of_reflowing_it() {
    assert_init_refuses_config(
        "init-cargo-config-comments",
        "[target.x86_64-pc-windows-msvc]\nrustflags = [\n    \"-C\", # keep\n]\n",
        "containing comments",
    );
}

fn collect_files(dir: &Path, base: &Path, out: &mut Vec<String>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_files(&path, base, out);
        } else {
            out.push(
                path.strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            );
        }
    }
}

#[test]
fn init_dry_run_writes_nothing_and_rejects_unknown_flags() {
    let root = rune_project("init-dry");
    init(&root, &["--dry-run".into()]).unwrap();
    assert!(!root.join("rune.toml").exists());
    assert!(!root.join("packaging").exists());

    let plain = test_project("init-plain");
    let before = fs::read_to_string(plain.join("Cargo.toml")).unwrap();
    assert!(init(&plain, &["--nope".into()]).is_err());
    assert_eq!(
        before,
        fs::read_to_string(plain.join("Cargo.toml")).unwrap()
    );
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&plain);
}

#[test]
fn init_adds_rune_dependencies_to_a_plain_crate() {
    let root = test_project("init-plain-adds");
    let before = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let report = init_report(&root, &[]).unwrap();
    let cargo = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert!(cargo.starts_with(&before), "{cargo}");
    assert!(cargo.contains("[dependencies]"), "{cargo}");
    for name in ["rune", "rune-kit"] {
        assert!(
            cargo.contains(&format!(
                "{name} = {{ git = \"https://github.com/anomalyco/rune\", rev = \"{DEFAULT_RUNE_REV}\" }}"
            )),
            "{cargo}"
        );
    }
    assert!(report.contains("added rune and rune-kit"), "{report}");
    // The packaging metadata was generated from the same plain crate.
    assert!(load_config(&root).is_ok());
    // A rerun is a no-op: the file stays byte-identical.
    init(&root, &[]).unwrap();
    assert_eq!(cargo, fs::read_to_string(root.join("Cargo.toml")).unwrap());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn init_appends_dependencies_inside_an_existing_dependencies_table() {
    let root = test_project("init-plain-table");
    let original = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n\
                    [dependencies]\n# keep this comment\nserde = \"1\"\n\n\
                    [profile.release]\nlto = true\n";
    fs::write(root.join("Cargo.toml"), original).unwrap();
    init(&root, &[]).unwrap();
    let cargo = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let deps = cargo
        .split("[profile.release]")
        .next()
        .expect("the profile table is still present");
    assert!(deps.contains("# keep this comment"), "{cargo}");
    assert!(deps.contains("serde = \"1\""), "{cargo}");
    assert!(deps.contains("rune = { git ="), "{cargo}");
    assert!(deps.contains("rune-kit = { git ="), "{cargo}");
    assert!(
        cargo.ends_with("[profile.release]\nlto = true\n"),
        "{cargo}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn init_dry_run_lists_dependencies_without_writing_them() {
    let root = test_project("init-plain-dry");
    let before = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let report = init_report(&root, &["--dry-run".into()]).unwrap();
    assert_eq!(before, fs::read_to_string(root.join("Cargo.toml")).unwrap());
    assert!(report.contains("would add rune and rune-kit"), "{report}");
    assert!(!root.join("rune.toml").exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn init_reuses_an_existing_rune_rev_and_refuses_a_second_one() {
    let root = test_project("init-plain-rev");
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n\
         [target.'cfg(windows)'.dependencies]\n\
         rune-update = { git = \"https://github.com/anomalyco/rune\", rev = \"abc1234\" }\n",
    )
    .unwrap();
    init(&root, &[]).unwrap();
    let cargo = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    for name in ["rune", "rune-kit"] {
        assert!(
            cargo.contains(&format!(
                "{name} = {{ git = \"https://github.com/anomalyco/rune\", rev = \"abc1234\" }}"
            )),
            "{cargo}"
        );
    }

    let conflict = test_project("init-plain-rev-conflict");
    fs::write(
        conflict.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n\
         [dependencies]\nother = \"1\"\n\n\
         [target.'cfg(windows)'.dependencies]\n\
         rune-update = { git = \"https://github.com/anomalyco/rune\", rev = \"abc1234\" }\n",
    )
    .unwrap();
    let before = fs::read_to_string(conflict.join("Cargo.toml")).unwrap();
    let err = init(&conflict, &["--rune-rev".into(), "deadbeef".into()]).unwrap_err();
    assert!(err.contains("already pins Rune rev `abc1234`"), "{err}");
    assert_eq!(
        before,
        fs::read_to_string(conflict.join("Cargo.toml")).unwrap()
    );
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&conflict);
}

#[test]
fn init_rune_rev_override_accepts_the_equals_form_and_rejects_bad_names() {
    let root = test_project("init-plain-rev-override");
    init(&root, &["--rune-rev=abc1234".into()]).unwrap();
    let cargo = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert_eq!(cargo.matches("rev = \"abc1234\"").count(), 2, "{cargo}");

    let bad = test_project("init-plain-rev-bad");
    let before = fs::read_to_string(bad.join("Cargo.toml")).unwrap();
    assert!(init(&bad, &["--rune-rev".into(), "not a rev".into()]).is_err());
    assert_eq!(before, fs::read_to_string(bad.join("Cargo.toml")).unwrap());
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&bad);
}

#[test]
fn init_reports_a_rune_rev_it_cannot_apply() {
    let root = rune_project("init-rev-ignored");
    let before = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let report = init_report(&root, &["--rune-rev".into(), "deadbeef".into()]).unwrap();
    assert!(report.contains("--rune-rev ignored"), "{report}");
    assert_eq!(before, fs::read_to_string(root.join("Cargo.toml")).unwrap());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn init_keeps_a_multiline_array_inside_dependencies() {
    let root = test_project("init-plain-array");
    let value = "foo = { git = \"https://example.com/foo\", rev = \"v1\", features = [\n    [\"a\"],\n] }\n";
    fs::write(
        root.join("Cargo.toml"),
        format!("[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[dependencies]\n{value}"),
    )
    .unwrap();
    init(&root, &[]).unwrap();
    let cargo = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    // The array value stays byte-identical; the new keys land after it, not inside it.
    assert!(cargo.contains(value), "{cargo}");
    let after_value = cargo.split(value).nth(1).expect("value kept intact");
    assert!(after_value.contains("rune = { git ="), "{cargo}");
    assert!(after_value.contains("rune-kit = { git ="), "{cargo}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn init_does_not_duplicate_a_dotted_rune_dependency() {
    let root = test_project("init-plain-dotted");
    let original = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n\
                    [dependencies]\nrune.git = \"https://github.com/anomalyco/rune\"\n";
    fs::write(root.join("Cargo.toml"), original).unwrap();
    init(&root, &[]).unwrap();
    assert_eq!(
        original,
        fs::read_to_string(root.join("Cargo.toml")).unwrap()
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn init_does_not_reuse_a_rev_from_an_unrelated_dependency() {
    let root = test_project("init-plain-unrelated-rev");
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n\
         [package.metadata]\nhomepage = \"https://github.com/anomalyco/rune\"\n\n\
         [dependencies]\nutil = { git = \"https://example.com/util\", rev = \"v9.9\" }\n",
    )
    .unwrap();
    init(&root, &[]).unwrap();
    let cargo = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert_eq!(
        cargo
            .matches(&format!("rev = \"{DEFAULT_RUNE_REV}\""))
            .count(),
        2,
        "{cargo}"
    );
    assert!(
        !cargo.contains("anomalyco/rune\", rev = \"v9.9\""),
        "{cargo}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn latest_commit_reads_head_from_a_local_repository() {
    let root = test_project("latest-commit");
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(&root)
            .output()
            .expect("git is required for this test");
        assert!(
            out.status.success(),
            "git {args:?} failed in {}: {}",
            root.display(),
            String::from_utf8_lossy(&out.stderr)
        );
        out
    };
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    let commit = git(&[
        "-c",
        "user.name=test",
        "-c",
        "user.email=test@example.com",
        "commit",
        "-q",
        "-m",
        "one",
    ]);
    assert!(commit.stdout.is_empty(), "commit printed unexpected output");
    let head = git(&["rev-parse", "HEAD"]);
    let head = String::from_utf8(head.stdout).unwrap().trim().to_owned();
    assert_eq!(
        latest_commit(root.to_str().unwrap()).as_deref(),
        Some(head.as_str())
    );
    assert_eq!(latest_commit("/no/such/rune/repo"), None);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn init_reuses_a_multiline_inline_pin() {
    let root = test_project("init-plain-multiline-pin");
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n\
         [target.'cfg(windows)'.dependencies]\n\
         rune-update = {\n    git = \"https://github.com/anomalyco/rune\",\n    rev = \"abc1234\",\n}\n",
    )
    .unwrap();
    init(&root, &[]).unwrap();
    let cargo = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert_eq!(cargo.matches("rev = \"abc1234\"").count(), 3, "{cargo}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn init_handles_a_non_ascii_rev_without_panicking() {
    let root = test_project("init-plain-unicode-rev");
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n\
         [target.'cfg(windows)'.dependencies]\n\
         rune-update = { git = \"https://github.com/anomalyco/rune\", rev = \"aaaaaaaaaaa\u{e9}\" }\n",
    )
    .unwrap();
    // Shortening the rev for the report must not slice a UTF-8 char in half.
    let report = init_report(&root, &[]).expect("a non-ASCII rev is still a valid TOML string");
    assert!(report.contains("added rune and rune-kit"), "{report}");
    let cargo = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert_eq!(
        cargo.matches("rev = \"aaaaaaaaaaa\u{e9}\"").count(),
        3,
        "{cargo}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn init_preserves_crlf_line_endings() {
    let root = test_project("init-plain-crlf");
    fs::write(
        root.join("Cargo.toml"),
        "[package]\r\nname = \"demo\"\r\nversion = \"0.1.0\"\r\n\r\n[dependencies]\r\nserde = \"1\"\r\n",
    )
    .unwrap();
    init(&root, &[]).unwrap();
    let cargo = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert_eq!(
        cargo.matches("\r\n").count(),
        cargo.matches('\n').count(),
        "line endings were normalized: {cargo:?}"
    );
    assert!(
        cargo.contains("serde = \"1\"\r\nrune = { git ="),
        "{cargo:?}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn init_rejects_an_invalid_rune_rev_before_touching_anything() {
    let root = rune_project("init-rev-invalid");
    let before = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let err = init(&root, &["--rune-rev".into(), "bad rev".into()]).unwrap_err();
    assert!(err.contains("--rune-rev"), "{err}");
    assert_eq!(before, fs::read_to_string(root.join("Cargo.toml")).unwrap());
    assert!(!root.join("rune.toml").exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn rev_in_is_scoped_to_the_rune_dependency_value() {
    let inline =
        "[dependencies]\nrune = { git = \"https://github.com/anomalyco/rune\", rev = \"abc\" }\n";
    assert_eq!(rev_in(inline).as_deref(), Some("abc"));
    let table = "[dependencies.rune]\ngit = \"https://github.com/anomalyco/rune\"\nrev = \"abc\"\n";
    assert_eq!(rev_in(table).as_deref(), Some("abc"));
    let unrelated = "[dependencies]\nutil = { git = \"https://example.com\", rev = \"v9.9\" }\n";
    assert_eq!(rev_in(unrelated), None);
    let fork = "[dependencies]\nrune = { git = \"https://github.com/anomalyco/rune-fork\", rev = \"x\" }\n";
    assert_eq!(rev_in(fork), None);
    let comment =
        "[dependencies]\nrune = { git = \"https://github.com/anomalyco/rune\" } # rev = \"nope\"\n";
    assert_eq!(rev_in(comment), None);
    let metadata = "[package.metadata]\nhomepage = \"https://github.com/anomalyco/rune\"\n\
                    [dependencies]\nutil = { rev = \"x\" }\n";
    assert_eq!(rev_in(metadata), None);
}

#[test]
fn rev_in_ignores_a_commented_rev_inside_a_dependency_table() {
    let table = "[target.'cfg(windows)'.dependencies.rune-update]\n\
                 git = \"https://github.com/anomalyco/rune\"\n\
                 # rev = \"nope\"\n\
                 rev = \"abc1234\"\n";
    assert_eq!(rev_in(table).as_deref(), Some("abc1234"));
}

#[test]
fn rev_in_accepts_fields_in_any_order_and_without_spaces() {
    let rev_first = "[dependencies]\n\
                     rune-update = { rev = \"abc1234\", git = \"https://github.com/anomalyco/rune\" }\n";
    assert_eq!(rev_in(rev_first).as_deref(), Some("abc1234"));
    let tight = "[dependencies]\nrune = {git=\"https://github.com/anomalyco/rune\",rev=\"abc\"}\n";
    assert_eq!(rev_in(tight).as_deref(), Some("abc"));
    let single = "[dependencies]\n\
                  rune = { git = 'https://github.com/anomalyco/rune', rev = 'abc' }\n";
    assert_eq!(rev_in(single).as_deref(), Some("abc"));
    let dotted = "[package]\nname = \"demo\"\n\n\
                  dependencies.rune = { git = \"https://github.com/anomalyco/rune\", rev = \"abc\" }\n";
    assert_eq!(rev_in(dotted).as_deref(), Some("abc"));
}

#[test]
fn rev_in_rejects_a_rune_url_that_is_not_the_git_field() {
    let package = "[dependencies]\nrune = { package = \"anomalyco/rune\", rev = \"abc\" }\n";
    assert_eq!(rev_in(package), None);
    let path = "[dependencies]\nrune = { path = \"/src/anomalyco/rune\", rev = \"abc\" }\n";
    assert_eq!(rev_in(path), None);
}

#[test]
fn init_leaves_a_root_dotted_rune_dependency_untouched() {
    let root = test_project("init-plain-dotted-root");
    let original = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n\
                    dependencies.rune = { git = \"https://github.com/anomalyco/rune\", rev = \"abc\" }\n";
    fs::write(root.join("Cargo.toml"), original).unwrap();
    init(&root, &[]).unwrap();
    assert_eq!(
        original,
        fs::read_to_string(root.join("Cargo.toml")).unwrap()
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn table_header_rejects_array_continuations() {
    assert_eq!(
        table_header("[dependencies] # note").as_deref(),
        Some("dependencies")
    );
    assert_eq!(table_header("[[bin]]").as_deref(), Some("bin"));
    assert_eq!(table_header("[\"a\"],"), None);
    assert_eq!(table_header("  ] }"), None);
}

#[test]
fn default_rune_rev_matches_the_repository_pin() {
    // The published crate stands alone; inside this repository the constant must equal
    // the rev pinned by the app's Cargo.toml, so Rune keeps a single version source.
    let Ok(cargo) =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml"))
    else {
        return;
    };
    let revs: Vec<&str> = cargo
        .lines()
        .filter(|line| line.contains("anomalyco/rune"))
        .filter_map(|line| line.split("rev = \"").nth(1))
        .filter_map(|value| value.split('"').next())
        .collect();
    assert_eq!(revs.len(), 3, "rune/rune-kit/rune-update pins: {cargo}");
    assert!(
        revs.iter().all(|rev| *rev == DEFAULT_RUNE_REV),
        "{revs:?} vs {DEFAULT_RUNE_REV}"
    );
}

#[test]
fn rust_toolchain_matches_the_repository_pin() {
    // Rune's workspace only resolves as a git dependency on Cargo 1.99 and newer; a
    // fresh app must pin the same channel the repository is built with instead of
    // inheriting the machine's default toolchain.
    fn channel(text: &str) -> Option<&str> {
        text.lines()
            .find_map(|line| line.strip_prefix("channel = \""))
            .and_then(|rest| rest.split('"').next())
    }
    let Ok(repo) =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rust-toolchain.toml"))
    else {
        return;
    };
    let expected = channel(&repo).expect("repository rust-toolchain.toml has a channel");
    assert_eq!(channel(RUST_TOOLCHAIN), Some(expected), "{RUST_TOOLCHAIN}");
}

#[test]
fn ico_encodes_large_dimensions_as_zero() {
    let out = ico(&[(256, vec![1, 2, 3])]);
    assert_eq!(u16::from_le_bytes([out[4], out[5]]), 1);
    // ICONDIRENTRY width/height are bytes; 256 is the conventional zero.
    assert_eq!(&out[6..8], &[0, 0]);
    let small = ico(&[(32, vec![1, 2, 3])]);
    assert_eq!(&small[6..8], &[32, 32]);
}

#[test]
fn default_icons_are_embedded_and_valid() {
    for size in [16, 24, 32, 48, 64, 72, 96, 128, 144, 192, 256, 512, 1024] {
        let image = default_icon(size);
        assert_eq!(&image[..8], b"\x89PNG\r\n\x1a\n", "{size}px signature");
        assert_eq!(&image[12..16], b"IHDR", "{size}px header");
        assert_eq!(
            u32::from_be_bytes(image[16..20].try_into().unwrap()),
            size,
            "{size}px width"
        );
        assert_eq!(
            u32::from_be_bytes(image[20..24].try_into().unwrap()),
            size,
            "{size}px height"
        );
        assert_eq!(image[24], 8, "{size}px bit depth");
        assert_eq!(image[25], 6, "{size}px RGBA color type");
        assert!(image.windows(4).any(|w| w == b"IEND"), "{size}px trailer");
    }

    let root = rune_project("icons");
    init(&root, &[]).unwrap();
    let icns = fs::read(root.join("packaging/macos/AppIcon.icns")).unwrap();
    assert_eq!(&icns[..4], b"icns");
    assert_eq!(
        u32::from_be_bytes(icns[4..8].try_into().unwrap()) as usize,
        icns.len()
    );
    let ico = fs::read(root.join("packaging/windows/demo-app.ico")).unwrap();
    assert_eq!(&ico[..4], &[0, 0, 1, 0]);
    assert_eq!(u16::from_le_bytes(ico[4..6].try_into().unwrap()), 7);
    let _ = fs::remove_dir_all(&root);

    assert!(is_rune_app(
        "dependencies = 1\n[dependencies]\nrune = { workspace = true }\n"
    ));
    assert!(is_rune_app(
        "[target.'cfg(unix)'.dependencies]\nrune = \"1\"\n"
    ));
    assert!(!is_rune_app("[dependencies]\nander = \"1\"\n"));
    assert!(!is_rune_app("[package]\nname = \"x\"\n"));
    assert_eq!(
        first_bin_name("name = \"wrong\"\n[[bin]]\nname = \"right\"\n"),
        Some("right".into())
    );
    assert_eq!(
        first_bin_name("name = \"wrong\"\n[package]\nname = \"pkg\"\n"),
        None
    );
    assert_eq!(
        first_bin_name("[[bin]] # main\nname = \"right\"\n"),
        Some("right".into())
    );
    // Replacement values are inserted verbatim, never expanded as later placeholders.
    assert_eq!(render("{0}{1}", &["{1}", "x"]), "{1}x");
    assert_eq!(display_name("demo_app"), "Demo App");
    assert_eq!(display_name(""), "");
    assert_eq!(derived_id("My App"), "dev.myapp.app");
    assert_eq!(derived_id("demo_app"), "dev.demoapp.app");
    assert_eq!(derived_id("3d"), "dev.app3d.app");
    assert_eq!(slug("a/b c"), "a_b_c");
    assert_eq!(swift_ident("9-lives"), "_9_lives");
    assert_eq!(toml_escape("a\"b\\c"), "a\\\"b\\\\c");
    assert_eq!(xml_escape("a&<>\""), "a&amp;&lt;&gt;&quot;");
    assert_eq!(json_escape("a\"b\n"), "a\\\"b\\n");
}

fn rune_project(tag: &str) -> PathBuf {
    let root = test_project(tag);
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo_app\"\nversion = \"1.2.3\"\n\n\
         [lib]\nname = \"demo_core\"\n\n\
         [[bin]]\nname = \"demo-app\"\n\n\
         [dependencies]\nrune = { path = \"../rune\" }\n",
    )
    .unwrap();
    root
}

#[test]
fn version_sync_skips_missing_platform_manifests() {
    let root = test_project("version-missing");
    let changed = sync_version(&root, "0.2.0").expect("Cargo.toml alone must be enough");
    assert_eq!(changed, ["Cargo.toml"]);
    let cargo = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert!(cargo.contains("version = \"0.2.0\""), "{cargo}");
    assert!(!root.join("packaging/ios/Info.plist").exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn mac_flags_accept_the_equals_form() {
    assert!(has_flag(&["--build-version=42".into()], "--build-version"));
    assert!(has_flag(&["--format".into(), "dmg".into()], "--format"));
    assert!(!has_flag(&["--formatting".into()], "--format"));
}

#[test]
fn android_sources_are_forwarded_in_config_order() {
    assert_eq!(
        android_args(
            &["--release".into(), "--dry-run".into()],
            &["android/src".into(), "shared/kotlin".into()],
            &[],
            Profile::Release,
        ),
        [
            "android",
            "build",
            "--release",
            "--source",
            "android/src",
            "--source",
            "shared/kotlin",
            "--dry-run",
        ]
    );
}

#[test]
fn rune_pkg_android_sources_parse_and_are_validated() {
    assert!(validate_rune_pkg("[rune-pkg.android]\nsources = [\"android/src\"]\n").is_ok());
    assert!(validate_rune_pkg("[rune-pkg.android]\nsource = \"android/src\"\n").is_err());
    assert!(
        validate_rune_pkg("[rune-pkg.android]\nstrip = \"symbols\"\ncompress_native_libs = true\n")
            .is_ok()
    );
    assert!(validate_rune_pkg("[rune-pkg.android]\nstrip = \"all\"\n").is_err());
    assert!(validate_rune_pkg("[rune-pkg.android]\ncompress_native_libs = \"yes\"\n").is_err());
    assert_eq!(
        table_bool(
            "[rune-pkg.android]\ncompress_native_libs = true # size\n",
            "rune-pkg.android",
            "compress_native_libs"
        ),
        Ok(Some(true))
    );
    assert_eq!(
        table_bool(
            "[rune-pkg.android]\nsources = []\n",
            "rune-pkg.android",
            "compress_native_libs"
        ),
        Ok(None)
    );
    let text = "[rune-pkg.android]\nsources = [\n    \"android/src\",\n    \"shared/kotlin\",\n]\n";
    assert_eq!(
        table_array(text, "rune-pkg.android", "sources"),
        Some(vec!["android/src".into(), "shared/kotlin".into()])
    );
}

#[test]
fn golden_byte_compare_fails_on_one_changed_byte_and_bless_rewrites() {
    let root = test_project("golden");
    let png = root.join("snap.png");
    let golden = root.join("packaging/golden/home.png");
    fs::write(&png, b"png-one\x00").unwrap();

    let missing = check_golden("home", &png, &golden, false).unwrap_err();
    assert!(missing.contains("--bless"), "{missing}");

    check_golden("home", &png, &golden, true).unwrap();
    assert_eq!(fs::read(&golden).unwrap(), b"png-one\x00");
    check_golden("home", &png, &golden, false).unwrap();

    fs::write(&png, b"png-two\x00").unwrap();
    let differs = check_golden("home", &png, &golden, false).unwrap_err();
    assert!(differs.contains("differs"), "{differs}");

    check_golden("home", &png, &golden, true).unwrap();
    check_golden("home", &png, &golden, false).unwrap();
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn rune_pkg_verify_accepts_golden_directory() {
    assert!(validate_rune_pkg("[rune-pkg.verify]\ngolden = \"packaging/golden\"\n").is_ok());
    assert!(validate_rune_pkg("[rune-pkg.verify]\ngoldens = \"x\"\n").is_err());
}

#[test]
fn features_are_split_from_platform_flags_and_keep_their_spelling() {
    let args = [
        "--dry-run".to_string(),
        "--features".to_string(),
        "web-video".to_string(),
        "-F".to_string(),
        "media,audio".to_string(),
        "--no-default-features".to_string(),
    ];
    let (rest, features) = split_features(&args).unwrap();
    assert_eq!(rest, ["--dry-run"]);
    assert_eq!(
        features,
        [
            "--features",
            "web-video",
            "-F",
            "media,audio",
            "--no-default-features"
        ]
    );
    assert!(
        split_features(&["--features".to_string()])
            .unwrap_err()
            .contains("requires a value")
    );
    assert!(
        split_features(&["-F".to_string(), "--debug".to_string()])
            .unwrap_err()
            .contains("another flag")
    );
}

#[test]
fn verify_is_debug_only_and_names_its_flags() {
    let err = crate::verify_cmd(Path::new("."), &["--release".into()]).unwrap_err();
    assert!(err.contains("debug profile"), "{err}");
    let err = crate::verify_cmd(Path::new("."), &["--update".into()]).unwrap_err();
    assert!(err.contains("cargo rune-pkg verify --help"), "{err}");
}

// ---------------------------------------------------------------- CLI contract

#[test]
fn platform_flag_is_consumed_before_each_command_sees_it() {
    let args = vec![
        "--platform".to_string(),
        "mac,ios".to_string(),
        "--dry-run".into(),
        "--platform=web".into(),
    ];
    let (rest, names) = take_platform(&args).unwrap();
    assert_eq!(rest, ["--dry-run"]);
    assert_eq!(names, ["mac", "ios", "web"]);
    let err = take_platform(&["--platform".into()]).unwrap_err();
    assert!(err.contains("needs a value"), "{err}");
    let err = take_platform(&["--platform".into(), "--dmg".into()]).unwrap_err();
    assert!(err.contains("another flag"), "{err}");
    let err = take_platform(&["--platform=mac,,ios".into()]).unwrap_err();
    assert!(err.contains("non-empty"), "{err}");
}

#[test]
fn dmg_arch_follows_the_target_not_the_host() {
    assert_eq!(mac_arch(None).unwrap(), std::env::consts::ARCH);
    assert_eq!(mac_arch(Some("aarch64-apple-darwin")).unwrap(), "aarch64");
    assert_eq!(mac_arch(Some("x86_64-apple-darwin")).unwrap(), "x86_64");
    let err = mac_arch(Some("aarch64-unknown-linux-gnu")).unwrap_err();
    assert!(err.contains("not a macOS target"), "{err}");
}

#[test]
fn every_page_is_reachable_and_named_by_its_usage() {
    for page in crate::PAGES {
        let args: Vec<String> = page.path.split(' ').map(str::to_string).collect();
        let text = crate::help_for(&args);
        assert!(text.contains(page.usage), "page {}", page.path);
        assert!(
            !crate::help_for(&["help".to_string(), page.path.into()]).is_empty(),
            "help prefix keeps {}",
            page.path
        );
    }
    let overview = crate::help_for(&[]);
    for page in crate::PAGES {
        assert!(overview.contains(page.summary), "overview {}", page.path);
    }
    assert!(crate::help_for(&["help".into(), "dev".into()]).contains("--inspect"));
    assert!(crate::help_for(&["ios".into(), "run".into()]).contains("--device"));
}

#[test]
fn help_lists_matches_whole_flags() {
    let help = "Options:\n  -s, --serial <id>\n      --inspect-socket <addr>\n      --no-launch\n";
    assert!(help_lists(help, "--serial"));
    assert!(help_lists(help, "--inspect-socket"));
    assert!(help_lists(help, "--no-launch"));
    assert!(!help_lists(help, "--serial-number"));
    assert!(!help_lists(help, "--launch"));
    assert!(!help_lists(help, "--serialx"));
}

#[test]
fn headless_scene_argv_carries_both_artifacts() {
    let argv = headless_argv(
        Path::new("/app/target/debug/demo"),
        "home",
        "1120x736",
        "light",
        Path::new("/out/home-light.png"),
        Path::new("/out/home-light.json"),
        &["--settle".into(), "2".into()],
    );
    assert_eq!(
        argv,
        [
            "/app/target/debug/demo",
            "--snap",
            "/out/home-light.png",
            "--scene",
            "home",
            "--size",
            "1120x736",
            "--scale",
            "1",
            "--tree",
            "/out/home-light.json",
            "--theme",
            "light",
            "--settle",
            "2",
        ]
    );
    assert_eq!(headless_theme("auto").unwrap(), "auto");
    let err = headless_theme("sepia").unwrap_err();
    assert!(err.contains("sepia"), "{err}");
}

#[test]
fn scene_args_are_dpi_independent() {
    let argv = scene_args(
        Path::new("/bin"),
        "rent",
        "1120x736",
        Path::new("/tmp/rent.png"),
        &[],
    );
    assert_eq!(
        argv,
        [
            "/bin",
            "--snap",
            "/tmp/rent.png",
            "--scene",
            "rent",
            "--size",
            "1120x736",
            "--scale",
            "1",
        ]
    );
}

#[test]
fn headless_baseline_compare_reports_each_artifact() {
    let root = test_project("headless-compare");
    let base = root.join("baseline");
    let out = root.join("out");
    fs::create_dir_all(&base).unwrap();
    fs::create_dir_all(&out).unwrap();
    fs::write(base.join("a.png"), b"one").unwrap();
    fs::write(out.join("a.png"), b"one").unwrap();
    fs::write(base.join("b.json"), b"two").unwrap();
    fs::write(out.join("b.json"), b"three").unwrap();
    let rows = compare_artifacts(
        &base,
        &out,
        &["a.png".into(), "b.json".into(), "c.png".into()],
    );
    assert_eq!(rows[0], ("a.png".into(), "same".into()));
    assert_eq!(rows[1].0, "b.json");
    assert!(rows[1].1.starts_with("differs"), "{rows:?}");
    assert_eq!(rows[2], ("c.png".into(), "missing".into()));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn dev_sessions_round_trip_and_explain_failures() {
    let root = test_project("session");
    let mut session = Session::new("ios-SIM", "tcp://127.0.0.1:9229");
    session.device = "ABCD-1234".into();
    session.bundle_id = "dev.demo.app".into();
    session.rev = "abcdef123456".into();
    session.pid = 7;
    write_session(&root, "ios-SIM", &session).unwrap();
    let (key, read) = read_session(&root, None).unwrap();
    assert_eq!(key, "ios-SIM");
    assert_eq!(read.endpoint, "tcp://127.0.0.1:9229");
    assert_eq!(read.device, "ABCD-1234");
    assert_eq!(read.bundle_id, "dev.demo.app");
    assert_eq!(read.pid, 7);
    let err = read_session(&root, Some("missing")).unwrap_err();
    assert!(err.contains("ios-SIM"), "{err}");
    assert_eq!(session_key_sanitized("ios/SIM 1"), "ios-SIM-1");
    assert!(parse_session("schema=1\nendpoint=x\nfuture=ignored\n").is_ok());
    assert!(
        parse_session("endpoint=x\n")
            .unwrap_err()
            .contains("schema")
    );
    assert!(
        parse_session("schema=2\nendpoint=x\n")
            .unwrap_err()
            .contains("schema 2")
    );
    let _ = fs::remove_dir_all(&root);

    let empty = test_project("session-none");
    let err = read_session(&empty, None).unwrap_err();
    assert!(err.contains("no dev session"), "{err}");
    assert!(err.contains("--socket"), "{err}");
    let _ = fs::remove_dir_all(&empty);
}

#[test]
fn watch_reports_added_changed_and_removed_files() {
    let root = test_project("watch");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.rs"), "a").unwrap();
    let before = watch_stamps(&root).unwrap();
    fs::write(root.join("src/main.rs"), "ab").unwrap();
    fs::write(root.join("src/new.rs"), "b").unwrap();
    let after = watch_stamps(&root).unwrap();
    let changed = changed_files(&before, &after);
    assert_eq!(
        changed,
        vec![root.join("src/main.rs"), root.join("src/new.rs")]
    );

    fs::remove_file(root.join("src/new.rs")).unwrap();
    // target/ is build output, not source: editing it must not trigger a rebuild.
    fs::create_dir_all(root.join("target")).unwrap();
    fs::write(root.join("target/x"), "ignored").unwrap();
    let after = watch_stamps(&root).unwrap();
    let changed = changed_files(&after, &watch_stamps(&root).unwrap());
    assert!(changed.is_empty(), "{changed:?}");
    let later = {
        fs::remove_file(root.join("src/main.rs")).unwrap();
        watch_stamps(&root).unwrap()
    };
    let removed = changed_files(&after, &later);
    assert_eq!(removed, vec![root.join("src/main.rs")]);
    assert!(
        watch_stamps(&root)
            .unwrap()
            .iter()
            .all(|(path, ..)| !path.starts_with(root.join("target")))
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn dev_host_endpoint_is_per_project() {
    let root = test_project("dev-endpoint");
    fs::write(root.join("rune.toml"), "").unwrap();
    let cfg = load_config(&root).unwrap();
    let endpoint = host_endpoint(&root, &cfg);
    if cfg!(windows) {
        assert!(
            endpoint.to_string_lossy().starts_with(r"\\.\pipe\"),
            "{}",
            endpoint.display()
        );
    } else {
        assert_eq!(endpoint, root.join("target/dev/inspect.sock"));
    }
    assert_eq!(tcp_endpoint(9229), "tcp://127.0.0.1:9229");
    assert!(dev_dir(&root).ends_with("target/dev"));
    #[cfg(unix)]
    {
        let long = format!("/tmp/{}.sock", "a".repeat(120));
        let err = unix_socket_fits(Path::new(&long)).unwrap_err();
        assert!(err.contains("100-byte"), "{err}");
        assert!(unix_socket_fits(Path::new("/tmp/x.sock")).is_ok());
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn rune_pkg_dev_table_sets_the_local_defaults() {
    assert!(validate_rune_pkg("[rune-pkg.dev]\nsim = \"iPhone 14\"\n").is_ok());
    let err = validate_rune_pkg("[rune-pkg.dev]\nsimulator = \"x\"\n").unwrap_err();
    assert!(err.contains("simulator"), "{err}");
    let err = validate_rune_pkg("[rune-pkg.dev]\ninspect_port = 0\n").unwrap_err();
    assert!(err.contains("1..=65535"), "{err}");
    let err = validate_rune_pkg("[rune-pkg.device]\nsim = \"x\"\n").unwrap_err();
    assert!(err.contains("[rune-pkg.dev]"), "{err}");

    let root = test_project("dev-config");
    fs::write(
        root.join("rune.toml"),
        "[rune-pkg.dev]\navd = \"Pixel\"\ninspect_port = 9300\n",
    )
    .unwrap();
    let cfg = load_config(&root).unwrap();
    assert_eq!(cfg.dev.avd, "Pixel");
    assert_eq!(cfg.dev.inspect_port, 9300);
    assert_eq!(cfg.dev.sim, "");
    let _ = fs::remove_dir_all(&root);

    let plain = test_project("dev-defaults");
    let cfg = load_config(&plain).unwrap();
    assert_eq!(cfg.dev.inspect_port, DEFAULT_INSPECT_PORT);
    assert_eq!(cfg.bundle_id, "");
    let _ = fs::remove_dir_all(&plain);
}

#[test]
fn planned_icons_cover_every_platform_before_writing() {
    let root = test_project("icons-plan");
    let cfg = load_config(&root).unwrap();
    let paths = planned_icon_paths(&cfg);
    assert_eq!(paths.len(), 9);
    assert!(paths.contains(&PathBuf::from("packaging/macos/AppIcon.icns")));
    assert!(paths.contains(&PathBuf::from("assets/icon-256.png")));
    assert!(paths.contains(&PathBuf::from(
        "packaging/ios/AppIcon.appiconset/icon-1024.png"
    )));
    assert!(
        paths
            .iter()
            .any(|path| path.ends_with("mipmap-xxxhdpi/ic_launcher.png"))
    );
    assert!(
        paths
            .iter()
            .any(|path| path.to_string_lossy().ends_with(".ico"))
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn version_plan_names_only_changed_files_and_writes_cargo_last() {
    let root = test_project("version-plan");
    let (code, writes) = plan_version(&root, "0.1.0").unwrap();
    assert_eq!(code, 100);
    assert_eq!(pending_writes(&writes), Vec::<&str>::new());
    let (code, writes) = plan_version(&root, "2.3.4").unwrap();
    assert_eq!(code, 20304);
    assert_eq!(pending_writes(&writes), ["Cargo.toml"]);
    assert!(writes.last().unwrap().path.ends_with("Cargo.toml"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn simulator_selection_prefers_the_booted_device() {
    let text = "== Devices ==\n-- iOS 16.2 --\n    iPhone 14 (ABCD-1234) (Booted)\n\
                iPhone SE (EFGH-5678) (Shutdown)\n";
    let devices = parse_simctl_devices(text);
    assert_eq!(devices.len(), 2, "{devices:?}");
    assert!(devices[0].booted);
    assert_eq!(select_sim(&devices, "booted").unwrap().name, "iPhone 14");
    assert_eq!(select_sim(&devices, "").unwrap().udid, "ABCD-1234");
    assert_eq!(select_sim(&devices, "iPhone SE").unwrap().udid, "EFGH-5678");
    assert_eq!(select_sim(&devices, "EFGH").unwrap().name, "iPhone SE");
    let err = select_sim(&devices, "iPad").unwrap_err();
    assert!(err.contains("iPhone 14"), "{err}");
    let booted = devices[0].clone();
    let shutdown = vec![SimDevice {
        booted: false,
        ..booted
    }];
    let err = select_sim(&shutdown, "booted").unwrap_err();
    assert!(err.contains("no simulator is booted"), "{err}");
    assert_eq!(select_sim(&shutdown, "").unwrap().name, "iPhone 14");

    assert_eq!(sim_target("x86_64").unwrap(), "x86_64-apple-ios-sim");
    assert_eq!(sim_target("aarch64").unwrap(), "aarch64-apple-ios-sim");
    assert!(sim_target("riscv64").unwrap_err().contains("riscv64"));
    // rustc 1.100 dropped x86_64-apple-ios-sim; Intel hosts fall back to the device
    // triple that still builds against the simulator SDK.
    let modern = [
        "aarch64-apple-ios".to_string(),
        "aarch64-apple-ios-sim".into(),
        "x86_64-apple-ios".into(),
    ];
    assert_eq!(
        simulator_target("x86_64", &modern).unwrap(),
        "x86_64-apple-ios"
    );
    let legacy = ["x86_64-apple-ios-sim".to_string()];
    assert_eq!(
        simulator_target("x86_64", &legacy).unwrap(),
        "x86_64-apple-ios-sim"
    );
    assert_eq!(
        simulator_target("aarch64", &modern).unwrap(),
        "aarch64-apple-ios-sim"
    );
    let err = simulator_target("aarch64", &["x86_64-apple-ios".to_string()]).unwrap_err();
    assert!(
        err.contains("rustup target add aarch64-apple-ios-sim"),
        "{err}"
    );
    assert_eq!(launch_pid("dev.demo.app: 32209\n"), Some(32209));
    assert_eq!(launch_pid("no pid here"), None);
}

#[test]
fn ios_plist_carries_the_scene_delegate_and_escapes_names() {
    let root = test_project("ios-plist");
    fs::write(
        root.join("rune.toml"),
        "[bundle]\nid = \"dev.demo.app\"\nname = \"A & B\"\n\n[rune-pkg.ios]\nmin = \"15.0\"\n",
    )
    .unwrap();
    let cfg = load_config(&root).unwrap();
    assert_eq!(cfg.bundle_id, "dev.demo.app");
    let plist = info_plist(&cfg, "1.2.3", 102, true, true);
    assert!(
        plist.contains("<string>RuneIosSceneDelegate</string>"),
        "{plist}"
    );
    assert!(
        plist.contains("<key>UISceneDelegateClassName</key>"),
        "{plist}"
    );
    assert!(plist.contains("<string>A &amp; B</string>"), "{plist}");
    assert!(plist.contains("<string>dev.demo.app</string>"), "{plist}");
    assert!(plist.contains("<string>15.0</string>"), "{plist}");
    assert!(plist.contains("<string>arm64</string>"), "{plist}");
    assert!(plist.contains("CFBundleIcons"), "{plist}");
    let intel = info_plist(&cfg, "1.2.3", 102, false, false);
    assert!(!intel.contains("<string>arm64</string>"), "{intel}");
    assert!(!intel.contains("CFBundleIcons"), "{intel}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn adb_devices_serials_and_abis_are_parsed_conservatively() {
    let text = "List of devices attached\nemulator-5554\tdevice\nR58M\toffline\n\n";
    assert_eq!(parse_adb_devices(text), ["emulator-5554"]);
    assert_eq!(
        select_serial(&["emulator-5554".into()], None).unwrap(),
        "emulator-5554"
    );
    assert_eq!(
        select_serial(&["R58M".into()], Some("R58M")).unwrap(),
        "R58M"
    );
    let err = select_serial(&[], Some("R58M")).unwrap_err();
    assert!(err.contains("R58M") && err.contains("not online"), "{err}");
    assert!(should_boot(&[], None));
    assert!(
        !should_boot(&["emulator-5554".into()], None),
        "an online device wins"
    );
    assert!(
        !should_boot(&["a".into(), "b".into()], None),
        "ambiguity is not a boot"
    );
    assert!(
        !should_boot(&[], Some("R58M")),
        "a named device is not replaced"
    );
    let err = select_serial(&[], None).unwrap_err();
    assert!(err.contains("--avd"), "{err}");
    let err = select_serial(&["a".into(), "b".into()], None).unwrap_err();
    assert!(err.contains("multiple devices"), "{err}");
    assert_eq!(abi_from_getprop("arm64-v8a\n").unwrap(), "arm64-v8a");
    assert_eq!(abi_from_getprop("x86_64").unwrap(), "x86_64");
    let err = abi_from_getprop("mips").unwrap_err();
    assert!(err.contains("mips"), "{err}");
    assert_eq!(
        inspect_socket_name("dev.demo.app").unwrap(),
        "dev.demo.app.inspect"
    );
    assert!(inspect_socket_name("").unwrap_err().contains("[bundle] id"));
    let err = inspect_socket_name("dev demo").unwrap_err();
    assert!(err.contains("dev demo"), "{err}");
}

#[test]
fn android_run_forwards_glue_and_release_only() {
    let forwarded = ["--no-launch".to_string(), "--debug".to_string()];
    assert_eq!(
        android_argv(
            "run",
            &forwarded,
            &["android/src".into()],
            &[],
            Profile::Debug
        ),
        ["android", "run", "--source", "android/src", "--no-launch"]
    );
    assert_eq!(
        android_argv("run", &[], &[], &[], Profile::Release),
        ["android", "run", "--release"]
    );
}

#[test]
fn inspect_manifest_copy_is_debuggable() {
    let xml = "<manifest><application android:label=\"x\"><activity/></application></manifest>";
    let out = with_debuggable(xml).unwrap();
    assert!(
        out.contains("<application android:debuggable=\"true\" android:label=\"x\""),
        "{out}"
    );
    // Idempotent: a manifest that already opted in is left byte-identical.
    assert_eq!(with_debuggable(&out).unwrap(), out);
    let err = with_debuggable(
        "<manifest><application android:debuggable=\"false\"></application></manifest>",
    )
    .unwrap_err();
    assert!(err.contains("android:debuggable=\"false\""), "{err}");
    assert!(
        with_debuggable("<manifest></manifest>")
            .unwrap_err()
            .contains("<application>")
    );
}

#[test]
fn android_unix_socket_listing_matches_the_abstract_name() {
    let listing = "0000: 00000002 00000000 00010000 0001 01 119346 @dev.ander.app.inspect\n";
    assert!(unix_socket_listening(listing, "dev.ander.app.inspect"));
    assert!(!unix_socket_listening(listing, "dev.ander.app"));
    assert!(!unix_socket_listening("", "dev.ander.app.inspect"));
}

#[test]
fn capture_flags_are_consumed_and_validated() {
    let args = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
    let (rest, capture) = take_capture(
        &args(&[
            "--device",
            "emulator-5554",
            "--screenshot",
            "out/frame.png",
            "--settle",
            "0.25",
            "--logs",
        ]),
        "android run",
    )
    .unwrap();
    assert_eq!(rest, ["--device", "emulator-5554", "--logs"]);
    let capture = capture.unwrap();
    assert_eq!(capture.path, PathBuf::from("out/frame.png"));
    assert_eq!(capture.settle, std::time::Duration::from_millis(250));

    let (rest, capture) = take_capture(&args(&["--screenshot=frame.png"]), "android run").unwrap();
    assert_eq!(rest, Vec::<String>::new());
    assert_eq!(
        capture.unwrap().settle,
        std::time::Duration::from_millis(1500)
    );

    let err = take_capture(&args(&["--screenshot"]), "android run").unwrap_err();
    assert!(err.contains("--screenshot requires a value"), "{err}");
    assert!(err.contains("android run"), "{err}");
    let err = take_capture(&args(&["--settle", "-1"]), "android run").unwrap_err();
    assert!(err.contains("non-negative"), "{err}");
    let err = take_capture(&args(&["--settle", "soon"]), "android run").unwrap_err();
    assert!(err.contains("seconds"), "{err}");
}

#[test]
fn bindgen_detection_reads_the_lock_file() {
    let root = std::env::temp_dir().join(format!("rune-pkg-bindgen-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    assert!(!project_uses_bindgen(&root));
    fs::write(
        root.join("Cargo.lock"),
        "[[package]]\nname = \"bindgen\"\nversion = \"0.70.0\"\n",
    )
    .unwrap();
    assert!(project_uses_bindgen(&root));
    fs::write(root.join("Cargo.lock"), "name = \"bindgen2\"\n").unwrap();
    assert!(!project_uses_bindgen(&root));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn windows_plan_links_the_res_only_into_the_bin() {
    use std::path::Path;
    let res = Path::new("/tmp/demo.res");
    let (program, args) = windows_build_plan(
        "release",
        "x86_64-pc-windows-msvc",
        &[],
        Some(("demo", res)),
    );
    assert_eq!(program, "cargo");
    assert_eq!(args[0], if cfg!(windows) { "rustc" } else { "xwin" });
    assert_eq!(args[1], "rustc", "with a .res, go through cargo rustc");
    assert!(
        args.windows(2).any(|w| w[0] == "--bin" && w[1] == "demo"),
        "rebuild only the final bin: {args:?}"
    );
    let dash = args.iter().position(|a| a == "--").expect("rustc args separator");
    assert_eq!(
        args[dash + 1..],
        ["-C", "link-arg=/tmp/demo.res"],
        "{args:?}"
    );
    // Without injection it is still a plain build: full dependency build, with no rustc args.
    let (_, plain) = windows_build_plan("release", "x86_64-pc-windows-msvc", &[], None);
    assert_eq!(plain[1], "build");
    assert!(!plain.iter().any(|a| a == "--"));
}

#[test]
fn resource_issue_requires_the_group_icon_named_one() {
    let manifest = b"<assembly/>";
    let frame = b"icon-16";
    let ico = ico_bytes(&[frame]);
    // Rename the group icon to 2: the exe does have an icon, but `set_app_icon_resource(1)`
    // cannot fetch it → treated as an issue.
    let pe = pe_with_rsrc(rsrc_section(&[(3, &[frame]), (24, &[manifest])]));
    assert_eq!(
        resource_issue(&pe, Some(manifest), Some(&ico)),
        Ok(Some(ResourceIssue::GroupIconIdNotOne)),
        "without RT_GROUP_ICON/1 bundling is not allowed: the window would fall back to the system default icon"
    );
    let pe = pe_with_rsrc(rsrc_section(&[
        (3, &[frame]),
        (14, &[b"group"]),
        (24, &[manifest]),
    ]));
    assert_eq!(resource_issue(&pe, Some(manifest), Some(&ico)), Ok(None));
}

fn dex(files: &[&str]) -> Vec<String> {
    files.iter().map(|file| (*file).to_owned()).collect()
}

#[test]
fn dex_entry_is_numbered_after_runes_own_classes_dex() {
    // Rune's d8/R8 produce `classes.dex`; injected dex files are numbered from 2 onward in
    // configuration order.
    let root =
        std::env::temp_dir().join(format!("ander-rune-pkg-dex-number-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("api")).unwrap();
    for name in ["catvod-api.dex", "host-deps.dex"] {
        fs::write(root.join("api").join(name), b"dex\n035\0").unwrap();
    }
    let first = DexEntry::resolve(&root, 0, "api/catvod-api.dex").expect("file exists");
    let second = DexEntry::resolve(&root, 1, "api/host-deps.dex").expect("file exists");
    assert_eq!(first.entry, "classes2.dex");
    assert_eq!(second.entry, "classes3.dex", "numbered by configuration order, not filename");
    assert_eq!(
        first.source,
        root.join("api/catvod-api.dex"),
        "source paths are resolved against the project root"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn dex_plan_is_empty_when_nothing_is_configured() {
    // Project with no dex configured: plan is empty. `stage` does not even touch the disk
    // (no error if the root directory does not exist).
    assert!(DexPlan::stage(Path::new("/nonexistent"), &[]).is_ok());
}

#[test]
fn dex_entry_rejects_a_file_named_like_a_dex_slot() {
    let root = std::env::temp_dir().join(format!("ander-rune-pkg-dex-slot-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("x")).unwrap();
    fs::write(root.join("x/classes.dex"), b"dex\n035\0").unwrap();
    let error = DexEntry::resolve(&root, 0, "x/classes.dex").expect_err("name collision must error");
    assert!(
        error.contains("x/classes.dex"),
        "the error must name the file: {error}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn dex_plan_fails_before_the_build_when_a_file_is_missing() {
    let root =
        std::env::temp_dir().join(format!("ander-rune-pkg-dex-missing-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("api")).unwrap();
    fs::write(root.join("api/real.dex"), b"dex\n035\0").unwrap();
    let error = DexPlan::stage(&root, &dex(&["api/real.dex", "api/gone.dex"]))
        .expect_err("a missing file must error before the build");
    assert!(
        error.contains("api/gone.dex"),
        "the error must name the missing file: {error}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn dex_signing_args_follow_the_keystore_or_runes_debug_key() {
    // No keystore given: use Rune's generated debug keystore.
    let debug = Signing::Debug.args();
    assert!(debug.iter().any(|a| a == "androiddebugkey"), "{debug:?}");
    assert!(
        debug.iter().any(|a| a.ends_with("debug.keystore")),
        "{debug:?}"
    );
    assert!(debug.iter().any(|a| a == "pass:android"), "{debug:?}");

    // Keystore given: pass it through to apksigner as-is, no fallback to the debug key.
    let release = Signing::Release {
        keystore: "/keys/release.jks".to_owned(),
        store_pass: "s3cret".to_owned(),
        alias: "release".to_owned(),
        key_pass: Some("k3y".to_owned()),
    }
    .args();
    for expected in ["/keys/release.jks", "release", "pass:s3cret", "pass:k3y"] {
        assert!(
            release.iter().any(|a| a == expected),
            "missing {expected:?}: {release:?}"
        );
    }
    assert!(
        !release.iter().any(|a| a == "androiddebugkey"),
        "must not fall back to the debug key: {release:?}"
    );
}
