//! The `cargo rune-pkg` implementation: one entry point for packaging, local dev runs,
//! icons, and versioning across every platform.
//!
//! Packaging is delegated to the official Rune CLI (`rune bundle` /
//! `rune android build` / `rune dev` / `rune inspect`) wherever it has a command; the
//! local code supplies the gaps and the project glue:
//! - locate (and install, if needed) a `rune` at the same rev as the dependency,
//!   and set up the local toolchain environment;
//! - iOS/Web adapters, cross-target builds, icon/version sync, `init`, `doctor`,
//!   `verify`, and `size`;
//! - the local device loops (`ios run`, `android run`, `headless`) built against the
//!   same flag contract as the packaging commands;
//! - one uniform `<out>/<platform>/manifest.json` layout around upstream output.

mod all;
mod android;
mod android_dex;
mod android_env;
mod bindgen;
mod capture;
mod cargo_config;
mod cli;
mod config;
mod dev;
mod dev_android;
mod dev_ios;
mod dev_watch;
mod dmg_layout;
mod doctor;
mod headless;
mod icons;
mod init;
mod inspect;
mod ios;
mod layout;
mod linux;
mod mac;
mod platform;
mod process;
mod render;
mod rune;
mod session;
mod size;
mod verify;
mod version;
mod wasm;
mod win_res;
mod windows;

pub(crate) mod prelude {
    pub(crate) use crate::all::*;
    pub(crate) use crate::android::*;
    pub(crate) use crate::android_dex::*;
    pub(crate) use crate::android_env::*;
    pub(crate) use crate::bindgen::*;
    pub(crate) use crate::capture::*;
    pub(crate) use crate::cli::*;
    pub(crate) use crate::config::*;
    pub(crate) use crate::dev::*;
    pub(crate) use crate::dev_android::*;
    pub(crate) use crate::dev_ios::*;
    pub(crate) use crate::dev_watch::*;
    pub(crate) use crate::doctor::*;
    pub(crate) use crate::headless::*;
    pub(crate) use crate::icons::*;
    pub(crate) use crate::init::*;
    pub(crate) use crate::inspect::*;
    pub(crate) use crate::ios::*;
    pub(crate) use crate::layout::*;
    pub(crate) use crate::linux::*;
    pub(crate) use crate::mac::*;
    pub(crate) use crate::platform::*;
    pub(crate) use crate::process::*;
    pub(crate) use crate::render::*;
    pub(crate) use crate::rune::*;
    pub(crate) use crate::session::*;
    pub(crate) use crate::size::*;
    pub(crate) use crate::verify::*;
    pub(crate) use crate::version::*;
    pub(crate) use crate::wasm::*;
    pub(crate) use crate::windows::*;
}

use std::env;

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
    // Any subcommand followed by -h/--help prints the deepest command's help instead of
    // passing --help downstream.
    if has_exact_flag(&args, "-h") || has_exact_flag(&args, "--help") {
        print!("{}", help_for(&args));
        return Ok(());
    }
    // No subcommand means print help, not an error: `cargo pkg` is how developers find the
    // entry point. Check this before root discovery so running outside a project still prints help.
    let Some((cmd, rest)) = args.split_first() else {
        print!("{}", help_for(&[]));
        return Ok(());
    };
    if cmd == "help" {
        print!("{}", help_for(rest));
        return Ok(());
    }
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
        "dev" => dev(root, rest),
        "headless" => headless(root, rest),
        "inspect" => inspect(root, rest),
        "icons" => icons(root, rest),
        "version" => version(root, rest),
        "verify" => verify_cmd(root, rest),
        "size" => size(root, rest),
        other => Err(format!(
            "unknown subcommand `{other}`; run `cargo rune-pkg --help` for the command list"
        )),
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

// ---------------------------------------------------------------- Help

/// One page per command path. The overview is generated from the same table, so a
/// command cannot be documented in one place and forgotten in the other, and every
/// rejection message can point at a page that exists.
struct Page {
    /// Command path: `""` is the overview, `"ios run"` is a full path, not a tree.
    path: &'static str,
    /// Full invocation, printed as the page title and as the overview entry.
    usage: &'static str,
    summary: &'static str,
    /// Everything below the usage line; starts with a newline.
    body: &'static str,
}

