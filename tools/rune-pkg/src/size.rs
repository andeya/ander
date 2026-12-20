//! Artifact size report: whether release carries symbols, and how large each
//! platform/deliverable under `<out>/` is.

use std::path::Path;

use crate::prelude::*;

pub(crate) fn size(root: &Path, args: &[String]) -> Result<(), String> {
    let cfg = load_config(root)?;
    let (rest, out) = take_out(args)?;
    if let Some(arg) = rest.first() {
        return Err(format!(
            "size only accepts -o/--out-dir, got `{arg}` (run `cargo rune-pkg --help` for usage)"
        ));
    }
    let keys = release_profile_keys(&read_text(root, "Cargo.toml")?);
    if keys.is_empty() {
        println!(
            "[profile.release] not configured; release size and symbols follow Cargo defaults"
        );
    } else {
        println!("[profile.release] {}", keys.join(" "));
    }
    if !keys.iter().any(|k| k.starts_with("strip")) {
        println!("! no strip: release keeps the symbol table (stripping commonly saves 30%+)");
    }
    let out = root.join(out.as_deref().unwrap_or(&cfg.out_dir));
    if !out.is_dir() {
        println!("no artifacts under {} yet", out.display());
        return Ok(());
    }
    let mut artifacts = scan(&out)?;
    if artifacts.is_empty() {
        println!("no artifacts under {} yet", out.display());
        return Ok(());
    }
    artifacts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    println!("\n{}:", out.display());
    for (name, bytes) in artifacts {
        println!("{:>10}  {name}", human_size(bytes));
    }
    Ok(())
}

/// Key/value pairs in the `[profile.release]` section, in source order; display-only, without
/// interpreting Cargo semantics.
pub(crate) fn release_profile_keys(cargo: &str) -> Vec<String> {
    let mut inside = false;
    let mut out = Vec::new();
    for line in cargo.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            inside = section_of(trimmed) == "profile.release";
            continue;
        }
        if !inside || trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = trimmed.split_once('=') {
            out.push(format!("{}={}", key.trim(), value.trim()));
        }
    }
    out
}

pub(crate) fn human_size(bytes: u64) -> String {
    const MB: u64 = 1024 * 1024;
    const KB: u64 = 1024;
    if bytes >= MB {
        let whole = bytes / MB;
        let tenth = ((bytes % MB) * 10 + MB / 2) / MB;
        if tenth == 10 {
            format!("{}.0 MB", whole + 1)
        } else {
            format!("{whole}.{tenth} MB")
        }
    } else if bytes >= KB {
        format!("{} KB", (bytes + KB / 2) / KB)
    } else {
        format!("{bytes} B")
    }
}
