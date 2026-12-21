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
| Android | `android [--abi ABI]` | `android/*.apk` | SDK/NDK/JDK, rustup Android targets, and Kotlin from `KOTLIN_HOME` or Android Studio |
| Web (wasm32) | `wasm` (config alias `web`) | `web/index.html`, `<lib>.js`, `<lib>_bg.wasm`, optional `fonts/` | rustup `wasm32-unknown-unknown` and a `wasm-bindgen-cli` matching `Cargo.lock` |

`ios` and `wasm` forward `-F`/`--features`, `--features=...`, and
`--no-default-features` to their `cargo build`, preserving order and comma lists.

The Web command produces a loadable wasm-bindgen package; the host page must provide
the canvas/application entry. The default template only boots the wasm module, so
check your app's Web host before treating `dist/web` as a runnable app.

## Install and invoke

```sh
# Install from the repository
cargo install --path tools/rune-pkg
cargo rune-pkg --version
cargo rune-pkg mac --dmg

# After publishing to crates.io
cargo install cargo-rune-pkg
```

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
- `packaging/{macos,windows,android,ios,web}/`: platform manifests, templates,
  and the Windows `.rc`;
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
contains a comment is likewise rejected rather than reflowed. The generated aliases omit
`pkg-init` (init is one-time; use `cargo pkg init` or `cargo rune-pkg init`) and the
app-specific `snap`/`layout`/`scenes` shortcuts.

## Config schema

The single source of truth is `rune.toml` at the project root. Responsibilities
are fixed by table:

| Table | Read by | Responsibility |
|---|---|---|
| `[bundle]` | `rune bundle` | upstream fields such as package name/bin/id/format/icon; this tool only takes `name`, `bin`, `out_dir` |
| `[android]` | `rune android build` | upstream fields such as manifest/res/ABI |
| `[rune-pkg]` | `cargo-rune-pkg` | platform orchestration |
| `[rune-pkg.*]` | `cargo-rune-pkg` | project glue (templates, icons, verification) |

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
| `manifest` | empty → `packaging/windows/<bin>.manifest` | the embedded exe manifest is checked only when the file exists |

### `[rune-pkg.android]`

| Key | Default | Meaning |
|---|---|---|
| `sources` | `[]` | extra Kotlin source roots or files, each forwarded as `rune android build --source <path>`; paths are relative to the project root |

### `[rune-pkg.linux]`

| Key | Default | Notes |
|---|---|---|
| `id` | `[bundle].id` with the last segment dropped (`dev.ander.app` → `dev.ander`) | Linux app id; WSLg truncates dotted `.desktop` names to their last segment |
| `icon` | `assets/icon.svg` | |
| `category` | `Utility` (FreeDesktop category) | |

### `[rune-pkg.verify]`

| Key | Default | Meaning |
|---|---|---|
| `scenes` | `[]` | when empty, `verify` only runs `cargo test --workspace` |
| `size` | `1120x736` | headless snapshot size |
| `golden` | empty | directory holding `<scene>.png`; empty disables the pixel check |

The golden check compares each headless snapshot byte for byte with
`<golden>/<scene>.png`; a missing or changed file fails `verify`.
`cargo rune-pkg verify --bless` rewrites the goldens and then passes.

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
`--dry-run` only prints the commands and paths that would run; it creates no
directories and writes no manifests. It still loads the project config, and
Android's upstream dry-run also validates `kotlinc`.

## Project commands

Platform commands and their artifacts are in [Platform coverage](#platform-coverage).
The remaining commands operate on the project as a whole:

| Command | Description |
|---|---|
| `all` | runs `[rune-pkg] all` in order; a single failure does not block the rest |
| `init [--force] [--dry-run]` | generates `rune.toml`, `packaging/`, and default icons in the app crate root; existing files are skipped by default |
| `icons` | generates per-platform icons from `[rune-pkg.icons] source` (needs macOS tools; takes no arguments) |
| `version [X.Y.Z]` | query the version / sync Cargo.toml, iOS, and Android manifests |
| `verify [--bless]` | `cargo test --workspace` plus configured headless scenes; `--bless` rewrites golden PNGs |
| `size [-o DIR]` | release profile and artifact sizes |
| `doctor [--platform LIST] [--strict]` | read-only preflight for external tools; `--strict` exits non-zero when a required tool is missing |

Platform commands accept `[-o DIR] [--debug] [--dry-run]`; `size` accepts only
`-o/--out-dir`; `icons` rejects every argument and `verify` accepts only `--bless`. Exit code `0` on
success, `1` on any failure; errors are written to stderr.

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

## Development

```sh
cargo test --manifest-path tools/rune-pkg/Cargo.toml
cargo clippy --manifest-path tools/rune-pkg/Cargo.toml --all-targets -- -D warnings
cargo install --path tools/rune-pkg --root /tmp/rune-pkg
/tmp/rune-pkg/bin/cargo-rune-pkg --help
```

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
