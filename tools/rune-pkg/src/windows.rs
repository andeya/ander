//! Windows: cargo xwin builds, PE manifest validation, and artifact checks.

use std::env;
use std::ffi::OsString;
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

    // rustup target 预检：缺目标在编译前报错（与 android 各 ABI 预检一致）。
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

    // 总是构建：cargo 自己判新鲜度（Cargo.toml/依赖/构建脚本变化都会触发重编译，未变则
    // 秒过），资源在每次构建前重新生成，因此“exe 在但依赖已变”的陈旧产物不可能出现。
    // 显式 `--bin-path` 是外部产物：不构建、只校验资源。
    if explicit_bin.is_none() && !dry_run {
        let envs = windows_build_env(root, &cfg, triple, profile)?;
        let (program, plan) = windows_build_plan(profile, triple, &features);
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
            check_windows_bin(root, bin, &cfg, profile, &features)?;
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
) -> (String, Vec<String>) {
    let mut args = vec!["build".to_string()];
    if profile == "release" {
        args.push("--release".to_string());
    }
    args.push("--target".to_string());
    args.push(triple.to_string());
    args.extend(features.iter().cloned());
    if cfg!(windows) {
        ("cargo".into(), args)
    } else {
        let mut with_xwin = vec!["xwin".to_string()];
        with_xwin.extend(args);
        ("cargo".into(), with_xwin)
    }
}

