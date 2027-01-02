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
    let (args, features) = split_features(&args)?;
    let layout = Layout::new(root, &cfg, Platform::Windows, out.as_deref(), profile);
    let dry_run = has_exact_flag(&args, "--dry-run");
    let triple = required_value(&args, "--target")?.unwrap_or(WINDOWS_TRIPLE);
    let exe = target_dir(root)
        .join(triple)
        .join(profile)
        .join(format!("{}.exe", cfg.bin));

    // rustup target pre-check: a missing target errors before compilation (same as the
    // android per-ABI pre-checks).
    ensure_rustup_target(triple)?;

    let mut cmd = vec!["bundle".to_string()];
    if !args
        .iter()
        .any(|a| a == "--target" || a.starts_with("--target="))
    {
        cmd.push("--target".to_string());
        cmd.push(WINDOWS_TRIPLE.to_string());
    }
    if !args
        .iter()
        .any(|a| a == "--format" || a.starts_with("--format="))
    {
        cmd.push("--format".to_string());
        cmd.push("win-zip,win-setup".to_string());
    }
    // `--release` is bundle's default profile, which upstream doesn't accept as a flag; pass
    // everything else through unchanged.
    for arg in &args {
        if arg != "--release" {
            cmd.push(arg.clone());
        }
    }
    cmd.extend(features.iter().cloned());
    cmd.push("--out-dir".to_string());
    cmd.push(layout.dir().to_string_lossy().into_owned());

    let explicit_bin = required_value(&args, "--bin-path")?;
    let mut bundled = explicit_bin.map(PathBuf::from);

    // Always build: cargo decides freshness itself (changes to Cargo.toml/dependencies/build
    // scripts trigger recompilation; otherwise it is near-instant), and resources are
    // regenerated before every build, so a stale artifact ("exe exists but dependencies
    // changed") cannot happen.
    // An explicit `--bin-path` is an external artifact: no build, only resource validation.
    if explicit_bin.is_none() && !dry_run {
        let envs = windows_build_envs();
        let res = write_res(root, &cfg, triple, profile)?;
        let (program, plan) =
            windows_build_plan(profile, triple, &features, Some((&cfg.bin, &res)));
        run_env(&program, &plan, root, &envs).map_err(|why| {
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
            check_windows_bin(root, bin, &cfg)?;
        }
        if explicit_bin.is_none() {
            cmd.push("--bin-path".to_string());
            cmd.push(bin.to_string_lossy().into_owned());
        }
    }
    // rune.toml's icon is a macOS .icns; the Windows package should carry a .ico.
    if !cmd
        .iter()
        .any(|a| a == "--icon" || a.starts_with("--icon="))
    {
        let icon = win_asset(root, &cfg.windows.icon, &cfg.bin, "ico");
        if icon.is_file() {
            cmd.push("--icon".to_string());
            cmd.push(icon.to_string_lossy().into_owned());
        } else if !cfg.windows.icon.is_empty() {
            return Err(format!("missing Windows icon {}", icon.display()));
        }
    }
    rune(root, &cmd, &[])?;
    if !dry_run {
        layout.record(&cfg)?;
    }
    Ok(())
}

/// Build command when the exe is missing: `cargo build` on a Windows host, `cargo xwin`
/// elsewhere. `[rune-pkg] all` forwards `-F`/`--no-default-features` to every step, so the
/// prebuilt exe must carry the same features as the `rune bundle` invocation that consumes
/// it through `--bin-path`.
pub(crate) fn windows_build_plan(
    profile: &str,
    triple: &str,
    features: &[String],
    bin_res: Option<(&str, &Path)>,
) -> (String, Vec<String>) {
    // With a `.res`, use `cargo rustc --bin …`: the link args apply only to the final bin's
    // link, and unlike global RUSTFLAGS do not also get injected into cdylibs produced by
    // dependencies (rten etc.), which would duplicate the resources.
    let subcommand = if bin_res.is_some() { "rustc" } else { "build" };
    let mut args = Vec::new();
    if !cfg!(windows) {
        args.push("xwin".to_string());
    }
    args.push(subcommand.to_string());
    if profile == "release" {
        args.push("--release".to_string());
    }
    args.push("--target".to_string());
    args.push(triple.to_string());
    args.extend(features.iter().cloned());
    if let Some((bin, res)) = bin_res {
        args.push("--bin".to_string());
        args.push(bin.to_string());
        args.push("--".to_string());
        args.push("-C".to_string());
        args.push(format!("link-arg={}", res.display()));
    }
    ("cargo".into(), args)
}

