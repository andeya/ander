# rune-dist (usage in this repository)

`rune-dist` is a standalone Cargo subcommand crate (package `cargo-rune-dist`,
binary `cargo-rune-dist`). The full configuration/artifact specification lives in
[the rune-dist repository](https://github.com/andeya/rune-dist); this document only records
how this repository wires it in.

## Running

```sh
cargo install --path ../rune-dist     # afterwards, use `cargo rune-dist ...` in any project
cargo dist                               # repo alias: cargo rune-dist
cargo dist mac --dmg
cargo dist linux             # Linux deb; native or automatic zigbuild
cargo dist wasm              # Web (wasm32) package under dist/web/
cargo dist init              # new app: generate rune.toml + packaging/ + .cargo/config.toml + icons
cargo dist dev               # host run loop (rune dev); --inspect records an inspect session
cargo dist headless --scene home --theme light -o target/dev/hl   # PNG + layout tree
cargo dist ios run --logs    # build and launch the simulator .app
cargo dist android run --avd Pixel --logs                          # build, install, launch, logcat
cargo dist inspect hello     # query the latest dev session through `rune inspect`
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

`cargo rune-dist` is resolved by Cargo, which looks up `cargo-rune-dist` on the PATH,
passes `rune-dist` as an argument, and the tool strips it off. The `cargo dist*`
aliases in this repository are only a development-time shortcut; they are not part
of the installed invocation.

`cargo dist wasm` produces a loadable wasm-bindgen package. The checked-in
`packaging/web/index.html` only boots the wasm module and does not create a canvas
or application entry yet, so `dist/web/` is not a runnable UI until a Web host is
wired in. When `wasm-opt` (Binaryen) is on `PATH`, `<lib>_bg.wasm` is then shrunk
with `wasm-opt -Oz` (23.7 MB → 21.7 MB on the current app); without it the bindgen
output is kept and only its size is reported.

`cargo rune-dist init` is scaffolding, not a packaging step: it generates a minimal
`rune.toml`, a `packaging/` directory, `.cargo/config.toml` (Windows static CRT plus
optional `cargo dist*` aliases), `rust-toolchain.toml` pinned to the Cargo channel Rune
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
cargo rune-dist doctor
cargo rune-dist doctor --platform mac,wasm --strict
```

`cargo rune-dist doctor` is a read-only preflight: it checks the host and
platform-specific tools for the platforms in `[rune-dist] all` (or the `--platform`
list) and prints an install hint for each missing item. It never installs anything.
Use `--strict` in CI to fail when a required tool is missing.

## Configuration in this repository

```toml
[bundle]
name = "Ander"
bin = "ander"
out_dir = "dist"

[rune-dist]
# Linux and Web are opt-in: add "linux" / "wasm" when their toolchains are available.
all = ["mac", "windows", "android", "ios"]

[rune-dist.icons]
source = "assets/icon-1024.png"

[rune-dist.windows]
icon = "packaging/windows/ander.ico"
manifest = "packaging/windows/ander.manifest"

[rune-dist.verify]
scenes = ["home", "settings", "rent"]

[rune-dist.ios]
template = "packaging/ios"       # default; may be omitted
min = "16.0"

[rune-dist.dev]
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
new builds land in the platform subdirectories. `cargo dist size` lists the size of
each of these directories. `dist/manifest.json` is the summary written by
`cargo dist all`; a single-platform command updates only its own
`<platform>/manifest.json` and leaves the aggregate alone.

## Boundaries of the platform scripts

- `[bundle]` / `[android]` belong to the official Rune CLI; rune-dist only reads
  `name`, `bin`, `out_dir`, `min_macos`, and `[android]` `abis`/`manifest`/`min_sdk`
  (the ABI loop and the bindgen clang target need them before `rune android build`
  resolves the same values itself).
- Filenames inside each platform keep the upstream convention; rune-dist does not
  rename `.app`, `.deb`, or `.apk` files, to avoid breaking signatures and
  installers.
- Unknown keys under `[rune-dist]` make packaging fail at configuration load time,
  to avoid a silent fallback to defaults after a typo.
- `--dry-run` prints each step as `+ …` (quoted like the real command) and each
  path it would write as `would write: …`; it creates no directories, writes no
  manifests, and never installs the rune CLI.