const PAGES: &[Page] = &[
    Page {
        path: "all",
        usage: "cargo rune-pkg all [--platform LIST] [--debug] [--dry-run] [-o DIR] [-F FEATURES] [--no-default-features]",
        summary: "package every platform in [rune-pkg] all (one failure does not stop the rest)",
        body: r"
Build the platforms listed in [rune-pkg] all (default mac, windows, android, ios) one after
another; a failing platform does not stop the rest, and the failures are summarized at the
end. --platform narrows or reorders this run (`web` means wasm). --dmg is accepted (the
macOS step always builds it) and dropped. Features go to every platform.
Artifacts: <out>/<platform>/ plus the aggregated <out>/manifest.json (default dist/).
Profile: release by default; --debug builds every platform in debug.
",
    },
    Page {
        path: "mac",
        usage: "cargo rune-pkg mac [--dmg] [--target TRIPLE] [--debug] [--dry-run] [-o DIR] [-F FEATURES] [--no-default-features] [rune bundle flags…]",
        summary: ".app; --dmg also builds a drag-to-install dmg",
        body: r"
Build the macOS .app with `rune bundle --format app`. --dmg also assembles a drag-to-install
image named <bin>-macos-<arch>.dmg, where the arch follows --target
(aarch64-apple-darwin / x86_64-apple-darwin; default: the host arch).
Artifacts: <out>/mac/ (default dist/mac/) plus manifest.json.
Profile: release by default; --debug builds debug.
[bundle] min_macos is exported as MACOSX_DEPLOYMENT_TARGET when unset, so the binary's
minimum system version matches the Info.plist.
Everything not listed above is forwarded to `rune bundle`.
",
    },
    Page {
        path: "windows",
        usage: "cargo rune-pkg windows [--target TRIPLE] [--format LIST] [--bin-path EXE] [--debug] [--dry-run] [-o DIR] [-F FEATURES] [rune bundle flags…]",
        summary: "exe / zip / setup.exe (cross-compiled or host-built)",
        body: r"
Package the Windows build with `rune bundle` (default --target x86_64-pc-windows-msvc,
--format win-zip,win-setup). An existing cross-compiled exe is reused only after its embedded
icon/manifest are checked against the configured files.
Artifacts: <out>/windows/ (default dist/windows/).
Profile: release by default; --debug builds debug.
Everything not listed above is forwarded to `rune bundle`.
",
    },
    Page {
        path: "linux",
        usage: "cargo rune-pkg linux [--target TRIPLE] [--debug] [--dry-run] [-o DIR] [-F FEATURES] [rune bundle flags…]",
        summary: "deb; non-Linux hosts build the ELF first via zigbuild",
        body: r"
Package a Linux build with `rune bundle` (deb). On a non-Linux host the ELF is built first
with cargo zigbuild for --target (default: host arch), which needs zig + cargo-zigbuild.
Artifacts: <out>/linux/ (default dist/linux/).
Profile: release by default; --debug builds debug.
Everything not listed above is forwarded to `rune bundle`.
",
    },
    Page {
        path: "android",
        usage: "cargo rune-pkg android [--abi ABI] [--debug] [--dry-run] [-o DIR] [-F FEATURES] [rune android build flags…]",
        summary: "APK",
        body: r"
Package the Android APK with `rune android build`. [rune-pkg.android] sources are passed as
--source, and a Kotlin shim is set up when the bundled kotlinc lacks the executable bit.
The Android SDK, NDK, and JDK are discovered from the standard install locations when unset;
NDK C++ compilers and the bindgen clang target are derived per ABI. When [android] abis has
more than one entry and no --abi/--split-per-abi is given, each ABI is built in its own
invocation. [rune-pkg.android] strip and compress_native_libs add the release packaging
flags unless passed explicitly.
Artifacts: <out>/android/ (default dist/android/).
Profile: release by default; --debug builds debug.
Everything not listed above is forwarded to `rune android build`. For a local device loop
see `cargo rune-pkg android run`.
",
    },
    Page {
        path: "android run",
        usage: "cargo rune-pkg android run [--device ID] [--avd NAME] [--inspect] [--logs] [--watch] [--screenshot PNG] [--settle SECS] [--release] [--dry-run] [-o DIR] [-F FEATURES] [rune android run flags…]",
        summary: "build, install, and launch on an emulator or device",
        body: r"
Build, install, and launch the app with `rune android run`.
  --device ID / --serial ID  select the adb serial; the single online device is used
                             otherwise; with --avd NAME (or [rune-pkg.dev] avd) a stopped
                             emulator is booted and waited for
  --inspect                  expose tcp://127.0.0.1:<port> ([rune-pkg.dev] inspect_port,
                             default 9229), record a session, and add an adb forward;
                             requires a Rune CLI that supports --inspect-socket
  --logs                     foreground `adb logcat -s Rune`
  --watch                    rebuild, reinstall, and relaunch on source changes
                             (conflicts with --logs)
  --screenshot PNG           save the rendered frame with `adb exec-out screencap -p`
                             after each launch (repeat with --watch)
  --settle SECS              wait before --screenshot (default 1.5; also useful for
                             a slow first frame)
The host environment for crates whose build scripts run `bindgen` is derived
automatically when Cargo.lock has a bindgen entry: LIBCLANG_PATH from Xcode or
llvm-config, and BINDGEN_EXTRA_CLANG_ARGS from the NDK sysroot of the selected
--abi. The SDK/NDK/JDK variables and the NDK C++ compiler (CXX_<target>) are
filled from the standard install locations. Exported values win.
Artifacts: <out>/android/ (default target/dev/android/).
Profile: debug by default; --release opts in (upstream only accepts --release).
Everything not listed above is forwarded to `rune android run`.
",
    },
    Page {
        path: "ios",
        usage: "cargo rune-pkg ios [--debug] [--dry-run] [-o DIR] [-F FEATURES] [--no-default-features]",
        summary: "static library + Xcode template + zip",
        body: r"
Build the iOS static library for aarch64-apple-ios and aarch64-apple-ios-sim, strip LLVM
bitcode, assemble the Xcode template, and zip the xcframework. Needs macOS with the Apple SDK.
Artifacts: <out>/ios/ (default dist/ios/).
Profile: release by default; --debug builds debug.
Takes no passthrough arguments; unknown flags are errors. A runnable simulator app lives in
`cargo rune-pkg ios run`.
",
    },
    Page {
        path: "ios run",
        usage: "cargo rune-pkg ios run [--device NAME|UDID|booted] [--inspect] [--logs] [--watch] [--screenshot PNG] [--settle SECS] [--release] [--dry-run] [-o DIR] [-F FEATURES]",
        summary: "build and launch a simulator .app (forwards to `rune ios run` when upstream has it)",
        body: r"
Build a simulator .app and launch it in the Simulator with `simctl`; when the pinned Rune CLI
provides `rune ios run`, this command forwards to it instead of assembling locally.
  --device NAME|UDID|booted  pick the simulator (default [rune-pkg.dev] sim, then the booted
                             one, then the first iPhone); physical devices need Xcode signing
                             and are out of scope for this command
  --inspect                  expose tcp://127.0.0.1:<port> and record a session
  --logs                     stream the app's stdout via `simctl launch --console-pty`
  --watch                    rebuild, reinstall, and relaunch on source changes
                             (conflicts with --logs)
  --screenshot PNG           save the simulator frame with `simctl io … screenshot`
                             after each launch
  --settle SECS              wait before --screenshot (default 1.5)
A bindgen build gets LIBCLANG_PATH from Xcode and an Apple SDK
BINDGEN_EXTRA_CLANG_ARGS automatically when Cargo.lock has a bindgen entry;
exported values win.
Artifacts: <out>/ios/<Name>.app (default target/dev/ios/).
Profile: debug by default; --release opts in.
",
    },
    Page {
        path: "wasm",
        usage: "cargo rune-pkg wasm [--debug] [--dry-run] [-o DIR] [-F FEATURES] [--no-default-features]",
        summary: "wasm-bindgen package",
        body: r"
Build wasm32-unknown-unknown and run wasm-bindgen into the web template, copying fonts when
present. Requires a wasm-bindgen-cli version matching Cargo.lock.
Artifacts: <out>/web/ (default dist/web/).
Profile: release by default; --debug builds debug.
Takes no passthrough arguments; unknown flags are errors.
",
    },
    Page {
        path: "dev",
        usage: "cargo rune-pkg dev [--inspect] [--dry-run] [rune dev flags…] [-- app args]",
        summary: "host run loop (`rune dev`), optional inspect endpoint",
        body: r"
Wrap `rune dev` for the host, forwarding --mode, --patch, --interactive, -j, and
`-- <app args>` unchanged.
  --inspect          set RUNE_INSPECT_SOCKET to target/dev/inspect.sock (a named pipe on
                     Windows), record a session, and print the inspect query
  --inspect-port N   rejected: the host endpoint is a socket, not a TCP port
Profile: `rune dev` only builds debug, so --release/--debug are rejected; use --mode.
State: sessions live in target/dev/sessions/, never in the artifacts directory.
",
    },
    Page {
        path: "headless",
        usage: "cargo rune-pkg headless [--scene NAME…] [--theme auto|light|dark] [--size WxH] [--list] [--baseline DIR] [--release] [--dry-run] [-o DIR] [-F FEATURES] [app flags…]",
        summary: "render scenes offscreen to PNG + layout tree",
        body: r"
Render scenes offscreen: one process per scene writes both a PNG and a layout tree.
  --scene NAME       repeatable; default [rune-pkg.verify] scenes
  --theme auto|light|dark   default dark
  --size WxH         default [rune-pkg.verify] size
  --list             print the app's scene list and stop
  --baseline DIR     byte-compare a previous `-o` root (or its headless/ dir); any difference fails
Artifacts: <out>/headless/<scene>-<theme>.{png,json} (default target/dev/).
Profile: debug by default; --release opts in.
Every other flag is forwarded to the app (e.g. --at, --settle, --text-scale).
",
    },
    Page {
        path: "inspect",
        usage: "cargo rune-pkg inspect [--session KEY] [--socket PATH|tcp://127.0.0.1:PORT] <subcommand> [args…]",
        summary: "query a running dev session through `rune inspect`",
        body: r"
Query a running dev session.
  --socket PATH|tcp://…   use this endpoint instead of the recorded session
  --session KEY           pick a recorded session (default: the latest one)
Subcommands: hello, windows, tree, tree-diff, a11y-audit, action, input, snap, capture-save,
wait, clock, call, mcp — passed through to `rune inspect`. Running without a recorded session
is an error that names the commands which record one.
",
    },
    Page {
        path: "init",
        usage: "cargo rune-pkg init [--force] [--dry-run] [--rune-rev REV]",
        summary: "rune.toml, packaging/, and .cargo/config.toml",
        body: r"
Create rune.toml, packaging/, and .cargo/config.toml for a plain Cargo project (or fill in a
missing subset); existing files are kept unless --force. Pins the latest Rune commit unless
--rune-rev (or an existing dependency pin) is used.
Artifacts: rune.toml, packaging/, .cargo/config.toml.
",
    },
    Page {
        path: "doctor",
        usage: "cargo rune-pkg doctor [--platform LIST] [--strict]",
        summary: "read-only preflight for external tools",
        body: r"
Read-only preflight for external tools; exits non-zero only with --strict.
  --platform LIST   check only these platforms (default [rune-pkg] all)
  --strict          missing prerequisites become a non-zero exit
",
    },
    Page {
        path: "version",
        usage: "cargo rune-pkg version [X.Y.Z] [--dry-run]",
        summary: "query the version / sync platform manifests",
        body: r"
Print the current version, or sync X.Y.Z into Cargo.toml, packaging/ios/Info.plist, and
packaging/android/AndroidManifest.xml. Cargo.toml is the single source of truth and is
written last; files whose content is unchanged are not rewritten (no mtime bump).
  --dry-run   print the files that would change without writing them
",
    },
    Page {
        path: "icons",
        usage: "cargo rune-pkg icons [--dry-run]",
        summary: "regenerate platform icons (needs macOS)",
        body: r"
Regenerate the macOS .icns, the 256 runtime PNG, five Android mipmaps, the iOS 1024 app icon,
and the Windows .ico from [rune-pkg.icons] source (needs macOS sips/iconutil).
  --dry-run   list the output paths without writing them
",
    },
    Page {
        path: "verify",
        usage: "cargo rune-pkg verify [--bless] [--dry-run] [--debug] [-F FEATURES] [--no-default-features]",
        summary: "tests + [rune-pkg.verify] scenes; --bless rewrites golden PNGs",
        body: r"
Run `cargo test --workspace`, build the app binary, and snapshot every [rune-pkg.verify] scene
(byte-compared against [rune-pkg.verify] golden when set; a snapshot under 5 KB fails as blank).
  --bless     rewrite the golden PNGs from this run
  --dry-run   print the test/build/snapshot commands without running them
Profile: debug only; --debug is accepted as a no-op, --release is rejected because release
bytes would make the golden comparison profile-dependent. verify takes no -o.
",
    },
    Page {
        path: "size",
        usage: "cargo rune-pkg size [-o DIR]",
        summary: "report release profile and artifact sizes",
        body: r"
Report the [profile.release] settings (strip, lto, ...) and the size of every artifact under
<out>/ (default dist/, from [bundle] out_dir). Read-only.
  -o DIR / --out-dir DIR   read this artifacts root instead
",
    },
];

