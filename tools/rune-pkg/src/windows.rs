//! Windows: cargo xwin builds, PE manifest validation, and artifact checks.

use std::fs;
use std::path::{Path, PathBuf};

use crate::prelude::*;

pub(crate) const WINDOWS_TRIPLE: &str = "x86_64-pc-windows-msvc";

/// An explicit `[rune-pkg.windows]` path wins; otherwise fall back to the conventional
/// directory named after the bin.
pub(crate) fn win_asset(root: &Path, configured: &str, bin: &str, ext: &str) -> PathBuf {
    if configured.is_empty() {
        root.join(format!("packaging/windows/{bin}.{ext}"))
    } else {
        root.join(configured)
    }
}

/// Windows: package the cross-compiled artifact directly when present, otherwise let rune build
/// it on the current host.
pub(crate) fn windows(root: &Path, args: &[String]) -> Result<(), String> {
    let cfg = load_config(root)?;
    let profile = profile_of(args)?.dir();
    let (args, out) = take_out(args)?;
    let layout = Layout::new(root, &cfg, Platform::Windows, out.as_deref(), profile);
    let dry_run = has_exact_flag(&args, "--dry-run");
    let triple = required_value(&args, "--target")?.unwrap_or(WINDOWS_TRIPLE);
    let exe = target_dir(root)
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
    // `--release` is bundle's default profile, which upstream doesn't accept as a flag; pass
    // everything else through unchanged.
    for arg in &args {
        if arg != "--release" {
            argv.push(arg.clone());
        }
    }
    argv.push("--out-dir".to_string());
    argv.push(layout.dir().to_string_lossy().into_owned());

    let explicit_bin = required_value(&args, "--bin-path")?;
    let bundled = explicit_bin
        .map(PathBuf::from)
        .or_else(|| exe.is_file().then(|| exe.clone()));
    // Fallback path: build in place once when the exe is missing (via cargo-xwin on
    // macOS/Linux); leave an existing exe untouched.
    let mut bundled = bundled;
    if bundled.is_none() && !dry_run {
        let (program, plan) = windows_build_plan(profile, triple);
        let borrow: Vec<&str> = plan.iter().map(String::as_str).collect();
        run(&program, &borrow, root).map_err(|why| {
            format!("{why} (cross-compiling requires `cargo install cargo-xwin --locked`)")
        })?;
        if !exe.is_file() {
            return Err(format!("still no {} after building", exe.display()));
        }
        bundled = Some(exe.clone());
    }
    if let Some(bin) = &bundled {
        // `--dry-run` only prints the plan: it doesn't read the 33 MB exe, nor fail when the
        // artifact is missing.
        if !dry_run {
            check_windows_bin(root, bin)?;
        }
        if explicit_bin.is_none() {
            argv.push("--bin-path".to_string());
            argv.push(bin.to_string_lossy().into_owned());
        }
    }
    // rune.toml's icon is a macOS .icns; the Windows package should carry a .ico.
    if !argv
        .iter()
        .any(|a| a == "--icon" || a.starts_with("--icon="))
    {
        let icon = win_asset(root, &cfg.windows.icon, &cfg.bin, "ico");
        if icon.is_file() {
            argv.push("--icon".to_string());
            argv.push(icon.to_string_lossy().into_owned());
        } else if !cfg.windows.icon.is_empty() {
            return Err(format!("missing Windows icon {}", icon.display()));
        }
    }
    rune(root, &argv, &[])?;
    if !dry_run {
        layout.record(&cfg)?;
    }
    Ok(())
}

/// Build command when the exe is missing: `cargo build` on a Windows host, `cargo xwin`
/// elsewhere.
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

/// Validate the exe before packaging: the resource tree must yield RT_MANIFEST/1, and its
/// contents must match the source manifest byte for byte. Without the language-level resource
/// tree (older `.rsrc` generators only wrote the type -> name -> data two levels), Windows
/// can't find the icons or the manifest; when the manifest doesn't take effect, the static
/// import of `TaskDialogIndirect` makes the process fail at load time (0xC0000139).
pub(crate) fn check_windows_bin(root: &Path, bin: &Path) -> Result<(), String> {
    let bytes = fs::read(bin).map_err(|err| format!("{}: {err}", bin.display()))?;
    let manifest = embedded_manifest(&bytes).ok_or_else(|| {
        format!(
            "no RT_MANIFEST/1 in {} (without a language-level resource tree, Windows can't find \
             the manifest or icons): rerun `cargo xwin build --release --target {WINDOWS_TRIPLE}`",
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
            "the manifest in {} differs from {manifest_path}: comctl32 v6 won't take effect, \
             rerun `cargo xwin build --release --target {WINDOWS_TRIPLE}`",
            bin.display()
        ));
    }
    Ok(())
}

