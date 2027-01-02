# cargo-rune-pkg

Cargo subcommand for packaging Rune apps across macOS, Windows, Linux,
Android, iOS, and Web (wasm32). It folds the cases that `rune bundle` /
`rune android build` do not cover — the macOS drag-to-install dmg, the iOS
xcframework, the Web wasm-bindgen package, cross-target toolchains, Android and
Linux orchestration, and icon/version sync — into one entry point, and gives every
platform a uniform artifact directory and manifest.

Zero third-party dependencies (no serde/clap/anyhow), single-file binary.

## Platform coverage

| Platform | Command | Artifacts under `<out>/` | Host and prerequisites |
|---|---|---|---|
| macOS | `mac [--dmg]` | `mac/<Name>.app`; `--dmg` adds the drag-to-install image | macOS; Xcode command line tools for the dmg |
| Windows | `windows [--target TRIPLE]` | `windows/*.zip`, `windows/*-setup.exe` | Windows, or any host with `cargo-xwin` and the rustup target |
| Linux | `linux [--target TRIPLE] [--format FMT]` | `linux/*.deb` by default; other formats pass through to Rune | Linux natively; elsewhere `cargo-zigbuild` plus zig from `ZIG`, PATH, or Python `ziglang` |
| iOS | `ios` | `ios/<Name>.xcframework` (or `lib/`), `Template/`, `.zip` | macOS, rustup iOS targets, and Xcode for the xcframework |
| Android | `android [--abi ABI]` | `android/*.apk` | SDK/NDK/JDK discovered from exported vars or standard install locations, rustup Android targets, and Kotlin from `KOTLIN_HOME` or Android Studio |
| Web (wasm32) | `wasm` (config alias `web`) | `web/index.html`, `<lib>.js`, `<lib>_bg.wasm`, optional `fonts/` | rustup `wasm32-unknown-unknown` and a `wasm-bindgen-cli` matching `Cargo.lock` |

`ios` and `wasm` forward `-F`/`--features`, `--features=...`, and
`--no-default-features` to their `cargo build`, preserving order and comma lists.

Android builds fill unset `ANDROID_HOME`, `ANDROID_NDK_HOME`, and `JAVA_HOME` from the
standard SDK/Android Studio locations, put `JAVA_HOME/bin` first on `PATH`, and derive
`CXX_<target>` from the NDK (upstream sets `CC_<target>`/`AR_<target>` itself). When
`[android] abis` lists more than one ABI and the command has no `--abi`/`--split-per-abi`,
each ABI runs in its own `rune android build --abi=<abi>` invocation so bindgen gets the
right sysroot per target. Crates with a `bindgen` dependency also get `LIBCLANG_PATH` and
`BINDGEN_EXTRA_CLANG_ARGS`; the clang API level follows CLI `--min-sdk`, then `[android]
min_sdk` in `rune.toml`, then `[package.metadata.rune.android] min_sdk` in `Cargo.toml`,
then the manifest's `minSdkVersion`, then Rune's default 26. `abis` and `manifest` follow
the same order, so the ABI loop and the clang target match the values `rune android build`
resolves itself. A cached `rquickjs-sys` build-script directory is cleared when those
arguments change (not with an explicit `--target-dir`), in either Cargo build-directory
layout. `sccache` as `RUSTC_WRAPPER` is removed for the Android child process because
`cc` hands the NDK compiler to it. Exported values always win.

