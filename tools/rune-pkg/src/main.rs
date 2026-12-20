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

use prelude::*;

pub(crate) fn main() {
    if let Err(why) = run() {
        eprintln!("error: {why}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    // args_os + lossy：Windows 上带旧代码页字符的路径不该让工具直接 panic。
    let args = invoke_args(
        std::env::args_os()
            .skip(1)
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect(),
    );
    let cwd = env::current_dir().map_err(|e| format!("取当前目录失败: {e}"))?;
    let (args, manifest) = extract_global_args(&args, &cwd)?;
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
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
        "init" => init(root, rest),
        "icons" => icons(root),
        "version" => version(root, rest),
        "verify" => verify(root),
        "size" => size(root),
        "-h" | "--help" | "help" => {
            usage();
            Ok(())
        }
        other => Err(format!(
            "未知子命令 `{other}`（cargo rune-pkg --help 看用法）"
        )),
    }
}

/// `cargo rune-pkg ...` 会把子命令名作为第一个参数传进来；直接执行
/// `cargo-rune-pkg ...` 时没有它。两种入口共用同一套解析。
pub(crate) fn invoke_args(mut args: Vec<String>) -> Vec<String> {
    if args.first().map(String::as_str) == Some("rune-pkg") {
        args.remove(0);
    }
    args
}

pub(crate) fn usage() {
    print!(
        "\
cargo rune-pkg — Rune 应用多平台打包入口（转发给 Rune 官方 CLI）

安装：cargo install --path tools/rune-pkg，之后无需 alias 直接 `cargo rune-pkg ...`。
在项目根运行，或加 --manifest-path <Cargo.toml>；rune 依次取 $RUNE、PATH、
项目内按 rev 安装的副本。所有平台同一套开关：默认 release，--debug 打调试版，
--dry-run 只打印计划（不构建、不写产物），-o/--out-dir 改产物根目录
（实际产物在 <out>/<平台>/，并写 manifest.json）。

  cargo rune-pkg mac     [--dmg] [-o DIR]          .app；--dmg 另出可拖拽 dmg
  cargo rune-pkg windows [--target TRIPLE] [-o DIR] exe / zip / setup.exe
  cargo rune-pkg linux   [--target TRIPLE] [-o DIR] deb；非 Linux 主机走 zigbuild
  cargo rune-pkg android [--abi ABI] [-o DIR]      APK
  cargo rune-pkg ios     [-o DIR]                  静态库 + Xcode 模板 + zip
  cargo rune-pkg wasm    [-o DIR]                  wasm-bindgen 包
  cargo rune-pkg all     [-o DIR]                 按 [rune-pkg] all 依次打
  cargo rune-pkg init    [--force] [--dry-run]     生成 rune.toml 与 packaging/ 模板
  cargo rune-pkg version [X.Y.Z]                   查版本 / 同步各平台清单
  cargo rune-pkg icons                            重生成各平台图标（需 macOS）
  cargo rune-pkg verify                           测试 + [rune-pkg.verify] 场景
  cargo rune-pkg size                             报告 release profile 与产物大小

产物根目录默认 dist（取 [bundle] out_dir），平台子目录固定为
mac/ windows/ linux/ android/ ios/ web/，每目录有 manifest.json。
本仓库的 cargo pkg / cargo pkg-* 是同一二进制的本地别名。

平台依赖：macOS 要 Xcode 命令行工具（dmg 用 hdiutil）；iOS 要 macOS + rustup 的
iOS 目标；Android 要 SDK/NDK + JDK；Windows 交叉编译要 cargo-xwin；Linux 在 Linux
主机上直跑，跨平台要 zig + cargo-zigbuild（--target x86_64-unknown-linux-gnu）。
配置在 rune.toml：[bundle] / [android] 归 Rune 官方 CLI；[rune-pkg.*] 归本工具。

"
    );
}

#[cfg(test)]
mod tests;