/// Manifest payload inside a resource section data entry: only the standard
/// type -> name -> language -> data four-level tree. In a resource directory entry, the high
/// bit set to 1 points to a subdirectory; otherwise it points directly to data.
pub(crate) fn entry_is_dir(target: u32) -> bool {
    target & 0x8000_0000 != 0
}

pub(crate) fn embedded_manifest(bytes: &[u8]) -> Option<&[u8]> {
    let (sections, rsrc_rva) = pe_layout(bytes)?;
    let rsrc = rva_to_offset(&sections, rsrc_rva)?;
    let entry = |dir: usize, want: u32| -> Option<(usize, bool)> {
        let at = rsrc.checked_add(dir)?;
        // NumberOfIdEntries is the count of numeric-id entries (+12 is the count of named ones).
        let count = usize::from(read_u16(bytes, at.checked_add(14)?)?);
        (0..count).find_map(|i| {
            let rec = at.checked_add(16)?.checked_add(8usize.checked_mul(i)?)?;
            let id = read_u32(bytes, rec)?;
            if id != want {
                return None;
            }
            let target = read_u32(bytes, rec.checked_add(4)?)?;
            Some((
                usize::try_from(target & 0x7fff_ffff).ok()?,
                entry_is_dir(target),
            ))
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
    // The first entry of the language directory is the payload; if the language level is again
    // a directory, the tree is malformed.
    let languages = rsrc.checked_add(names)?;
    let count = read_u16(bytes, languages.checked_add(14)?)?;
    if count == 0 {
        return None;
    }
    let target = read_u32(bytes, languages.checked_add(20)?)?;
    if entry_is_dir(target) {
        return None;
    }
    let leaf = rsrc.checked_add(usize::try_from(target & 0x7fff_ffff).ok()?)?;
    let data_rva = read_u32(bytes, leaf)?;
    let size = usize::try_from(read_u32(bytes, leaf.checked_add(4)?)?).ok()?;
    let offset = rva_to_offset(&sections, data_rva)?;
    bytes.get(offset..offset.checked_add(size)?)
}

fn read_le<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    let end = at.checked_add(N)?;
    bytes.get(at..end)?.try_into().ok()
}

fn read_u16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(read_le(bytes, at)?))
}

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(read_le(bytes, at)?))
}

/// The two things needed to validate the manifest in a PE: the section table and the resource
/// directory RVA. (VirtualAddress, VirtualSize, PointerToRawData, SizeOfRawData)
pub(crate) type PeSection = (u32, u32, u32, u32);

/// The two things needed to validate the manifest in a PE: the section table and the resource
/// directory RVA.
pub(crate) fn pe_layout(bytes: &[u8]) -> Option<(Vec<PeSection>, u32)> {
    let lfanew =
        usize::try_from(u32::from_le_bytes(bytes.get(0x3c..0x40)?.try_into().ok()?)).ok()?;
    let header = bytes.get(lfanew..lfanew.checked_add(24)?)?;
    if &header[..4] != b"PE\0\0" {
        return None;
    }
    let count = usize::from(u16::from_le_bytes([header[6], header[7]]));
    let optional = lfanew.checked_add(24)?;
    let optional_size = usize::from(u16::from_le_bytes([header[20], header[21]]));
    let magic = read_u16(bytes, optional)?;
    let dirs = optional.checked_add(if magic == 0x20b { 112 } else { 96 })?;
    let rsrc_rva = read_u32(bytes, dirs.checked_add(16)?)?;
    let table = optional.checked_add(optional_size)?;
    let mut sections = Vec::with_capacity(count);
    for i in 0..count {
        let at = table.checked_add(40usize.checked_mul(i)?)?;
        let vsize = read_u32(bytes, at.checked_add(8)?)?;
        let va = read_u32(bytes, at.checked_add(12)?)?;
        let raw_size = read_u32(bytes, at.checked_add(16)?)?;
        let raw = read_u32(bytes, at.checked_add(20)?)?;
        sections.push((va, vsize, raw, raw_size));
    }
    Some((sections, rsrc_rva))
}

pub(crate) fn rva_to_offset(sections: &[PeSection], rva: u32) -> Option<usize> {
    sections.iter().find_map(|&(va, vsize, raw, raw_size)| {
        let delta = rva.checked_sub(va)?;
        (delta < vsize.max(raw_size))
            .then_some(delta)
            .and_then(|d| {
                usize::try_from(raw)
                    .ok()?
                    .checked_add(usize::try_from(d).ok()?)
            })
    })
}
