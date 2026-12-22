//! Device screenshots and the settle delay shared by `android run` and `ios run`.
//!
//! A device loop that only launches is half a loop: visual work needs the rendered
//! frame back, and every project otherwise invents the same `adb exec-out` /
//! `simctl io` shell pipeline (plus its path-quoting bugs).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::prelude::*;

/// A `--screenshot PATH [--settle SECS]` request.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Capture {
    pub(crate) path: PathBuf,
    /// Wait before grabbing the frame, so the first render and any network fetch land.
    pub(crate) settle: Duration,
}

const DEFAULT_SETTLE: Duration = Duration::from_millis(1500);

/// Remove `--screenshot`/`--settle` from a command's own arguments. Values are validated
/// here, so a missing path or a negative delay never reaches adb/simctl.
pub(crate) fn take_capture(
    args: &[String],
    command: &str,
) -> Result<(Vec<String>, Option<Capture>), String> {
    let mut rest = Vec::new();
    let mut path: Option<PathBuf> = None;
    let mut settle = DEFAULT_SETTLE;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value)),
            _ => (arg.as_str(), None),
        };
        let value = |i: &mut usize| -> Result<String, String> {
            if let Some(value) = inline {
                if value.is_empty() {
                    return Err(format!("{command}: {name} requires a value"));
                }
                return Ok(value.to_string());
            }
            *i += 1;
            let value = args
                .get(*i)
                .ok_or_else(|| format!("{command}: {name} requires a value"))?;
            if value.starts_with("--") {
                return Err(format!(
                    "{name} requires a value, found another flag `{value}`"
                ));
            }
            Ok(value.clone())
        };
        match name {
            "--screenshot" => path = Some(PathBuf::from(value(&mut i)?)),
            "--settle" => {
                let raw = value(&mut i)?;
                let secs: f64 = raw
                    .parse()
                    .map_err(|_| format!("{command}: --settle needs seconds, got `{raw}`"))?;
                if !secs.is_finite() || secs < 0.0 {
                    return Err(format!(
                        "{command}: --settle needs a non-negative number, got `{raw}`"
                    ));
                }
                settle = Duration::from_secs_f64(secs);
            }
            _ => rest.push(arg.clone()),
        }
        i += 1;
    }
    Ok((rest, path.map(|path| Capture { path, settle })))
}

pub(crate) fn settle(capture: &Capture) {
    if !capture.settle.is_zero() {
        std::thread::sleep(capture.settle);
    }
}

fn prepare(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    Ok(())
}

/// `adb exec-out screencap -p`: PNG bytes on stdout, no device-side file to pull and
/// no shell redirect (which would decode CRLF on Windows).
pub(crate) fn android_screenshot(
    adb: &Path,
    serial: &str,
    path: &Path,
    dry_run: bool,
) -> Result<(), String> {
    println!(
        "+ {} -s {} exec-out screencap -p > {}",
        adb.display(),
        quote(serial),
        quote(&path.to_string_lossy())
    );
    if dry_run {
        return Ok(());
    }
    prepare(path)?;
    let out = Command::new(adb)
        .args(["-s", serial, "exec-out", "screencap", "-p"])
        .output()
        .map_err(|e| format!("failed to run {}: {e}", adb.display()))?;
    if !out.status.success() {
        return Err(format!("adb screencap exited with {}", out.status));
    }
    if out.stdout.is_empty() {
        return Err("adb screencap returned no bytes (is the screen on?)".into());
    }
    fs::write(path, out.stdout).map_err(|e| format!("{}: {e}", path.display()))
}

/// `xcrun simctl io <udid> screenshot PATH`.
pub(crate) fn ios_screenshot(
    udid: &str,
    path: &Path,
    root: &Path,
    dry_run: bool,
) -> Result<(), String> {
    println!(
        "+ xcrun simctl io {} screenshot {}",
        quote(udid),
        quote(&path.to_string_lossy())
    );
    if dry_run {
        return Ok(());
    }
    prepare(path)?;
    run(
        "xcrun",
        &["simctl", "io", udid, "screenshot", &path.to_string_lossy()],
        root,
    )
}