/// Why the exe's embedded resources no longer match the packaging sources.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResourceIssue {
    MissingManifest,
    ManifestDiffers,
    MissingIcons,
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
    let expected = ico_payloads(icon)?;
    match embedded_icon_payloads(bytes) {
        None => Ok(Some(ResourceIssue::MissingIcons)),
        Some(found) if found != expected => Ok(Some(ResourceIssue::IconsDiffer)),
        Some(_) => Ok(None),
    }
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
fn rebuild_hint(profile: &str, features: &[String]) -> String {
    let (program, args) = windows_build_plan(profile, WINDOWS_TRIPLE, features);
    format!("rerun `{}`", shown(&program, &args))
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
fn check_windows_bin(
    root: &Path,
    bin: &Path,
    cfg: &Config,
    profile: &str,
    features: &[String],
) -> Result<(), String> {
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
        &rebuild_hint(profile, features),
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
    let count = usize::from(read_u16(bytes, 4).ok_or("ICO 目录被截断")?);
    if count == 0 {
        return Err("ICO 里没有图像".into());
    }
    let mut payloads = Vec::with_capacity(count);
    for i in 0..count {
        let at = 6 + 16 * i;
        let truncated = || format!("ICO 第 {i} 项目录被截断");
        let size = usize::try_from(read_u32(bytes, at + 8).ok_or_else(truncated)?)
            .map_err(|_| format!("ICO 第 {i} 张图的尺寸超出 usize"))?;
        let offset = usize::try_from(read_u32(bytes, at + 12).ok_or_else(truncated)?)
            .map_err(|_| format!("ICO 第 {i} 张图的偏移超出 usize"))?;
        let end = offset
            .checked_add(size)
            .ok_or_else(|| format!("ICO 第 {i} 张图的数据越界"))?;
        payloads.push(
            bytes
                .get(offset..end)
                .ok_or_else(|| format!("ICO 第 {i} 张图的数据越界"))?,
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

/// Windows 构建环境：缺 `llvm-ar` 时注入 `AR_x86_64_pc_windows_msvc`（macOS/Linux 交叉，
/// ring 等 C 依赖的 cc 构建需要），并把生成的 `.res` 通过 `RUSTFLAGS` 链接参数注入，
/// 让 exe 在链接期就内嵌 manifest 与图标（`check_windows_bin` 的契约）。
fn windows_build_env(
    root: &Path,
    cfg: &Config,
    triple: &str,
    profile: &str,
) -> Result<Vec<(&'static str, String)>, String> {
    let mut envs = Vec::new();
    if let Some(ar) = llvm_ar_to_export() {
        envs.push((
            "AR_x86_64_pc_windows_msvc",
            ar.to_string_lossy().into_owned(),
        ));
    }
    let manifest = win_asset(root, &cfg.windows.manifest, &cfg.bin, "manifest");
    let manifest = fs::read(&manifest).map_err(|err| format!("{}: {err}", manifest.display()))?;
    let icon_path = win_asset(root, &cfg.windows.icon, &cfg.bin, "ico");
    let icon = fs::read(&icon_path).ok();
    let res = crate::win_res::generate(&manifest, icon.as_deref())
        .map_err(|why| format!("生成 {}.res：{why}", cfg.bin))?;
    let res_path = target_dir(root)
        .join(triple)
        .join(profile)
        .join(format!("{}.res", cfg.bin));
    if let Some(parent) = res_path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
    }
    fs::write(&res_path, &res).map_err(|err| format!("{}: {err}", res_path.display()))?;
    let link_arg = format!("-C link-arg={}", res_path.display());
    envs.push((
        "RUSTFLAGS",
        windows_rustflags(root, triple, &link_arg, env::var_os("RUSTFLAGS")),
    ));
    Ok(envs)
}

/// cargo 的 `RUSTFLAGS` 环境变量会整体取代 `.cargo/config.toml` 的 `[build]` 与
/// `[target.<triple>]` rustflags：这里复刻 cargo 的合并（build 在前、target 在后），
/// 再把 `.res` 链接参数追加到末尾；用户已导出的 `RUSTFLAGS` 原样保留并追加。
/// 限制：RUSTFLAGS 是空白分隔的，路径含空格时 `.res` 链接参数会被拆散（项目路径无空格）。
fn windows_rustflags(
    root: &Path,
    triple: &str,
    link_arg: &str,
    existing: Option<OsString>,
) -> String {
    let mut flags = Vec::new();
    if let Some(existing) = existing {
        flags.extend(
            existing
                .to_string_lossy()
                .split_whitespace()
                .map(str::to_owned),
        );
    } else if let Ok(text) = fs::read_to_string(root.join(".cargo/config.toml")) {
        flags.extend(config_rustflags(&text, "build"));
        flags.extend(config_rustflags(&text, triple));
    }
    flags.push(link_arg.to_owned());
    flags.join(" ")
}

/// 提取某个 TOML 节（`[build]` 或 `[target.<triple>]`，支持单引号/双引号键）里的
/// `rustflags = [...]` 字符串数组（可跨行）。零依赖手解析，只服务于本项目 config 的
/// 简单形态；解析失败只当没有该节。
fn config_rustflags(text: &str, section: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut active = false;
    let mut collecting = false;
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or(line).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            active = section_name(line).as_deref() == Some(section);
            collecting = false;
            continue;
        }
        if !active {
            continue;
        }
        if collecting {
            collect_array_tokens(line, &mut out);
            if line.contains(']') {
                collecting = false;
            }
            continue;
        }
        let Some(rest) = line.strip_prefix("rustflags") else {
            continue;
        };
        let Some(eq) = rest.find('=') else {
            continue;
        };
        let array = rest[eq + 1..].trim();
        if array.starts_with('[') {
            collect_array_tokens(array, &mut out);
            if !array.ends_with(']') {
                collecting = true;
            }
        }
    }
    out
}

/// 节名：`[build]` → `"build"`；`[target.x86_64-pc-windows-msvc]`（键可带引号）→ triple。
fn section_name(line: &str) -> Option<String> {
    let inner = line.strip_prefix('[')?.strip_suffix(']')?;
    if inner == "build" {
        return Some("build".to_owned());
    }
    let target = inner.strip_prefix("target.")?;
    Some(crate::cargo_config::bare_key(target.trim()).to_owned())
}

/// 收集 `[...]` 数组片段里的引号字符串（元素之间用逗号分隔，跨行时逐行喂入）。
fn collect_array_tokens(fragment: &str, out: &mut Vec<String>) {
    for part in fragment.split(',') {
        let part = part.trim().trim_matches(['[', ']']);
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some(value) = part.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
            out.push(value.to_owned());
        } else if let Some(value) = part.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
            out.push(value.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_rustflags_extracts_build_and_target_sections() {
        let text = "[build]\n\
                     rustflags = [\"-C\", \"target-feature=+crt-static\"]\n\
                     [target.x86_64-pc-windows-msvc]\n\
                     rustflags = [\"-C\", \"link-arg=/foo\"]\n\
                     [target.'aarch64-linux-android']\n\
                     rustflags = [\"-C\", \"opt-level=3\"]\n";
        assert_eq!(
            config_rustflags(text, "build"),
            ["-C", "target-feature=+crt-static"]
        );
        assert_eq!(
            config_rustflags(text, "x86_64-pc-windows-msvc"),
            ["-C", "link-arg=/foo"]
        );
        assert_eq!(
            config_rustflags(text, "aarch64-linux-android"),
            ["-C", "opt-level=3"]
        );
        assert_eq!(
            config_rustflags(text, "i686-linux-android"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn config_rustflags_reads_multiline_arrays() {
        let text = "[target.x86_64-pc-windows-msvc]\nrustflags = [\n  \"-C\",\n  \"target-feature=+crt-static\",\n]\n";
        assert_eq!(
            config_rustflags(text, "x86_64-pc-windows-msvc"),
            ["-C", "target-feature=+crt-static"]
        );
    }

    #[test]
    fn config_rustflags_ignores_other_sections_and_comments() {
        let text =
            "[build]\nrustflags = [\"-C\", \"x\"] # keep\n[net]\nrustflags = [\"-C\", \"y\"]\n";
        assert_eq!(config_rustflags(text, "build"), ["-C", "x"]);
        assert_eq!(
            config_rustflags(text, "net"),
            Vec::<String>::new(),
            "net 不是 rustflags 来源"
        );
    }

    #[test]
    fn windows_rustflags_merges_config_then_appends_link_arg() {
        let root =
            std::env::temp_dir().join(format!("ander-rune-pkg-rustflags-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join(".cargo")).unwrap();
        fs::write(
            root.join(".cargo/config.toml"),
            "[build]\nrustflags = [\"-C\", \"target-feature=+crt-static\"]\n",
        )
        .unwrap();
        let flags = windows_rustflags(
            &root,
            "x86_64-pc-windows-msvc",
            "-C link-arg=/tmp/x.res",
            None,
        );
        assert_eq!(
            flags,
            "-C target-feature=+crt-static -C link-arg=/tmp/x.res"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn windows_rustflags_keeps_exported_env() {
        let flags = windows_rustflags(
            Path::new("/nope"),
            "x86_64-pc-windows-msvc",
            "-C link-arg=/x.res",
            Some(OsString::from("--cfg foo")),
        );
        assert_eq!(flags, "--cfg foo -C link-arg=/x.res");
    }
}