/// Why the exe's embedded resources no longer match the packaging sources.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResourceIssue {
    MissingManifest,
    ManifestDiffers,
    MissingIcons,
    /// The icon group is not named 1: `set_app_icon_resource(1)` fails to load it and the
    /// window falls back to the default icon.
    GroupIconIdNotOne,
    IconsDiffer,
}

/// Compare the exe's embedded resources with the source bytes. `manifest` and `icon` are `None`
/// when the source file is absent, so an unconfigured asset never counts as stale. The manifest
/// is mandatory regardless: without a language-level resource tree Windows cannot load the
/// controls, and the static import of `TaskDialogIndirect` fails the process with 0xC0000139.
pub(crate) fn resource_issue(
    bytes: &[u8],
    manifest: Option<&[u8]>,
    icon: Option<&[u8]>,
) -> Result<Option<ResourceIssue>, String> {
    let Some(embedded) = embedded_manifest(bytes) else {
        return Ok(Some(ResourceIssue::MissingManifest));
    };
    if let Some(expected) = manifest
        && embedded != expected
    {
        return Ok(Some(ResourceIssue::ManifestDiffers));
    }
    let Some(icon) = icon else {
        return Ok(None);
    };
    let Some(found) = embedded_icon_payloads(bytes) else {
        return Ok(Some(ResourceIssue::MissingIcons));
    };
    // `set_app_icon_resource(1)` reads the icon group by ID 1: if the group is not named 1,
    // the window gets no icon.
    if !has_icon_group(bytes, 1) {
        return Ok(Some(ResourceIssue::GroupIconIdNotOne));
    }
    let expected = ico_payloads(icon)?;
    if found != expected {
        return Ok(Some(ResourceIssue::IconsDiffer));
    }
    Ok(None)
}

/// Read the exe and its packaging sources, then classify the mismatch. `None` means the exe
/// carries exactly the configured resources.
fn inspect_exe(root: &Path, bin: &Path, cfg: &Config) -> Result<Option<ResourceIssue>, String> {
    let bytes = fs::read(bin).map_err(|err| format!("{}: {err}", bin.display()))?;
    let manifest = win_asset(root, &cfg.windows.manifest, &cfg.bin, "manifest");
    let icon = win_asset(root, &cfg.windows.icon, &cfg.bin, "ico");
    let manifest = read_if_file(&manifest)?;
    let icon = read_if_file(&icon)?;
    resource_issue(&bytes, manifest.as_deref(), icon.as_deref())
}

fn read_if_file(path: &Path) -> Result<Option<Vec<u8>>, String> {
    if !path.is_file() {
        return Ok(None);
    }
    fs::read(path)
        .map(Some)
        .map_err(|err| format!("{}: {err}", path.display()))
}

/// The command that refreshes the exe on this host and profile, so the error is copy-pasteable.
fn rebuild_hint() -> String {
    "rerun `cargo rune-pkg windows` (it regenerates the .res and links it into the exe)".to_owned()
}

