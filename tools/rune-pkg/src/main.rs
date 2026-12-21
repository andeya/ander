//! The `cargo pkg` implementation: one entry point for packaging, icons, and
//! versioning across every platform.
//!
//! Packaging is delegated to the official Rune CLI (`rune bundle` /
//! `rune android build`) wherever it has a command; the local code supplies the
//! gaps and the project glue:
//! - locate (and install, if needed) a `rune` at the same rev as the dependency,
//!   and set up the local toolchain environment;
//! - iOS/Web adapters, cross-target builds, icon/version sync, `init`, `doctor`,
//!   `verify`, and `size`;
//! - one uniform `<out>/<platform>/manifest.json` layout around upstream output.
//!
//! iOS has no upstream command, so `ios` cross-compiles both targets directly and
//! assembles the xcframework.

mod all;
mod android;
mod cargo_config;
mod cli;
mod config;
mod doctor;
mod icons;
mod init;
mod ios;
mod layout;
mod linux;
mod mac;
mod platform;
mod process;
mod rune;
mod size;
mod verify;
mod version;
mod wasm;
mod windows;

pub(crate) mod prelude {
    pub(crate) use crate::all::*;
    pub(crate) use crate::android::*;
    pub(crate) use crate::cli::*;
    pub(crate) use crate::config::*;
    pub(crate) use crate::doctor::*;
    pub(crate) use crate::icons::*;
    pub(crate) use crate::init::*;
    pub(crate) use crate::ios::*;
    pub(crate) use crate::layout::*;
    pub(crate) use crate::linux::*;
    pub(crate) use crate::mac::*;
    pub(crate) use crate::platform::*;
    pub(crate) use crate::process::*;
    pub(crate) use crate::rune::*;
    pub(crate) use crate::size::*;
    pub(crate) use crate::verify::*;
    pub(crate) use crate::version::*;
    pub(crate) use crate::wasm::*;
    pub(crate) use crate::windows::*;
}

use std::env;
use std::path::Path;

use prelude::*;

