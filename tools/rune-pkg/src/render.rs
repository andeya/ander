//! Shared headless rendering: one argv shape for `verify`, `headless`, and any future
//! command that drives the app's snapshot flags.

use std::path::Path;
use std::process::Command;

use crate::cli::shown;

/// `bin --snap <png> --scene <scene> --size <size> --scale 1 <extra…>`. The program
/// path is argv[0] so the same vector prints the plan and spawns the process.
///
/// `--scale 1` is not cosmetic: without it snapshots follow the host DPI and the same
/// scene renders differently on a 2x display, which would make byte comparison useless.
pub(crate) fn scene_args(
    bin: &Path,
    scene: &str,
    size: &str,
    png: &Path,
    extra: &[String],
) -> Vec<String> {
    let mut argv = vec![
        bin.to_string_lossy().into_owned(),
        "--snap".into(),
        png.to_string_lossy().into_owned(),
        "--scene".into(),
        scene.to_string(),
        "--size".into(),
        size.to_string(),
        "--scale".into(),
        "1".into(),
    ];
    argv.extend(extra.iter().cloned());
    argv
}

/// Run one headless scene. `RUNE_CPU_FIRST` is inherited when set, else forced to
/// `only`: the Metal probe crashes on macOS 12 hosts, and the snapshot does not need a
/// GPU either way.
pub(crate) fn run_scene(cmd: &[String], root: &Path) -> Result<(), String> {
    let (program, rest) = cmd
        .split_first()
        .ok_or_else(|| "empty headless command".to_string())?;
    println!("+ {}", shown(program, rest));
    let status = Command::new(program)
        .args(rest)
        .env(
            "RUNE_CPU_FIRST",
            std::env::var("RUNE_CPU_FIRST").unwrap_or_else(|_| "only".into()),
        )
        .current_dir(root)
        .status()
        .map_err(|e| format!("{program}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} exited with {status}"))
    }
}