fn resource_error(
    issue: ResourceIssue,
    bin: &Path,
    manifest: &Path,
    icon: &Path,
    hint: &str,
) -> String {
    match issue {
        ResourceIssue::MissingManifest => format!(
            "no RT_MANIFEST/1 in {} (without a language-level resource tree, Windows can't find \
             the manifest or icons): {hint}",
            bin.display()
        ),
        ResourceIssue::ManifestDiffers => format!(
            "the manifest in {} differs from {}: comctl32 v6 won't take effect, {hint}",
            bin.display(),
            manifest.display()
        ),
        ResourceIssue::GroupIconIdNotOne => format!(
            "no RT_GROUP_ICON/1 in {} (apps load the title-bar icon with \
             set_app_icon_resource(1); another id shows the system default): {hint}",
            bin.display()
        ),
        ResourceIssue::MissingIcons => format!(
            "no RT_ICON group in {} (Explorer and the taskbar would fall back to a generic \
             icon): {hint}",
            bin.display()
        ),
        ResourceIssue::IconsDiffer => format!(
            "the icons in {} differ from {}: Explorer, the taskbar, and the installer would show \
             stale artwork, {hint}",
            bin.display(),
            icon.display()
        ),
    }
}

/// Validate the exe before packaging: the resource tree must yield `RT_MANIFEST/1` and an
/// `RT_ICON` set, and both must match the source files byte for byte. `profile` selects the
/// rebuild command named in the error.
fn check_windows_bin(root: &Path, bin: &Path, cfg: &Config) -> Result<(), String> {
    let Some(issue) = inspect_exe(root, bin, cfg)? else {
        return Ok(());
    };
    let manifest = win_asset(root, &cfg.windows.manifest, &cfg.bin, "manifest");
    let icon = win_asset(root, &cfg.windows.icon, &cfg.bin, "ico");
    Err(resource_error(
        issue,
        bin,
        &manifest,
        &icon,
        &rebuild_hint(),
    ))
}

/// Whether a resource directory entry points at a subdirectory (high bit of the target).
pub(crate) fn entry_is_dir(target: u32) -> bool {
    target & 0x8000_0000 != 0
}

/// Manifest payload inside a resource section data entry: only the standard
/// type -> name -> language -> data four-level tree.
pub(crate) fn embedded_manifest(bytes: &[u8]) -> Option<&[u8]> {
    let (sections, rsrc_rva) = pe_layout(bytes)?;
    let rsrc = rva_to_offset(&sections, rsrc_rva)?;
    let (types, is_dir) = resource_dir_entry(bytes, rsrc, 0, 24)?;
    if !is_dir {
        return None;
    }
    let (names, is_dir) = resource_dir_entry(bytes, rsrc, types, 1)?;
    if !is_dir {
        return None;
    }
    // The first numeric entry of the language directory is the payload; if the language level
    // is again a directory, the tree is malformed.
    let languages = rsrc.checked_add(names)?;
    let (first, count) = id_entries(bytes, languages)?;
    if count == 0 {
        return None;
    }
    let target = read_u32(bytes, first.checked_add(4)?)?;
    if entry_is_dir(target) {
        return None;
    }
    let leaf = rsrc.checked_add(usize::try_from(target & 0x7fff_ffff).ok()?)?;
    let data_rva = read_u32(bytes, leaf)?;
    let size = usize::try_from(read_u32(bytes, leaf.checked_add(4)?)?).ok()?;
    let offset = rva_to_offset(&sections, data_rva)?;
    bytes.get(offset..offset.checked_add(size)?)
}

/// First numeric-id entry of a resource directory and how many there are. The directory
/// header is 16 bytes, then `NumberOfNamedEntries` string-keyed entries (+16) before the
/// numeric ids (+12 counts the named ones); scanning from +16 would read those first.
fn id_entries(bytes: &[u8], at: usize) -> Option<(usize, usize)> {
    let named = usize::from(read_u16(bytes, at.checked_add(12)?)?);
    let count = usize::from(read_u16(bytes, at.checked_add(14)?)?);
    let first = at
        .checked_add(16)?
        .checked_add(8usize.checked_mul(named)?)?;
    Some((first, count))
}