Prebuilt `.dex` files listed in `[rune-pkg.android] dex` are appended to every APK
after upstream writes it, then the APK is re-aligned and re-signed with upstream's
key; see [Shipping a prebuilt dex](#shipping-a-prebuilt-dex). Without `dex` the
APK is left exactly as upstream produced it.

The Web command produces a loadable wasm-bindgen package; the host page must provide
the canvas/application entry. The default template only boots the wasm module, so
check your app's Web host before treating `dist/web` as a runnable app. When
`wasm-opt` (Binaryen) is on `PATH`, `<lib>_bg.wasm` is then shrunk with
`wasm-opt -Oz`; without it the bindgen output is kept and only its size is reported
(`doctor --platform wasm` lists it as an optional tool).

## Install and invoke

```sh
# Install from the repository
cargo install --path tools/rune-pkg
cargo rune-pkg --version
cargo rune-pkg mac --dmg

# After publishing to crates.io
cargo install cargo-rune-pkg
```

The dmg is laid out the way mainstream macOS installers are: the app on the left, the
`/Applications` shortcut on the right, and a drag arrow between them. Finder only honours a
background picture it referenced itself, so `--dmg` mounts a temporary read-write image and
arranges it through Finder (AppleScript) before compressing — the same approach as
`create-dmg`. The first run asks for permission to control Finder; in a headless session (CI,
SSH) or if that is declined, the dmg is built with the left/right layout and no arrow, and the
log says so.

Cargo's subcommand rule: `cargo rune-pkg ...` runs `cargo-rune-pkg` from `PATH`
and passes `rune-pkg` as the first argument; this tool strips it, so running
`cargo-rune-pkg mac` directly also works. The host project needs no alias or
`[alias]` configuration.

Run from the project root; when not at the project root, pass
`--manifest-path <Cargo.toml>` (the project root is that file's parent
directory). The `rune` CLI is resolved in this order:

1. the file pointed to by `$RUNE` (if it is wrong, error out directly, no
   fallback);
2. `rune` on `PATH` (when the project pins a rev, the version is compared first
   and a mismatch is skipped);
3. a rev-cached install under the project's `target/rune-cli`;
4. when the project `Cargo.toml` pins `anomalyco/rune`, install a matching rev
   from the cargo checkout.

A project without a pin only goes through 1/2/3 and does not install.

## Initialize a project

Run in the root of any crate. When `Cargo.toml`'s `[dependencies]` has neither
`rune` nor `rune-kit`, `init` adds both, pinned to one rev, before scaffolding —
it does not refuse a crate that has not been converted yet:

```sh
cargo rune-pkg init
cargo rune-pkg init --dry-run                  # list files and dependencies that would be added
cargo rune-pkg init --rune-rev <COMMIT|TAG>    # pin a different rev
cargo rune-pkg init --force                    # overwrite generated templates (loses user edits)
```

The added rev is the latest commit of the Rune repository, resolved with
`git ls-remote` when `init` runs; without `git` or network it falls back to the rev
this release was tested with. A rev already pinned for a Rune dependency anywhere in
`Cargo.toml` (for example a target-specific `rune-update`) is reused instead, so a
project never carries two revs. An unrelated `rev` from another crate is never
reused; `--rune-rev` overrides the lookup, and is refused when it disagrees with an
existing pin. `--rune-rev` on a project that already has Rune dependencies is
reported as ignored. The edit only appends to `[dependencies]`: other keys,
comments, and tables are preserved, and rerunning adds nothing.

`init` is self-contained: every template lives in `templates/` and is compiled into
the binary, so the installed crate works without this repository or the target app's
packaging files. It reads only the target `Cargo.toml` (and an existing `rune.toml`)
for metadata and generates:

- `rune.toml`: minimal working `[bundle]` / `[android]` and `[rune-pkg.*]`
  configuration;
- `rust-toolchain.toml`: the Cargo channel Rune requires (1.99 or newer), so a
  fresh app does not resolve the pinned Rune rev with an older default toolchain;
- `packaging/{macos,windows,android,ios,web}/`: platform manifests and templates
  (the Windows manifest + `.ico` are compiled into the exe by `windows`, so no `.rc` is written);
- `assets/icon-1024.png` + `icon-256.png` + `icon.svg`, plus the `.icns`, `.ico`,
  Android mipmaps, and iOS appiconset derived from them;
- `.cargo/config.toml`: the Windows MSVC static-CRT `rustflags` and optional
  `cargo pkg*` aliases.

The default icon is an embedded rounded gradient tile (indigo to cyan) with a white geometric
R and a cyan spark; it does not depend on `sips`/`iconutil`. Replace
`assets/icon-1024.png` and run `cargo rune-pkg icons` (macOS) to regenerate the whole
set. Without `--force`, only missing files are added; `rune.toml`, icons, and platform
manifests are not overwritten. An existing `rune.toml` keeps being used as the metadata
source.

`.cargo/config.toml` is merged structurally, never regenerated: existing tables,
comments, and values are preserved. `init` only adds the missing
`-C target-feature=+crt-static` pair and missing alias keys; an existing alias always
wins, and `--force` does not rewrite this file. A `rustflags` string is rejected rather
than guessed at, because splitting it safely is impossible; a `rustflags` array that
contains a comment is likewise rejected rather than reflowed. The generated aliases cover
every generic command — including `pkg-init`, `pkg-dev`, `pkg-headless`, `pkg-inspect`,
`pkg-android-run`, and `pkg-ios-run` — and omit the app-specific `snap`/`layout`/`scenes`
shortcuts.

## Config schema

The single source of truth is `rune.toml` at the project root. Responsibilities
are fixed by table:

| Table | Read by | Responsibility |
|---|---|---|
| `[bundle]` | `rune bundle` | upstream fields such as package name/bin/id/format/icon; this tool takes `name`, `bin`, `out_dir`, and exports `min_macos` as `MACOSX_DEPLOYMENT_TARGET` for `mac` when unset |
| `[android]` | `rune android build` | upstream fields such as manifest/res/ABI; `rune-pkg` reads `abis`, `manifest`, and `min_sdk` (falling back to `[package.metadata.rune.android]` in `Cargo.toml`) for the ABI loop and the bindgen target |
| `[rune-pkg]` | `cargo-rune-pkg` | platform orchestration |
| `[rune-pkg.*]` | `cargo-rune-pkg` | project glue (templates, icons, verification, local dev defaults) |

### `[rune-pkg]`

| Key | Default | Meaning |
|---|---|---|
| `all` | `["mac","windows","android","ios"]` | the platforms and order for `cargo rune-pkg all`; accepts `mac/windows/android/ios/linux/wasm` (`web` is an alias of `wasm`). Linux and Web are opt-in because they need extra toolchains and the wasm build is slow |

### `[rune-pkg.ios]`

| Key | Default |
|---|---|
| `template` | `packaging/ios` (the whole directory is copied recursively) |
| `min` | `16.0` (written to `IPHONEOS_DEPLOYMENT_TARGET`) |

### `[rune-pkg.web]`

| Key | Default |
|---|---|
| `template` | `packaging/web/index.html` |
| `fonts` | `packaging/web/fonts` (skipped when the directory does not exist) |

The template's `./%LIB%.js` entry (or the legacy `./ander.js`) is replaced with
`./<lib>.js`.

### `[rune-pkg.icons]`

| Key | Default | Purpose |
|---|---|---|
| `source` | `assets/icon-1024.png` | the 1024 px icon source |
| `mac` | `packaging/macos/AppIcon.icns` | `icons` output |
| `android` | `packaging/android/res` | mipmap root for `icons` |
| `ios` | `packaging/ios/AppIcon.appiconset` | 1024 output for `icons` |
| `runtime` | `assets/icon-256.png` | runtime icon |

### `[rune-pkg.windows]`

| Key | Default | Notes |
|---|---|---|
| `icon` | empty → `packaging/windows/<bin>.ico` | shared by packaging and `icons` |
| `manifest` | empty → `packaging/windows/<bin>.manifest` | embedded into the exe as a `.res` together with the icon at build time (see below) |

`windows` writes `icon` + `manifest` in the Microsoft `.res` binary format to
`target/<triple>/<profile>/<bin>.res` (`win_res`, zero-dependency, accepted by both
`lld-link`/`link.exe`) before every build, then injects it with
`cargo (xwin) rustc --bin <bin> -- -C link-arg=<bin>.res`: the link argument applies only to
the final bin link, so the exe carries `RT_GROUP_ICON`/`RT_MANIFEST` at **link time**,
satisfying the `check_windows_bin` byte comparison of `rune bundle` — so cross-packaging on
macOS/Linux no longer needs `rc.exe`/`llvm-rc` or a project-owned `build.rs`, and there is
no need to rewrite `RUSTFLAGS` (the rustflags in the project's `.cargo/config.toml` still
apply as usual). **Do not** put the `.res` into global `RUSTFLAGS`: that would also link it
into cdylibs produced by dependencies (e.g. rten's `cdylib`), and lld-link reports
`duplicate resource`. The command **always** runs one cargo build (cargo decides freshness
itself; an unchanged build passes in no time), so a stale exe is never packaged when
dependencies/build scripts change; an explicit `--bin-path` is treated as an external
artifact — validated only, never built.

The resource IDs in the `.res` are a fixed contract (matching upstream
`rune-update::win_install::resources`): both `RT_GROUP_ICON` and `RT_MANIFEST` are named
**1**, and each `RT_ICON` frame uses its own index 1..n (sharing one ID makes lld-link
report `duplicate resource`). Therefore **on the app side a single
`rune::set_app_icon_resource(1)` is all the window/taskbar icon needs** — Rune does not
read the exe icon automatically; without the call it falls back to the system default
icon; icon group 1 is the one Explorer shows for the packaged exe.

When cross-compiling (`cargo-xwin`), the cc builds of C dependencies such as ring need
`llvm-ar`: the command discovers and injects it automatically in the order of the exported
`AR_x86_64_pc_windows_msvc`/`AR` → `llvm-ar` on PATH → the rustup toolchain's own
`<toolchain>/lib/rustlib/<host>/bin/llvm-ar`, with no manual export needed.

### `[rune-pkg.android]`

| Key | Default | Meaning |
|---|---|---|
| `sources` | `[]` | Kotlin or Java the APK needs beyond Rune's own host: directories or files compiled into `classes.dex`; paths are relative to the project root |
| `strip` | empty | how much debug information to drop from native libraries in release APKs: `none`, `debuginfo`, or `symbols`; empty keeps Rune's default. A `--strip` or `--keep-debug-symbols` on the command line wins |
| `compress_native_libs` | `false` | compress `.so` and `classes*.dex` inside release APKs (smaller download; the system extracts native libraries on install). A `--compress-native-libs` or `--compact` on the command line wins |
| `dex` | `[]` | prebuilt `.dex` files to add to every APK, in order, as `classes2.dex`, `classes3.dex`, …; paths are relative to the project root. See [Shipping a prebuilt dex](#shipping-a-prebuilt-dex) |

Nothing here is required: with no `[rune-pkg.android]` table, `cargo rune-pkg
android` builds exactly the APK `rune android build` would. Set a key only when
the default does not fit — `sources` for Kotlin the app must ship, `dex` for
bytecode you already have, and the two release switches for smaller artifacts.

#### Shipping a prebuilt dex

`rune android build` compiles Kotlin and Java but has no way to take a `.dex`
you already have. Declare it under `dex` and `cargo rune-pkg android` adds it to
each APK after upstream writes it:

```toml
[rune-pkg.android]
dex = ["api/host-api.dex", "api/third-party.dex"]
```

The files go into the APK in the order listed, numbered after Rune's own
`classes.dex`, and land in the app's class loader — where code loaded from an
APK expects to find them. Typical uses are a host API that JAR plugins extend
(a base class they `extend`, compiled into the app) and libraries only published
as dex.

The injection appends to the archive in place, so every entry Rune wrote stays
byte-identical, then re-aligns the APK and signs it with the same key `rune
android build` used: the `RUNE_ANDROID_KEYSTORE`/`_STORE_PASS`/`_KEY_ALIAS`/
`_KEY_PASS` variables when set, otherwise Rune's generated debug keystore. The
`.idsig` Rune wrote next to the APK is removed, since it describes the
pre-injection bytes.

Projects that do not set `dex` are unaffected: the APK is exactly what Rune
produced, and no SDK tool runs beyond upstream's own.

A configured file that is missing, or one named like `classes.dex`, fails before
the native build starts rather than minutes later. Injection needs `jar` from the
JDK and `zipalign`/`apksigner` from SDK build-tools — the same JDK and SDK
`rune android build` already requires, so there is nothing extra to install.

### `[rune-pkg.linux]`

| Key | Default | Notes |
|---|---|---|
| `id` | `[bundle].id` with the last segment dropped (`dev.ander.app` → `dev.ander`) | Linux app id; WSLg truncates dotted `.desktop` names to their last segment |
| `category` | `Utility` (FreeDesktop category) | |

Icons are upstream's: list PNG/SVG files in rune.toml's `[bundle.linux].icons` to stage them into
`usr/share/icons/hicolor/<W>x<H>/apps/` (and `scalable/apps/` for SVG); rune-pkg no longer passes
`--icon` for Linux. Debian `Depends` / `Recommends` go in `[bundle.deb]` (`depends`, `recommends`).

### `[rune-pkg.dev]`

Defaults for the local debug commands (`dev`, `ios run`, `android run`, `headless`
reads only `[rune-pkg.verify]`).

| Key | Default | Meaning |
|---|---|---|
| `sim` | empty | simulator name or udid for `ios run`; empty means the booted simulator, else the first iPhone |
| `avd` | empty | AVD that `android run` boots when no device is online; empty means it stops and asks for `--avd` |
| `inspect_port` | `9229` | loopback port for the mobile `--inspect` tunnel; must be `1..=65535` |

### `[rune-pkg.verify]`

| Key | Default | Meaning |
|---|---|---|
| `scenes` | `[]` | when empty, `verify` only runs `cargo test --workspace` |
| `size` | `1120x736` | headless snapshot size |
| `golden` | empty | directory holding `<scene>.png`; empty disables the pixel check |

The golden check compares each headless snapshot byte for byte with
`<golden>/<scene>.png`; a missing or changed file fails `verify`.
`cargo rune-pkg verify --bless` rewrites the goldens and then passes.
Snapshots land in `target/rune-pkg/verify/<scene>.png`, not the shared temp directory.

**Validation rules**: unknown tables, unknown keys, misspelled platform names,
and an invalid `size` anywhere under `[rune-pkg*]` all error out at load time
with a line number; legacy flat keys (such as `ios_template`) prompt a migration
to the new table. Unknown fields in the upstream `[bundle]` / `[android]` are
still handled by Rune itself; this tool does not overstep.

## Artifact layout

### Directories

`<out>` defaults to `[bundle] out_dir`, falling back to `dist`;
`-o/--out-dir` overrides `<out>` for a single run. Every platform lands in its
own subdirectory and never overwrites another:

```text
<out>/
├── manifest.json           # summary written by `all`; single-platform runs leave it alone
├── mac/
│   ├── <Name>.app
│   ├── <bin>-macos-<arch>.dmg
│   └── manifest.json
├── windows/                 # zip + setup.exe
├── linux/                   # deb
├── ios/
│   ├── <Name>.xcframework      # without xcodebuild: lib/<sdk>/
│   ├── Template/               # a full-directory copy of the [rune-pkg.ios] template
│   ├── VERSION.txt
│   ├── <Name>-ios.zip
│   └── manifest.json
├── android/
└── web/
    ├── index.html
    ├── <lib>.js
    ├── <lib>_bg.wasm
    ├── fonts/                  # optional, copied from [rune-pkg.web].fonts
    └── manifest.json
```

- File names within a platform keep the Rune upstream / OS conventions (`.app`,
  Debian's `<package>_<version>_<arch>.deb`, the APK ABI names, and so on),
  because renaming them breaks installers and signing; rune-pkg guarantees
  **stable directories + manifest indexing**.
- `--dry-run` creates no directories and writes no manifests; they are written
  only after a real build succeeds.
- Each platform command rebuilds that platform directory's `manifest.json` (listing
  top-level files/directories with recursive byte counts). `all` additionally writes
  `<out>/manifest.json` summarizing the platforms that succeeded in that run; a
  single-platform command never replaces that aggregate with a one-entry summary.
- Manifests are deterministic JSON (sorted by file name, no timestamps), so they
  work directly with CI caching/diffing; consumers only change code when
  `schema` changes.

`<out>/<platform>/manifest.json`:

```json
{
  "schema": 1,
  "package": "ander",
  "version": "0.1.0",
  "platform": "mac",
  "profile": "release",
  "path": "mac",
  "artifacts": [
    {"path": "Ander.app", "bytes": 34603008},
    {"path": "ander-macos-x86_64.dmg", "bytes": 20234240}
  ]
}
```

`<out>/manifest.json`:

```json
{
  "schema": 1,
  "package": "ander",
  "version": "0.1.0",
  "platforms": [
    {
      "platform": "mac",
      "profile": "release",
      "path": "mac",
      "artifacts": [
        {"path": "Ander.app", "bytes": 34603008},
        {"path": "ander-macos-x86_64.dmg", "bytes": 20234240}
      ]
    }
  ]
}
```

`artifacts[].path` is relative to the platform directory; `platforms[].path` is
relative to `<out>`. For directory artifacts (`.app`, `.xcframework`), `bytes` is
the recursive sum.

### Artifact sizes

`cargo rune-pkg size [-o DIR]` prints `[profile.release]` and the per-platform
sizes under `<out>/` (or `DIR`); it warns when `strip` is missing. Release optimization still
belongs to the app's `Cargo.toml` (recommended: `strip = "symbols"`,
`lto = "thin"`, `codegen-units = 1`, `panic = "abort"`); this tool injects
nothing and never quietly changes the profile.

## Profile and debug

| Platform | release (default) | `--debug` |
|---|---|---|
| macOS / Windows / Linux | `rune bundle` | `rune bundle --debug` |
| ios | `cargo build --release` | `cargo build` (directory switches to `debug/`) |
| android | `rune android build --release` | omit `--release` (upstream has no `--debug`) |
| web (wasm) | `cargo build --release` | `cargo build` |

Passing both `--release` and `--debug` in the same command is an error.
`--dry-run` prints each step as `+ …` with shell quoting and each path it would
write as `would write: …`; it creates no directories, writes no manifests, and
never installs the rune CLI (point `RUNE` at one, or install it once first). It
still loads the project config, and Android's upstream dry-run also validates
`kotlinc`.

## Project commands

Platform commands and their artifacts are in [Platform coverage](#platform-coverage).
The remaining commands operate on the project as a whole:

| Command | Description |
|---|---|
| `all [--platform LIST]` | runs `[rune-pkg] all` (or the given platforms) in order; a single failure does not block the rest |
| `init [--force] [--dry-run]` | generates `rune.toml`, `packaging/`, and default icons in the app crate root; existing files are skipped by default |
| `icons [--dry-run]` | generates per-platform icons from `[rune-pkg.icons] source` (needs macOS tools) |
| `version [X.Y.Z] [--dry-run]` | query the version / sync Cargo.toml, iOS, and Android manifests |
| `verify [--bless] [--dry-run]` | `cargo test --workspace` plus configured headless scenes; `--bless` rewrites golden PNGs |
| `size [-o DIR]` | release profile and artifact sizes |
| `doctor [--platform LIST] [--strict]` | read-only preflight for external tools; `--strict` exits non-zero when a required tool is missing |
| `dev [--inspect] [--dry-run] [rune dev flags…]` | host run loop through `rune dev`; `--inspect` sets `RUNE_INSPECT_SOCKET` and records a session |
| `headless [--scene NAME…] [--theme auto\|light\|dark] [--size WxH] [--list] [--baseline DIR]` | renders scenes offscreen to `<out>/headless/<scene>-<theme>.{png,json}`; `--baseline` (a previous `-o` root or its `headless/` directory) fails on any byte difference |
| `inspect [--session KEY] [--socket ENDPOINT] <subcommand…>` | queries a recorded dev session through `rune inspect` |
| `ios run [-o DIR] [--device NAME\|UDID\|booted] [--inspect] [--logs] [--watch] [--screenshot PNG] [--settle SECS]` | builds a simulator `.app`, launches it with `simctl`, and optionally saves the rendered frame (`simctl io … screenshot`) after `--settle` seconds (default 1.5) |
| `android run [-o DIR] [--device ID] [--avd NAME] [--inspect] [--logs] [--watch] [--screenshot PNG] [--settle SECS]` | builds, installs, and launches on an emulator or device through `rune android run`, optionally saving the frame with `adb exec-out screencap -p`; `--inspect` patches a debuggable copy of `[android] manifest` under `<out>/android/`, because Rune only forwards the inspect Intent extra to a debuggable APK |

`android run` picks the single online device, or boots `--avd`/`[rune-pkg.dev] avd`
when none is online; an explicit `--device`/`--serial` must already appear in
`adb devices`, so a typo fails before any build.

`--screenshot PNG` on `android run`/`ios run` captures after each launch (`--watch`
included), and `--settle SECS` delays the capture for a first frame or a network
fetch. It needs no device-side file and no shell redirect, so the path is safe on
every host. When `Cargo.lock` contains `bindgen`, Android and iOS builds also get
a host `LIBCLANG_PATH` (Xcode or `llvm-config`) and `BINDGEN_EXTRA_CLANG_ARGS`
(the selected NDK ABI sysroot, or the Apple SDK); exported values win, and
multi-ABI Android builds run one invocation per ABI so each gets its own target flags.

Every command that compiles accepts `-F/--features` and `--no-default-features`;
every command that runs tools or writes files accepts `--dry-run`. Packaging
commands (`mac windows linux android ios wasm all`) build release and accept
`--debug`; run commands (`ios run`, `android run`, `headless`) build debug and
accept `--release`; `verify` is debug-only; `dev` rejects both (`rune dev` builds
debug). `-o/--out-dir` is the artifact root: `<out>/<platform>/` for packaging,
`<out>/<kind>/` (`ios`, `android`, `headless`) for debug commands, with sessions
always under `target/dev/sessions/`. `-h/--help` on any command path (including
`ios run`) prints that command's page; unknown flags are errors naming the page.
On Intel hosts whose toolchain no longer ships `x86_64-apple-ios-sim`, `ios run` builds
`x86_64-apple-ios` and the simulator runs it; `--inspect` on Android always needs a debug
build (Rune refuses the listener in a release build).
Exit code `0` on success, `1` on any failure; errors are written to stderr.

## Preflight

```sh
cargo rune-pkg doctor
cargo rune-pkg doctor --platform mac,wasm --strict
```

`doctor` is read-only. It checks the host tools, Rust targets, SDK environment
variables, and the platform-specific binaries above against the platforms in
`[rune-pkg] all` (or the `--platform` list), then prints the exact command that
fixes each missing item. It never installs anything: Xcode, the Android SDK/NDK,
the JDK, and system linkers are large, OS-specific, and sometimes license-gated.
Silently installing them would be surprising and would not reproduce on another
machine. Cargo-managed tools are one copy-paste command away, so the hint is
enough. Use `--strict` in CI to fail on missing prerequisites.

Android rows cover **every** ABI listed in `[android] abis` (each one is a rustup
target `rune android build` needs, and a multi-ABI release builds them one by one —
a missing target used to surface only after the first ABI had compiled for tens of
minutes). `android` and `windows` now also check the targets before building and
fail immediately with the exact `rustup target add <triple>` line. Windows cross
builds additionally list `llvm-ar` (see above).

## Development

```sh
cargo test --manifest-path tools/rune-pkg/Cargo.toml
cargo clippy --manifest-path tools/rune-pkg/Cargo.toml --all-targets -- -D warnings
cargo install --path tools/rune-pkg --root /tmp/rune-pkg
/tmp/rune-pkg/bin/cargo-rune-pkg --help
```

`Cargo.toml` turns on clippy's `all` and `pedantic` groups (plus `forbid(unsafe_code)`);
`too_many_lines` is allowed because the flagged functions are linear flag-parsing/argv
builders. CI runs `clippy -D warnings`, so a new pedantic finding fails the build.

## Non-goals

- Does not reimplement `rune bundle`'s signing/notarization/MSIX/AppImage logic;
  unknown arguments are passed through unchanged.
- `init` only generates default templates and provides replacement points; the
  packaging stage never guesses the project template, and a missing directory or
  icon errors out on the relevant platform.
- Does not package in parallel: cargo's global lock makes parallel builds wait on
  each other.
- Does not generate SBOMs, checksums, or timestamps; the manifest only describes
  this run's files and byte counts.