const HELP_GLOBAL: &str = "\nGlobal options (any position): --manifest-path <Cargo.toml> selects the project;\n\
-V/--version prints the tool version; -h/--help prints this page. Unknown arguments are errors\n\
that name this page.\n";

const OVERVIEW_HEAD: &str = "\
cargo rune-pkg — multi-platform packaging and local dev entry point for Rune apps

Install: cargo install --path tools/rune-pkg; no alias needed — just run `cargo rune-pkg ...`.
Run from the project root, or pass --manifest-path <Cargo.toml>. rune is looked up in $RUNE,
then PATH, then the per-rev copy installed in the project. Packaging commands build release
by default (--debug opts in); run commands (ios run, android run, headless) build debug by
default (--release opts in). -o/--out-dir changes the artifacts root: packaging output lands
in <out>/<platform>/, debug output in <out>/<kind>/, each with manifest.json (packaging).
Every command that builds or writes accepts --dry-run; every command that compiles accepts
-F/--features and --no-default-features.

Commands:
";

const OVERVIEW_TAIL: &str = "\
In this repo, cargo pkg / cargo pkg-* are local aliases for the same binary.
Platform prerequisites: macOS needs the Xcode command-line tools (dmg uses hdiutil); iOS
needs macOS plus the rustup iOS targets; Android needs SDK/NDK + JDK; Windows
cross-compilation needs cargo-xwin; Linux builds directly on Linux hosts, while
cross-platform builds need zig + cargo-zigbuild (--target x86_64-unknown-linux-gnu).
Run `cargo rune-pkg doctor` to check these tools without installing anything.
Configuration lives in rune.toml: [bundle] / [android] belong to the official Rune CLI;
[rune-pkg.*] belongs to this tool.