/// One numeric-id entry of a resource directory: the offset relative to the resource section
/// and whether it points to a subdirectory (high bit of the target) or to a data entry.
fn resource_dir_entry(bytes: &[u8], rsrc: usize, dir: usize, want: u32) -> Option<(usize, bool)> {
    let at = rsrc.checked_add(dir)?;
    let (first, count) = id_entries(bytes, at)?;
    (0..count).find_map(|i| {
        let rec = first.checked_add(8usize.checked_mul(i)?)?;
        if read_u32(bytes, rec)? != want {
            return None;
        }
        let target = read_u32(bytes, rec.checked_add(4)?)?;
        Some((
            usize::try_from(target & 0x7fff_ffff).ok()?,
            entry_is_dir(target),
        ))
    })
}

/// Every `RT_ICON` payload in the resource tree, all names and languages included, sorted so it
/// can be compared with the `.ico` directory regardless of resource-id order.
pub(crate) fn embedded_icon_payloads(bytes: &[u8]) -> Option<Vec<&[u8]>> {
    let (sections, rsrc_rva) = pe_layout(bytes)?;
    let rsrc = rva_to_offset(&sections, rsrc_rva)?;
    let (types, is_dir) = resource_dir_entry(bytes, rsrc, 0, 3)?;
    if !is_dir {
        return None;
    }
    let type_dir = rsrc.checked_add(types)?;
    let (first, count) = id_entries(bytes, type_dir)?;
    let mut payloads = Vec::new();
    for i in 0..count {
        let rec = first.checked_add(8usize.checked_mul(i)?)?;
        collect_payloads(
            bytes,
            &sections,
            rsrc,
            read_u32(bytes, rec.checked_add(4)?)?,
            0,
            &mut payloads,
        )?;
    }
    payloads.sort_unstable();
    Some(payloads)
}

/// Whether the exe carries an `RT_GROUP_ICON` whose numeric name is `id` (1 is the id Rune apps
/// load for the title-bar/taskbar icon).
pub(crate) fn has_icon_group(bytes: &[u8], id: u32) -> bool {
    (|| {
        let (sections, rsrc_rva) = pe_layout(bytes)?;
        let rsrc = rva_to_offset(&sections, rsrc_rva)?;
        let (groups, is_dir) =
            resource_dir_entry(bytes, rsrc, 0, u32::from(crate::win_res::RT_GROUP_ICON))?;
        if !is_dir {
            return None;
        }
        resource_dir_entry(bytes, rsrc, groups, id).map(|_| true)
    })()
    .unwrap_or(false)
}

/// A real `.ico` has a handful of frames; this only bounds crafted resource trees.
const MAX_ICON_PAYLOADS: usize = 256;

/// Walk from a directory entry down to its data entries. A generator that omits the language
/// level points straight at the data entry; both shapes are accepted.
fn collect_payloads<'a>(
    bytes: &'a [u8],
    sections: &[PeSection],
    rsrc: usize,
    target: u32,
    depth: u8,
    out: &mut Vec<&'a [u8]>,
) -> Option<()> {
    // A malformed directory that points at itself must not recurse forever, and a crafted tree
    // must not make packaging walk millions of entries.
    if depth > 8 || out.len() >= MAX_ICON_PAYLOADS {
        return None;
    }
    if !entry_is_dir(target) {
        out.push(resource_payload(bytes, sections, rsrc, target)?);
        return Some(());
    }
    let dir = rsrc.checked_add(usize::try_from(target & 0x7fff_ffff).ok()?)?;
    let (first, count) = id_entries(bytes, dir)?;
    for i in 0..count {
        let rec = first.checked_add(8usize.checked_mul(i)?)?;
        collect_payloads(
            bytes,
            sections,
            rsrc,
            read_u32(bytes, rec.checked_add(4)?)?,
            depth + 1,
            out,
        )?;
    }
    Some(())
}