pub(crate) fn main() {
    if let Err(why) = run() {
        eprintln!("error: {why}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    // args_os + lossy: paths with legacy code page characters on Windows must not panic the tool.
    let args = invoke_args(
        std::env::args_os()
            .skip(1)
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect(),
    );
    let cwd = env::current_dir().map_err(|e| format!("failed to get current directory: {e}"))?;
    let (args, manifest) = extract_global_args(&args, &cwd)?;
    if has_exact_flag(&args, "-V") || has_exact_flag(&args, "--version") {
        println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    // Any subcommand followed by -h/--help prints this help instead of passing --help downstream.
    if has_exact_flag(&args, "-h") || has_exact_flag(&args, "--help") {
        usage();
        return Ok(());
    }
    // No subcommand means print usage, not an error: `cargo pkg` is how developers find the entry point.
    // Check this before root discovery so running outside a project still prints help.
    let Some((cmd, rest)) = args.split_first() else {
        usage();
        return Ok(());
    };
    let root = discover_root(&cwd, manifest.as_deref())?;
    let root = root.as_path();

    match cmd.as_str() {
        "all" => all(root, rest),
        "mac" => mac(root, rest),
        "android" => android(root, rest),
        "ios" => ios(root, rest),
        "windows" => windows(root, rest),
        "linux" => linux(root, rest),
        "wasm" => wasm(root, rest),
        "init" => init(root, rest),
        "doctor" => doctor(root, rest),
        "icons" => no_args("icons", rest).and_then(|()| icons(root)),
        "version" => version(root, rest),
        "verify" => verify_cmd(root, rest),
        "size" => size(root, rest),
        "-h" | "--help" | "help" => {
            usage();
            Ok(())
        }
        other => Err(format!(
            "unknown subcommand `{other}` (run `cargo rune-pkg --help` for usage)"
        )),
    }
}

fn verify_cmd(root: &Path, args: &[String]) -> Result<(), String> {
    let mut bless = false;
    for arg in args {
        match arg.as_str() {
            "--bless" => bless = true,
            other => {
                return Err(format!(
                    "`verify` accepts only --bless, got `{other}` (run `cargo rune-pkg --help` for usage)"
                ));
            }
        }
    }
    verify(root, bless)
}

/// Reject arguments for commands whose interface takes none.
fn no_args(command: &str, args: &[String]) -> Result<(), String> {
    match args.first() {
        Some(arg) => Err(format!(
            "`{command}` takes no arguments, got `{arg}` (run `cargo rune-pkg --help` for usage)"
        )),
        None => Ok(()),
    }
}

/// `cargo rune-pkg ...` passes the subcommand name as the first argument;
/// invoking `cargo-rune-pkg ...` directly has no such argument. Both entry
/// points share the same parsing.
pub(crate) fn invoke_args(mut args: Vec<String>) -> Vec<String> {
    if args.first().map(String::as_str) == Some("rune-pkg") {
        args.remove(0);
    }
    args
}

pub(crate) fn usage() {
    print!(
        "\
cargo rune-pkg — multi-platform packaging entry point for Rune apps (forwards to the official Rune CLI)

Install: cargo install --path tools/rune-pkg; no alias needed — just run `cargo rune-pkg ...`.
Run from the project root, or pass --manifest-path <Cargo.toml>. rune is looked up in
$RUNE, then PATH, then the per-rev copy installed in the project. All platforms share the
same flags: release by default, --debug for a debug build, --dry-run to print the plan only
(no build, no artifacts), -o/--out-dir to change the artifacts root (actual output lands in
<out>/<platform>/ alongside manifest.json).

  cargo rune-pkg mac     [--dmg] [-o DIR]          .app; --dmg also builds a draggable dmg
  cargo rune-pkg windows [--target TRIPLE] [-o DIR] exe / zip / setup.exe
  cargo rune-pkg linux   [--target TRIPLE] [-o DIR] deb; non-Linux hosts build via zigbuild
  cargo rune-pkg android [--abi ABI] [-o DIR]      APK
  cargo rune-pkg ios     [-o DIR]                  static lib + Xcode template + zip
  cargo rune-pkg wasm    [-o DIR]                  wasm-bindgen package
  cargo rune-pkg all     [-o DIR]                  build each target in [rune-pkg] all
  cargo rune-pkg init    [--force] [--dry-run] [--rune-rev REV]
                                                  rune.toml, packaging/, and .cargo/config.toml;
                                                  pins the latest Rune commit (--rune-rev overrides)
  cargo rune-pkg doctor  [--platform LIST] [--strict]  read-only preflight for external tools
  cargo rune-pkg version [X.Y.Z]                   query version / sync platform manifests
  cargo rune-pkg icons                             regenerate platform icons (needs macOS)
  cargo rune-pkg verify [--bless]                   tests + [rune-pkg.verify] scenes; --bless rewrites golden PNGs
  cargo rune-pkg size                              report release profile and artifact sizes

The artifacts root defaults to dist (from [bundle] out_dir); platform subdirectories are
fixed: mac/ windows/ linux/ android/ ios/ web/, each with manifest.json.
In this repo, cargo pkg / cargo pkg-* are local aliases for the same binary.

Platform prerequisites: macOS needs the Xcode command-line tools (dmg uses hdiutil); iOS
needs macOS plus the rustup iOS targets; Android needs SDK/NDK + JDK; Windows
cross-compilation needs cargo-xwin; Linux builds directly on Linux hosts, while
cross-platform builds need zig + cargo-zigbuild (--target x86_64-unknown-linux-gnu).
Run `cargo rune-pkg doctor` to check these tools without installing anything.
Configuration lives in rune.toml: [bundle] / [android] belong to the official Rune CLI;
[rune-pkg.*] belongs to this tool.

"
    );
}

#[cfg(test)]
mod tests;