Run `cargo rune-pkg <command> --help` for one command's flags.
";

/// The deepest recognized command path: `help` is not part of it, and `run` is a
/// reserved second word only for ios/android (matching the dispatch). Anything else
/// is the overview, so `-h` on a typo still shows the whole command list.
fn help_path(args: &[String]) -> &str {
    let mut rest = args;
    if rest.first().map(String::as_str) == Some("help") {
        rest = &rest[1..];
    }
    let Some(first) = rest.first().map(String::as_str) else {
        return "";
    };
    if matches!(first, "ios" | "android") && rest.get(1).map(String::as_str) == Some("run") {
        return if first == "ios" {
            "ios run"
        } else {
            "android run"
        };
    }
    first
}

pub(crate) fn help_for(args: &[String]) -> String {
    let path = help_path(args);
    match PAGES.iter().find(|page| page.path == path) {
        Some(page) => format!("{}\n{}{}", page.usage, page.body, HELP_GLOBAL),
        None => overview(),
    }
}

fn overview() -> String {
    let mut out = String::from(OVERVIEW_HEAD);
    for page in PAGES {
        out.push_str("  ");
        out.push_str(page.usage);
        out.push('\n');
        out.push_str("      ");
        out.push_str(page.summary);
        out.push('\n');
    }
    out.push_str(OVERVIEW_TAIL);
    out
}

#[cfg(test)]
mod tests;