/// The payload behind a data entry: a pointer into the section that holds the bytes.
fn resource_payload<'a>(
    bytes: &'a [u8],
    sections: &[PeSection],
    rsrc: usize,
    target: u32,
) -> Option<&'a [u8]> {
    let leaf = rsrc.checked_add(usize::try_from(target & 0x7fff_ffff).ok()?)?;
    let data_rva = read_u32(bytes, leaf)?;
    let size = usize::try_from(read_u32(bytes, leaf.checked_add(4)?)?).ok()?;
    let offset = rva_to_offset(sections, data_rva)?;
    bytes.get(offset..offset.checked_add(size)?)
}

/// The image payloads of an `.ico` directory, sorted like `embedded_icon_payloads` so the two
/// sets can be compared byte for byte.
pub(crate) fn ico_payloads(bytes: &[u8]) -> Result<Vec<&[u8]>, String> {
    let count = usize::from(read_u16(bytes, 4).ok_or("truncated ICO directory")?);
    if count == 0 {
        return Err("no images in the ICO".into());
    }
    let mut payloads = Vec::with_capacity(count);
    for i in 0..count {
        let at = 6 + 16 * i;
        let truncated = || format!("ICO entry {i} of the directory is truncated");
        let size = usize::try_from(read_u32(bytes, at + 8).ok_or_else(truncated)?)
            .map_err(|_| format!("size of ICO image {i} exceeds usize"))?;
        let offset = usize::try_from(read_u32(bytes, at + 12).ok_or_else(truncated)?)
            .map_err(|_| format!("offset of ICO image {i} exceeds usize"))?;
        let end = offset
            .checked_add(size)
            .ok_or_else(|| format!("data of ICO image {i} is out of bounds"))?;
        payloads.push(
            bytes
                .get(offset..end)
                .ok_or_else(|| format!("data of ICO image {i} is out of bounds"))?,
        );
    }
    payloads.sort_unstable();
    Ok(payloads)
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
/// directory RVA. (`VirtualAddress`, `VirtualSize`, `PointerToRawData`, `SizeOfRawData`)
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

/// Windows build env (C toolchain only): injects `AR_x86_64_pc_windows_msvc` when `llvm-ar`
/// is absent; under macOS/Linux cross-compilation, the cc builds of C dependencies like ring
/// need it to archive COFF objects.
fn windows_build_envs() -> Vec<(&'static str, String)> {
    llvm_ar_to_export()
        .map(|ar| {
            vec![(
                "AR_x86_64_pc_windows_msvc",
                ar.to_string_lossy().into_owned(),
            )]
        })
        .unwrap_or_default()
}

/// Generate `<bin>.res` (manifest + optional ico) and return its path.
///
/// The `.res` is injected only as the final bin's `-C link-arg` (`cargo rustc --bin`), so the
/// exe carries `RT_GROUP_ICON`/`RT_MANIFEST` at link time, satisfying the `check_windows_bin`
/// byte comparison of `rune bundle`.
fn write_res(root: &Path, cfg: &Config, triple: &str, profile: &str) -> Result<PathBuf, String> {
    let manifest = win_asset(root, &cfg.windows.manifest, &cfg.bin, "manifest");
    let manifest = fs::read(&manifest).map_err(|err| format!("{}: {err}", manifest.display()))?;
    let icon_path = win_asset(root, &cfg.windows.icon, &cfg.bin, "ico");
    let icon = fs::read(&icon_path).ok();
    let res = crate::win_res::generate(&manifest, icon.as_deref())
        .map_err(|why| format!("generating {}.res: {why}", cfg.bin))?;
    let res_path = target_dir(root)
        .join(triple)
        .join(profile)
        .join(format!("{}.res", cfg.bin));
    if let Some(parent) = res_path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
    }
    fs::write(&res_path, &res).map_err(|err| format!("{}: {err}", res_path.display()))?;
    Ok(res_path)
}
