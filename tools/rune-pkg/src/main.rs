//! `cargo pkg` 的实现：把各平台的打包、图标与版本号收敛到一个入口。
//!
//! 打包本体交给 Rune 官方 CLI（`rune bundle` / `rune android build`）：它由 Rune 上游维护，
//! 产物自带 sha256/blake3 收据，并覆盖 dmg、Windows 安装器、Linux 包。这里只做三件事：
//! 定位（必要时安装）与依赖同 rev 的 `rune`、补齐本机工具链环境、维护版本号唯一来源。
//! iOS 上游没有对应命令，由本文件直接交叉编译两个目标并组装 xcframework。

mod all;
mod android;
mod cli;
mod config;
mod icons;
mod ios;
mod linux;
mod mac;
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
    pub(crate) use crate::icons::*;
    pub(crate) use crate::ios::*;
    pub(crate) use crate::linux::*;
    pub(crate) use crate::mac::*;
    pub(crate) use crate::process::*;
    pub(crate) use crate::rune::*;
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
    // args_os + lossy：Windows 上带旧代码页字符的路径不该让工具直接 panic。
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let cwd = env::current_dir().map_err(|e| format!("取当前目录失败: {e}"))?;
    let (args, manifest) = extract_global_args(&args, &cwd)?;
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("rune-pkg {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    // 任何子命令后面跟 -h/--help 都印这份说明，而不是把 --help 当成下游参数。
    if args.iter().any(|a| a == "-h" || a == "--help") {
        usage();
        return Ok(());
    }
    let root = discover_root(&cwd, manifest.as_deref())?;
    let root = root.as_path();
    // 不带子命令时给用法，不当错误：开发者敲 `cargo pkg` 就是在找入口。
    let Some((cmd, rest)) = args.split_first() else {
        usage();
        return Ok(());
    };

    match cmd.as_str() {
        "all" => all(root, rest),
        "mac" => mac(root, rest),
        "android" => android(root, rest),
        "ios" => ios(root, rest),
        "windows" => windows(root, rest),
        "linux" => linux(root, rest),
        "wasm" => wasm(root, rest),
        "icons" => icons(root),
        "version" => version(root, rest),
        "verify" => verify(root),
        "size" => size(root),
        "-h" | "--help" | "help" => {
            usage();
            Ok(())
        }
        other => Err(format!("未知子命令 `{other}`（cargo pkg --help 看用法）")),
    }
}

pub(crate) fn usage() {
    print!(
        "\
cargo pkg — Rune 应用多平台打包入口（转发给 Rune 官方 CLI）

在项目根运行，或加 --manifest-path <Cargo.toml>；rune 依次取 $RUNE、PATH、
项目内按 rev 安装的副本。所有平台同一套开关：默认 release，--debug 打调试版，
--dry-run 只打印计划（不构建、不读产物、不查工具链），-o/--out-dir 改输出目录。

  cargo pkg mac     [--dmg] [-o DIR]             .app；--dmg 另出拖拽安装的 dmg
  cargo pkg windows [--target TRIPLE] [-o DIR]   exe / zip / setup.exe（缺 exe 时自动交叉编译）
  cargo pkg linux   [--target TRIPLE] [-o DIR]   deb；Linux 本机直跑，跨平台需 zig
  cargo pkg android [--abi ABI] [-o DIR]         APK（ABI 等默认取 rune.toml）
  cargo pkg ios     [-o DIR]                     静态库 + Xcode 模板 + zip
  cargo pkg wasm    [-o DIR]                     dist/web（wasm-bindgen 包，宿主未接）
  cargo pkg all                                  按 [rune-pkg] all 依次打，一个失败不影响其余
  cargo pkg version [X.Y.Z]                      不带参数查版本，带参数同步各平台清单
  cargo pkg icons                                重生成各平台图标（需 macOS）
  cargo pkg verify                               跑测试 + [rune-pkg] 配置的无头场景
  cargo pkg size                                 报告 release profile 与 dist/ 各产物体积

日常用快捷命令，等价于上面的参数组合：
  cargo pkg-mac        cargo pkg mac --dmg
  cargo pkg-win        cargo pkg windows
  cargo pkg-linux      cargo pkg linux
  cargo pkg-android    cargo pkg android
  cargo pkg-ios        cargo pkg ios
  cargo pkg-wasm       cargo pkg wasm
  cargo pkg-all        cargo pkg all

维护：cargo pkg-version / cargo pkg-icons / cargo pkg-verify

平台依赖：macOS 要 Xcode 命令行工具（dmg 用 hdiutil）；iOS 要 macOS + rustup 的
iOS 目标；Android 要 SDK/NDK + JDK；Windows 交叉编译要 cargo-xwin；Linux 在 Linux
主机上直跑，跨平台要 zig + cargo-zigbuild（--target x86_64-unknown-linux-gnu）。
打包配置在 rune.toml：[bundle] / [android] 归 Rune 官方 CLI；
[rune-pkg] 放本项目模板、图标源、verify 场景与 all 平台列表。
"
    );
}

#[cfg(test)]
mod tests;
