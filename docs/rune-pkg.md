# rune-pkg (usage in this repository)

`tools/rune-pkg` is a standalone Cargo subcommand crate (package `cargo-rune-pkg`,
binary `cargo-rune-pkg`). The full configuration/artifact specification lives in
[tools/rune-pkg/README.md](../tools/rune-pkg/README.md); this document only records
how this repository wires it in.

## Running

```sh
cargo install --path tools/rune-pkg     # afterwards, use `cargo rune-pkg ...` in any project
cargo pkg                               # repo alias: cargo run --manifest-path tools/rune-pkg/Cargo.toml --
cargo pkg mac --dmg
cargo pkg linux             # Linux deb; native or automatic zigbuild
cargo pkg wasm              # Web (wasm32) package under dist/web/
cargo pkg init              # new app: generate rune.toml + packaging/ + .cargo/config.toml + icons
cargo pkg dev               # host run loop (rune dev); --inspect records an inspect session
cargo pkg headless --scene home --theme light -o target/dev/hl   # PNG + layout tree
cargo pkg ios run --logs    # build and launch the simulator .app
cargo pkg android run --avd Pixel --logs                          # build, install, launch, logcat
cargo pkg inspect hello     # query the latest dev session through `rune inspect`
```

`android run --inspect` builds a debug APK and passes a debuggable copy of
`[android] manifest` from `<out>/android/` (the project manifest is never edited): Rune
forwards its inspect Intent extra only to debuggable APKs. `inspect` reads the latest
session record under `target/dev/`; the app must still be running.

Packaging commands build release by default; the run commands (`ios run`,
`android run`, `headless`) build debug by default and accept `--release`.
`-o/--out-dir` is the artifact root: `<out>/<platform>/` for packaging and
`<out>/<kind>/` for debug output (`target/dev/` by default). Sessions,
`target/dev/latest`, and the host inspect socket always live under `target/dev/`
and never inside an artifact directory. Every command that runs tools or writes
files accepts `--dry-run`; `-h/--help` after a command path prints that command's
page.

`cargo rune-pkg` is resolved by Cargo, which looks up `cargo-rune-pkg` on the PATH,
passes `rune-pkg` as an argument, and the tool strips it off. The `cargo pkg*`
aliases in this repository are only a development-time shortcut; they are not part
of the installed invocation.

`cargo pkg wasm` produces a loadable wasm-bindgen package. The checked-in
`packaging/web/index.html` only boots the wasm module and does not create a canvas
or application entry yet, so `dist/web/` is not a runnable UI until a Web host is
wired in. When `wasm-opt` (Binaryen) is on `PATH`, `<lib>_bg.wasm` is then shrunk
with `wasm-opt -Oz` (23.7 MB → 21.7 MB on the current app); without it the bindgen
output is kept and only its size is reported.

`cargo rune-pkg init` is scaffolding, not a packaging step: it generates a minimal
`rune.toml`, a `packaging/` directory, `.cargo/config.toml` (Windows static CRT plus
optional `cargo pkg*` aliases), `rust-toolchain.toml` pinned to the Cargo channel Rune
requires, and a set of replaceable default icons at the root of a  Rune application
crate. A crate without `rune`/`rune-kit` in `[dependencies]` gets both added instead
of being rejected: pinned to the latest Rune commit (`git ls-remote`,
falling back to the release-tested rev offline), or to an existing `anomalyco/rune`
pin so one project never carries two revs; `--rune-rev` overrides. The edit is
append-only and reruns add nothing. Existing
files are not overwritten by default; `--force` rewrites generated templates.
`.cargo/config.toml` is merged instead: existing tables, comments, and values are
preserved, and only missing rustflags/alias entries are added. All templates are
embedded in the crate, so `init` is self-contained and works from an installed binary.

## Preflight

```sh
cargo rune-pkg doctor
cargo rune-pkg doctor --platform mac,wasm --strict
```

`cargo rune-pkg doctor` is a read-only preflight: it checks the host and
platform-specific tools for the platforms in `[rune-pkg] all` (or the `--platform`
list) and prints an install hint for each missing item. It never installs anything.
Use `--strict` in CI to fail when a required tool is missing.

## Configuration in this repository

```toml
[bundle]
name = "Ander"
bin = "ander"
out_dir = "dist"

[rune-pkg]
# Linux and Web are opt-in: add "linux" / "wasm" when their toolchains are available.
all = ["mac", "windows", "android", "ios"]

[rune-pkg.icons]
source = "assets/icon-1024.png"

[rune-pkg.windows]
icon = "packaging/windows/ander.ico"
manifest = "packaging/windows/ander.manifest"

[rune-pkg.verify]
scenes = ["home", "settings", "rent"]

[rune-pkg.ios]
template = "packaging/ios"       # default; may be omitted
min = "16.0"

[rune-pkg.dev]
sim = "iPhone 14"                # optional: ios run default simulator
avd = "Pixel"                    # optional: AVD that android run boots
inspect_port = 9229              # optional: loopback port for --inspect
```

`[bundle] out_dir` is the artifact root for all platforms; the actual layout is
fixed:

```text
dist/
  manifest.json
  mac/      Ander.app, ander-macos-x86_64.dmg, manifest.json
  windows/  ander-windows-x86_64.zip, ...-setup.exe, manifest.json
  linux/    ander_0.1.0_amd64.deb, manifest.json
  ios/      Ander.xcframework, Template, Ander-ios.zip, manifest.json
  android/  ander-arm64-v8a.apk, manifest.json
  web/      index.html, ander.js, ander_bg.wasm, fonts/, manifest.json
```

Artifacts written directly under `dist/` by older versions are not moved or deleted;
new builds land in the platform subdirectories. `cargo pkg size` lists the size of
each of these directories. `dist/manifest.json` is the summary written by
`cargo pkg all`; a single-platform command updates only its own
`<platform>/manifest.json` and leaves the aggregate alone.

## Boundaries of the platform scripts

- `[bundle]` / `[android]` belong to the official Rune CLI; rune-pkg only reads
  `name`, `bin`, `out_dir`, `min_macos`, and `[android]` `abis`/`manifest`/`min_sdk`
  (the ABI loop and the bindgen clang target need them before `rune android build`
  resolves the same values itself).
- Filenames inside each platform keep the upstream convention; rune-pkg does not
  rename `.app`, `.deb`, or `.apk` files, to avoid breaking signatures and
  installers.
- Unknown keys under `[rune-pkg]` make packaging fail at configuration load time,
  to avoid a silent fallback to defaults after a typo.
- `--dry-run` prints each step as `+ …` (quoted like the real command) and each
  path it would write as `would write: …`; it creates no directories, writes no
  manifests, and never installs the rune CLI.
