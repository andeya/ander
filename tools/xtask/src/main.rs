//! `cargo pkg` 的实现：把各平台的打包、图标与版本号收敛到一个入口。
//!
//! 打包本体交给 Rune 官方 CLI（`rune bundle` / `rune android build`）：它由 Rune 上游维护，
//! 产物自带 sha256/blake3 收据，并覆盖 dmg、Windows 安装器、Linux 包。这里只做三件事：
//! 定位（必要时安装）与依赖同 rev 的 `rune`、补齐本机工具链环境、维护版本号唯一来源。
//! iOS 上游没有对应命令，由本文件直接交叉编译两个目标并组装 xcframework。

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("tools/xtask 位于仓库根下")
        .to_path_buf();

    // args_os + lossy：Windows 上带旧代码页字符的路径不该让工具直接 panic。
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    // 任何子命令后面跟 -h/--help 都印这份说明，而不是把 --help 当成下游参数。
    if args.iter().any(|a| a == "-h" || a == "--help") {
        usage();
        return;
    }
    // 不带子命令时给用法，不当错误：开发者敲 `cargo pkg` 就是在找入口。
    let Some((cmd, rest)) = args.split_first() else {
        usage();
        return;
    };

    let result = match cmd.as_str() {
        "all" => all(&root, rest),
        "mac" => mac(&root, rest),
        "android" => android(&root, rest),
        "ios" => ios(&root, rest),
        "windows" => windows(&root, rest),
        "linux" => linux(&root, rest),
        "wasm" => wasm(&root, rest),
        "icons" => icons(&root),
        "version" => version(&root, rest),
        "verify" => verify(&root),
        "-h" | "--help" | "help" => {
            usage();
            Ok(())
        }
        other => Err(format!("未知子命令 `{other}`（cargo pkg --help 看用法）")),
    };

    if let Err(why) = result {
        eprintln!("error: {why}");
        std::process::exit(1);
    }
}

fn usage() {
    print!(
        "\
cargo pkg — Ander 的打包入口（转发给 Rune 官方 CLI）

所有平台同一套开关：默认 release，--debug 打调试版，--dry-run 只打印计划
（不构建、不读产物、不查工具链），-o/--out-dir 改输出目录（默认 dist/）。

  cargo pkg mac     [--dmg] [-o DIR]             .app；--dmg 另出拖拽安装的 dmg
  cargo pkg windows [--target TRIPLE] [-o DIR]   exe / zip / setup.exe（缺 exe 时自动交叉编译）
  cargo pkg linux   [--target TRIPLE] [-o DIR]   deb；Linux 本机直跑，跨平台需 zig
  cargo pkg android [--abi ABI] [-o DIR]         APK（ABI 等默认取 rune.toml）
  cargo pkg ios     [-o DIR]                     静态库 + Xcode 模板 + zip
  cargo pkg wasm    [-o DIR]                     dist/web（wasm-bindgen 包，宿主未接）
  cargo pkg all                                  依次打四个平台，一个失败不影响其余
  cargo pkg version [X.Y.Z]                      不带参数查版本，带参数同步各平台清单
  cargo pkg icons                                重生成各平台图标（需 macOS）
  cargo pkg verify                               跑测试 + 三个场景的无头快照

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
打包配置在 rune.toml（[bundle] / [android]）。
"
    );
}

/// 打包命令默认 release：产物就是交付物。`--debug` 是显式选择，两个都给就是矛盾。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Profile {
    Release,
    Debug,
}

impl Profile {
    fn dir(self) -> &'static str {
        match self {
            Profile::Release => "release",
            Profile::Debug => "debug",
        }
    }
}

fn profile_of(args: &[String]) -> Result<Profile, String> {
    let release = args.iter().any(|a| a == "--release");
    let debug = args.iter().any(|a| a == "--debug");
    match (release, debug) {
        (true, true) => Err("--release 与 --debug 只能选一个".into()),
        (false, true) => Ok(Profile::Debug),
        _ => Ok(Profile::Release),
    }
}

/// 去掉 `--release`/`--debug`：profile 由 xtask 决定怎么传给下游。
fn without_profile(args: &[String]) -> Vec<String> {
    args.iter()
        .filter(|a| a.as_str() != "--release" && a.as_str() != "--debug")
        .cloned()
        .collect()
}

/// 全平台打包：一个平台失败不影响其余平台，最后统一报告。
///
/// 每个平台仍然是原来那个子命令（`mac`/`windows`/`android`/`ios`），这里只负责顺序与汇总；
/// macOS 一律产出 dmg，因为 `all` 的目标就是「一次拿到所有交付物」。
/// 打包产物就是交付物，所以默认 release；要 debug 得显式 `--debug`。
fn all(root: &Path, rest: &[String]) -> Result<(), String> {
    let flags = all_flags(rest)?;
    let started = std::time::Instant::now();
    let mac_args = with_dmg(&flags);
    let mut failed = Vec::new();
    let mut step =
        |label: &'static str, args: &[String], run: fn(&Path, &[String]) -> Result<(), String>| {
            println!("\n==> {label}");
            let started = std::time::Instant::now();
            match run(root, args) {
                Ok(()) => println!(
                    "<== {label} 完成（{:.0}s）",
                    started.elapsed().as_secs_f64()
                ),
                Err(why) => {
                    let took = started.elapsed().as_secs_f64();
                    eprintln!("!! {label} 失败（{took:.0}s）：{why}");
                    failed.push((label, why));
                }
            }
        };
    step("macOS", &mac_args, mac);
    step("Windows", &flags, windows);
    step("Android", &flags, android);
    step("iOS", &flags, ios);
    match failure_summary(&failed) {
        Some(why) => Err(why),
        None => {
            println!(
                "\n全部完成（{:.0}s），产物在 {}",
                started.elapsed().as_secs_f64(),
                root.join("dist").display()
            );
            Ok(())
        }
    }
}

/// `all` 只接受每个平台都认的开关：`--dmg`/`--abi`/`--out` 这类参数混进来，别的平台
/// 那一步会把它原样交给 `rune`，直接 `unknown argument` 失败。
fn all_flags(rest: &[String]) -> Result<Vec<String>, String> {
    for arg in rest {
        match arg.as_str() {
            "--release" | "--debug" | "--dry-run" => {}
            other => {
                return Err(format!(
                    "cargo pkg all 只接受 --release / --debug / --dry-run；`{other}` 请用\
                     对应的子命令（cargo pkg mac / android / ios / windows）"
                ));
            }
        }
    }
    profile_of(rest)?;
    Ok(rest.to_vec())
}

/// macOS 那一步总带 `--dmg`；重复的 `--dmg` 会让下游收到两遍。
fn with_dmg(rest: &[String]) -> Vec<String> {
    let mut args = rest.to_vec();
    if !args.iter().any(|a| a == "--dmg") {
        args.push("--dmg".to_owned());
    }
    args
}

/// 全部成功返回 `None`，否则一行说明哪些平台失败，并带上各自的原因。
fn failure_summary(failed: &[(&str, String)]) -> Option<String> {
    if failed.is_empty() {
        return None;
    }
    let reasons: Vec<String> = failed
        .iter()
        .map(|(label, why)| format!("{label}（{why}）"))
        .collect();
    Some(format!(
        "{} 个平台打包失败：{}",
        failed.len(),
        reasons.join("、")
    ))
}

// ---------------------------------------------------------------- Rune CLI

/// 与 `Cargo.toml` 依赖同一个 rev 的 `rune`；缺失时从 cargo 的 git checkout 现场安装。
/// 装在仓库内 `target/rune-cli`，不依赖 PATH，也不污染用户的 `~/.cargo/bin`。
fn rune_cli(root: &Path) -> Result<PathBuf, String> {
    let rev = pinned_rev(root)?;
    let dir = root.join("target/rune-cli");
    let bin = dir
        .join("bin")
        .join(if cfg!(windows) { "rune.exe" } else { "rune" });
    // 按 rev 记账：升级 Rune 后旧的 rune 会悄悄沿用旧 CLI，打包行为与依赖不一致。
    let stamp = dir.join("REV");
    let current = fs::read_to_string(&stamp).ok();
    if bin.is_file() && current.as_deref().map(str::trim) == Some(rev.as_str()) {
        return Ok(bin);
    }

    let src = rune_cli_src(root)?;
    println!(
        "+ cargo install --path {} --root {}（rev {}，约 1–2 分钟）",
        src.display(),
        dir.display(),
        &rev[..rev.len().min(12)]
    );
    let src = src.to_string_lossy().into_owned();
    let dest = dir.to_string_lossy().into_owned();
    run(
        "cargo",
        &["install", "--path", &src, "--locked", "--root", &dest],
        root,
    )?;

    if !bin.is_file() {
        return Err(format!("安装后仍找不到 {}", bin.display()));
    }
    fs::write(&stamp, format!("{rev}\n")).map_err(|e| e.to_string())?;
    Ok(bin)
}

/// `Cargo.toml` 里固定的 Rune rev。
fn pinned_rev(root: &Path) -> Result<String, String> {
    let text = fs::read_to_string(root.join("Cargo.toml")).map_err(|e| e.to_string())?;
    let anchor = text
        .find("anomalyco/rune")
        .ok_or_else(|| "Cargo.toml 里没有 anomalyco/rune 依赖".to_string())?;
    let rest = &text[anchor..];
    let key = "rev = \"";
    let start = rest
        .find(key)
        .ok_or_else(|| "Rune 依赖没有 `rev = \"...\"`".to_string())?
        + key.len();
    let len = rest[start..]
        .find('"')
        .ok_or_else(|| "rev 的值没有闭合引号".to_string())?;
    Ok(rest[start..start + len].to_string())
}

/// 该 rev 在 cargo git checkout 里的 `rune-cli` 包目录。
fn rune_cli_src(root: &Path) -> Result<PathBuf, String> {
    let rev = pinned_rev(root)?;
    let cargo_home =
        cargo_home().ok_or("既没有 CARGO_HOME、HOME 也没有 USERPROFILE，无法定位 Rune 源码")?;
    let checkouts = cargo_home.join("git/checkouts");

    let entries = fs::read_dir(&checkouts).map_err(|e| {
        format!(
            "{}（先跑一次 cargo fetch 拉取 Rune 源码）: {e}",
            checkouts.display()
        )
    })?;
    // cargo 把 checkout 目录名截成 7 位短 rev（如 981ce4a），这里按前缀匹配。
    let short = &rev[..rev.len().min(7)];
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with("rune-") {
            continue;
        }
        let Ok(revisions) = fs::read_dir(entry.path()) else {
            continue;
        };
        for revision in revisions.flatten() {
            let name = revision.file_name().to_string_lossy().into_owned();
            if name != rev && !name.starts_with(short) {
                continue;
            }
            let dir = revision.path().join("crates/rune-cli");
            if dir.join("Cargo.toml").is_file() {
                return Ok(dir);
            }
        }
    }
    Err(format!(
        "{} 里没有 rev {rev} 的 Rune 源码：先执行 `cargo fetch`",
        checkouts.display()
    ))
}

/// cargo 的 home：环境变量优先，Windows 上通常没有 HOME，用 USERPROFILE 兜底。
fn cargo_home() -> Option<PathBuf> {
    cargo_home_from(env::var_os("CARGO_HOME"), home_dir())
}

fn cargo_home_from(cargo: Option<OsString>, home: Option<PathBuf>) -> Option<PathBuf> {
    cargo
        .map(PathBuf::from)
        .or_else(|| home.map(|dir| dir.join(".cargo")))
}

fn home_dir() -> Option<PathBuf> {
    home_dir_from(env::var_os("HOME"), env::var_os("USERPROFILE"))
}

fn home_dir_from(home: Option<OsString>, userprofile: Option<OsString>) -> Option<PathBuf> {
    home.or(userprofile).map(PathBuf::from)
}

fn rune(root: &Path, args: &[String], envs: &[(&str, String)]) -> Result<(), String> {
    let bin = rune_cli(root)?;
    run_env(&bin.to_string_lossy(), args, root, envs)
}

// ---------------------------------------------------------------- 各平台

/// macOS：`rune bundle` 生成 .app（含 Info.plist、签名），`--dmg` 的安装盘自己组装。
///
/// 上游的 dmg 只是一句 `hdiutil create -srcfolder dist/Ander.app`：卷里只有 app，
/// 没有 `/Applications` 快捷方式，Finder 里自然没有可以拖进去的「应用程序」图标。
/// 这里先铺 staging 目录（app + Applications 符号链接）再压成 UDZO，双击就能拖拽安装。
struct MacArgs {
    dmg: bool,
    debug: bool,
    dry_run: bool,
    out: PathBuf,
    passthrough: Vec<String>,
}

fn mac(root: &Path, args: &[String]) -> Result<(), String> {
    run_mac(root, parse_mac(root, args)?)
}

/// `--dmg` 由本文件组装，所以 `--out-dir` 也得自己认：否则 app 落在别处，
/// dmg 组装还在 `dist` 里找工作副本。
fn parse_mac(root: &Path, args: &[String]) -> Result<MacArgs, String> {
    let mut parsed = MacArgs {
        dmg: false,
        debug: profile_of(args)? == Profile::Debug,
        dry_run: false,
        out: root.join("dist"),
        passthrough: Vec::new(),
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--release" | "--debug" => {}
            "--dmg" => parsed.dmg = true,
            "--dry-run" => {
                parsed.dry_run = true;
                parsed.passthrough.push(args[i].clone());
            }
            "--out-dir" | "--out" | "-o" => {
                let dir = args.get(i + 1).ok_or("--out-dir 需要一个目录")?;
                parsed.out = root.join(dir);
                parsed.passthrough.push(args[i].clone());
                parsed.passthrough.push(dir.clone());
                i += 1;
            }
            other => parsed.passthrough.push(other.to_string()),
        }
        i += 1;
    }
    Ok(parsed)
}

fn run_mac(root: &Path, parsed: MacArgs) -> Result<(), String> {
    let mut argv = vec!["bundle".to_string()];
    argv.extend(parsed.passthrough);
    if parsed.debug {
        argv.push("--debug".to_string());
    }
    if !argv.iter().any(|a| a == "--format") {
        // 只要 .app：dmg 由 write_dmg 组装，别让上游漏掉 Applications 快捷方式。
        argv.push("--format".to_string());
        argv.push("app".to_string());
    }
    if !argv.iter().any(|a| a == "--build-version") {
        argv.push("--build-version".to_string());
        argv.push(version_code(&cargo_version(root)?)?.to_string());
    }
    rune(root, &argv, &[])?;
    if parsed.dmg && !parsed.dry_run {
        write_dmg(root, &parsed.out)?;
    }
    Ok(())
}

/// 组装可直接拖拽安装的 dmg：`Ander.app` + `/Applications` 符号链接。
#[cfg(target_os = "macos")]
fn write_dmg(root: &Path, out: &Path) -> Result<(), String> {
    const APP: &str = "Ander";
    let app = out.join(format!("{APP}.app"));
    if !app.is_dir() {
        return Err(format!(
            "缺少 {}：先让 `rune bundle --format app` 产出 .app",
            app.display()
        ));
    }
    let stage = out.join("dmg-stage");
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(&stage).map_err(|e| format!("{}: {e}", stage.display()))?;
    // ditto 保留签名与扩展属性；cp -R 会丢 xattr，ad-hoc 签名随之失效。
    let (from, to) = (
        app.to_string_lossy().into_owned(),
        stage
            .join(format!("{APP}.app"))
            .to_string_lossy()
            .into_owned(),
    );
    run("ditto", &[&from, &to], root)?;
    std::os::unix::fs::symlink("/Applications", stage.join("Applications"))
        .map_err(|e| format!("Applications 符号链接: {e}"))?;

    let dmg = out.join(format!("ander-macos-{}.dmg", env::consts::ARCH));
    let (src, out) = (
        stage.to_string_lossy().into_owned(),
        dmg.to_string_lossy().into_owned(),
    );
    run(
        "hdiutil",
        &[
            "create",
            "-volname",
            APP,
            "-srcfolder",
            &src,
            "-ov",
            "-fs",
            "HFS+",
            "-format",
            "UDZO",
            &out,
        ],
        root,
    )?;
    let _ = fs::remove_dir_all(&stage);
    println!(
        "==> {}（卷内含 /Applications 快捷方式，可拖拽安装）",
        dmg.display()
    );
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn write_dmg(_root: &Path, _out: &Path) -> Result<(), String> {
    Err("dmg 只能在 macOS 上打".into())
}

/// Android：`rune android build`。清单/资源/ABI/输出目录来自 `rune.toml` 的 `[android]`。
fn android(root: &Path, args: &[String]) -> Result<(), String> {
    let envs = kotlin_env(root)?;
    let mut argv = vec!["android".to_string(), "build".to_string()];
    // 上游只有 `--release`，debug 就是不传。
    if profile_of(args)? == Profile::Release {
        argv.push("--release".to_string());
    }
    argv.extend(without_profile(args));
    rune(root, &argv, &envs)
}

/// iOS：上游没有对应命令，直接用 rustup 目标 + `xcodebuild -create-xcframework` 出模板。
fn ios(root: &Path, args: &[String]) -> Result<(), String> {
    let debug = profile_of(args)? == Profile::Debug;
    let mut dry_run = false;
    let mut out = root.join("dist");
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--release" | "--debug" => {}
            "--dry-run" => dry_run = true,
            "--out" | "--out-dir" | "-o" => {
                i += 1;
                let dir = args.get(i).ok_or("--out 需要一个目录")?;
                out = root.join(dir);
            }
            other => return Err(format!("未知参数 `{other}`（cargo pkg ios --help 看用法）")),
        }
        i += 1;
    }

    let version = cargo_version(root)?;
    let code = version_code(&version)?;
    // 两个目标共用 target/ios：host 侧的 build 脚本与 proc-macro 只编一份，device 与
    // sim 切换时复用；分成 ios-device/ios-sim 两个 target 目录会把 host 依赖编两遍。
    let target_dir = "target/ios";
    let targets = [
        ("aarch64-apple-ios", "iphoneos"),
        ("aarch64-apple-ios-sim", "iphonesimulator"),
    ];
    let profile = if debug { "debug" } else { "release" };
    if dry_run {
        println!("版本：{version}（{code}），profile：{profile}");
        for (target, _) in targets {
            let release_flag = if debug { "" } else { " --release" };
            println!(
                "构建：cargo build --target {target} --lib --target-dir {target_dir}{release_flag}"
            );
        }
        println!(
            "产物：{}/ios/Ander.xcframework（无 xcodebuild 时为 {}/ios/lib/<sdk>/）",
            out.display(),
            out.display()
        );
        return Ok(());
    }

    // 目标、模板与平台都只在真构建前要求：--dry-run 是给人看计划的，
    // 不该先逼着装工具链。
    if !cfg!(target_os = "macos") {
        return Err("iOS 打包需要 macOS：Apple SDK、xcodebuild 与 ditto 都不在其它平台上".into());
    }
    let installed = installed_rustup_targets()?;
    for (target, _) in targets {
        if !installed.iter().any(|t| t == target) {
            return Err(format!(
                "缺少 Rust 目标 {target}：rustup target add {target}"
            ));
        }
    }
    let templates = [
        "packaging/ios/Info.plist",
        "packaging/ios/AnderView.swift",
        "packaging/ios/AppIcon.appiconset/Contents.json",
        "packaging/ios/AppIcon.appiconset/icon-1024.png",
    ];
    for file in templates {
        if !root.join(file).is_file() {
            return Err(format!("缺少模板 {file}"));
        }
    }

    for (target, _) in targets {
        let mut argv = vec![
            "build".to_string(),
            "--target".to_string(),
            target.to_string(),
            "--lib".to_string(),
            "--target-dir".to_string(),
            target_dir.to_string(),
        ];
        if !debug {
            argv.push("--release".to_string());
        }
        run_env(
            "cargo",
            &argv,
            root,
            &[
                ("IPHONEOS_DEPLOYMENT_TARGET", "16.0".to_string()),
                (
                    "CARGO_TARGET_AARCH64_APPLE_IOS_SIM_SDKROOT",
                    "iphonesimulator".to_string(),
                ),
            ],
        )?;
    }

    let libs: Vec<PathBuf> = targets
        .iter()
        .map(|(target, _)| {
            root.join(target_dir)
                .join(target)
                .join(profile)
                .join("libander.a")
        })
        .collect();
    for lib in &libs {
        if !lib.is_file() {
            return Err(format!("未生成 {}", lib.display()));
        }
    }

    let stage = out.join("ios");
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(stage.join("Template/AppIcon.appiconset")).map_err(|e| e.to_string())?;
    for file in templates {
        let name = Path::new(file)
            .strip_prefix("packaging/ios")
            .unwrap_or_else(|_| Path::new(file));
        fs::copy(root.join(file), stage.join("Template").join(name))
            .map_err(|e| format!("{file}: {e}"))?;
    }
    fs::write(
        stage.join("VERSION.txt"),
        format!("版本：{version}（{code}）\n"),
    )
    .map_err(|e| e.to_string())?;

    let xcframework = stage.join("Ander.xcframework");
    if in_path("xcodebuild") {
        run(
            "xcodebuild",
            &[
                "-create-xcframework",
                "-library",
                &libs[0].to_string_lossy(),
                "-library",
                &libs[1].to_string_lossy(),
                "-output",
                &xcframework.to_string_lossy(),
            ],
            root,
        )?;
    } else {
        for (lib, (_, sdk)) in libs.iter().zip(targets) {
            let dir = stage.join("lib").join(sdk);
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            fs::copy(lib, dir.join("libander.a")).map_err(|e| e.to_string())?;
        }
    }

    // 一个目录产物在 Finder 里点不开，也传不到别人的 Xcode 工程里：
    // 顺手压一个 zip（保留符号链接与扩展属性）。
    let zip = stage.join("Ander-ios.zip");
    let packed = if xcframework.is_dir() {
        xcframework.clone()
    } else {
        stage.join("lib")
    };
    let (from, to) = (
        packed.to_string_lossy().into_owned(),
        zip.to_string_lossy().into_owned(),
    );
    run(
        "ditto",
        &["-c", "-k", "--sequesterRsrc", "--keepParent", &from, &to],
        root,
    )?;
    println!("==> {}", stage.display());
    println!("==> {}", zip.display());
    Ok(())
}

fn installed_rustup_targets() -> Result<Vec<String>, String> {
    let out = Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()
        .map_err(|e| format!("无法执行 rustup: {e}"))?;
    if !out.status.success() {
        return Err("rustup target list --installed 失败".into());
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

/// 只在 PATH 里找可执行文件，不执行它：sips/iconutil 都不认 `-version`（退出码 1），
/// 用「试着跑一下」判断会误报缺失。
fn in_path(program: &str) -> bool {
    env::var_os("PATH").is_some_and(|paths| {
        env::split_paths(&paths).any(|dir| {
            let candidate = dir.join(program);
            candidate.is_file() && executable(&candidate)
        })
    })
}

const WINDOWS_TRIPLE: &str = "x86_64-pc-windows-msvc";

/// Windows：交叉编译产物存在时直接打包，否则交给 rune 在当前主机上构建。
fn windows(root: &Path, args: &[String]) -> Result<(), String> {
    let profile = profile_of(args)?.dir();
    let dry_run = args.iter().any(|a| a == "--dry-run");
    let triple = required_value(args, "--target")?.unwrap_or(WINDOWS_TRIPLE);
    let exe = root
        .join("target")
        .join(triple)
        .join(profile)
        .join("ander.exe");

    let mut argv = vec!["bundle".to_string()];
    if !args
        .iter()
        .any(|a| a == "--target" || a.starts_with("--target="))
    {
        argv.push("--target".to_string());
        argv.push(WINDOWS_TRIPLE.to_string());
    }
    if !args
        .iter()
        .any(|a| a == "--format" || a.starts_with("--format="))
    {
        argv.push("--format".to_string());
        argv.push("win-zip,win-setup".to_string());
    }
    // `--release` 是 bundle 的默认 profile，上游不认这个开关；其余原样传。
    for arg in args {
        if arg != "--release" {
            argv.push(arg.to_string());
        }
    }

    let explicit_bin = required_value(args, "--bin-path")?;
    let bundled = explicit_bin
        .map(PathBuf::from)
        .or_else(|| exe.is_file().then(|| exe.clone()));
    // 懒人路径：缺 exe 就地编译一次（macOS/Linux 上走 cargo-xwin），已有时不碰。
    let mut bundled = bundled;
    if bundled.is_none() && !dry_run {
        let (program, plan) = windows_build_plan(profile, triple);
        let borrow: Vec<&str> = plan.iter().map(String::as_str).collect();
        run(&program, &borrow, root)
            .map_err(|why| format!("{why}（交叉编译需要 cargo install cargo-xwin --locked）"))?;
        if !exe.is_file() {
            return Err(format!("编译后仍找不到 {}", exe.display()));
        }
        bundled = Some(exe.clone());
    }
    if let Some(bin) = &bundled {
        // `--dry-run` 只打计划：不读 33 MB 的 exe，也不因为产物缺席就判失败。
        if !dry_run {
            check_windows_bin(root, bin)?;
        }
        if explicit_bin.is_none() {
            argv.push("--bin-path".to_string());
            argv.push(bin.to_string_lossy().into_owned());
        }
    }
    // rune.toml 的图标是 macOS 的 .icns；Windows 包里该放 .ico。
    if !argv
        .iter()
        .any(|a| a == "--icon" || a.starts_with("--icon="))
    {
        let icon = root.join("packaging/windows/ander.ico");
        if icon.is_file() {
            argv.push("--icon".to_string());
            argv.push(icon.to_string_lossy().into_owned());
        }
    }
    rune(root, &argv, &[])
}

/// Linux：Rune 不支持 Linux 交叉，只有 Linux 主机能出包。
fn linux(root: &Path, args: &[String]) -> Result<(), String> {
    let profile = profile_of(args)?;
    let target_given = args
        .iter()
        .any(|a| a == "--target" || a.starts_with("--target="));
    let mut target = required_value(args, "--target")?.map(str::to_owned);
    let cross = !cfg!(target_os = "linux");
    if cross {
        if target.is_none() {
            target = Some(linux_triple_for(std::env::consts::ARCH).to_string());
        }
        let triple = target.as_deref().unwrap_or_default();
        if !triple.contains("-linux-") {
            return Err(format!("--target {triple} 不是 Linux 目标"));
        }
    }
    let mut argv = vec!["bundle".to_string()];
    argv.extend(linux_formats(args));
    argv.extend(args.iter().filter(|a| *a != "--release").cloned());
    if cross && !target_given {
        argv.push("--target".into());
        argv.push(target.clone().unwrap_or_default());
    }
    // rune.toml 的图标/分类是 macOS 的 .icns 与 UTI；Linux 桌面要 png/svg 与 FreeDesktop 分类。
    if !args
        .iter()
        .any(|a| a == "--icon" || a.starts_with("--icon="))
    {
        argv.push("--icon".into());
        argv.push("assets/icon.svg".into());
    }
    if !args
        .iter()
        .any(|a| a == "--category" || a.starts_with("--category="))
    {
        argv.push("--category".into());
        argv.push("Utility".into());
    }
    let arch = target
        .as_deref()
        .and_then(target_arch)
        .or_else(|| Some(std::env::consts::ARCH).filter(|a| deb_arch(a).is_some()))
        .ok_or_else(|| "Rune 的 deb 只支持 x86_64 / aarch64".to_string())?;
    if args.iter().any(|a| a == "--dry-run") {
        println!("命令：rune {}", argv.join(" "));
        if cross {
            println!(
                "跨平台：cargo zigbuild {}--target {}",
                if matches!(profile, Profile::Release) {
                    "--release "
                } else {
                    ""
                },
                target.as_deref().unwrap_or_default()
            );
        }
        if linux_wants_deb(args) {
            let out_dir = linux_out_dir(args).unwrap_or_else(|| "dist".to_string());
            println!(
                "预计产物：{out_dir}/{}（目录取 rune.toml 的 [bundle] out_dir，-o 可覆盖）",
                deb_artifact_name(root, arch)?
            );
        }
        return Ok(());
    }
    if cross
        && !args
            .iter()
            .any(|a| a == "--bin-path" || a.starts_with("--bin-path="))
    {
        let triple = target.as_deref().unwrap_or_default();
        let bin = build_linux_cross(root, triple, profile.dir())?;
        argv.push("--bin-path".into());
        argv.push(bin);
    }
    rune(root, &argv, &[])?;
    let out_dir = linux_out_dir(args).unwrap_or_else(|| "dist".to_string());
    let dir = root.join(&out_dir);
    if linux_wants_deb(args) {
        let deb = dir.join(deb_artifact_name(root, arch)?);
        if deb.is_file() {
            println!("==> {}", deb.display());
        } else {
            println!("==> 产物在 {}（rune 输出为准）", dir.display());
        }
    }
    Ok(())
}

/// Web：Rune 这一 rev 没有应用级 web 宿主，这里只产出可加载的 wasm-bindgen 包，
/// 统一落在 `dist/web` 供后续接宿主；页面目前不会渲染内容（见 README「Web」）。
fn wasm(root: &Path, args: &[String]) -> Result<(), String> {
    let profile = profile_of(args)?.dir();
    let mut dry_run = false;
    let mut out_root = root.join("dist");
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--release" | "--debug" => {}
            "--dry-run" => dry_run = true,
            "--out" | "--out-dir" | "-o" => {
                i += 1;
                let dir = args.get(i).ok_or("--out-dir 需要一个目录")?;
                out_root = root.join(dir);
            }
            other => {
                return Err(format!(
                    "未知参数 `{other}`（cargo pkg wasm --help 看用法）"
                ));
            }
        }
        i += 1;
    }
    let triple = "wasm32-unknown-unknown";
    let wasm = root
        .join("target")
        .join(triple)
        .join(profile)
        .join("ander.wasm");
    let out = out_root.join("web");
    let version = wasm_bindgen_version(root)?;
    let release = if profile == "release" {
        vec!["--release"]
    } else {
        Vec::new()
    };
    if dry_run {
        println!(
            "构建：cargo build --target {triple} --lib{}",
            release.iter().map(|a| format!(" {a}")).collect::<String>()
        );
        println!(
            "绑定：wasm-bindgen --target web --no-typescript --out-dir {} {}",
            out.display(),
            wasm.display()
        );
        println!("产物：{}", out.join("index.html").display());
        return Ok(());
    }
    if !installed_rustup_targets()?.iter().any(|t| t == triple) {
        return Err(format!(
            "缺少 Rust 目标 {triple}：rustup target add {triple}"
        ));
    }
    if !in_path("wasm-bindgen") {
        return Err(format!(
            "缺少 wasm-bindgen（版本须与依赖一致）：cargo install wasm-bindgen-cli --version {version} --locked"
        ));
    }
    let template = root.join("packaging/web/index.html");
    if !template.is_file() {
        return Err("缺少模板 packaging/web/index.html".into());
    }
    let mut build = vec![
        "build".to_string(),
        "--target".to_string(),
        triple.to_string(),
    ];
    build.push("--lib".to_string());
    build.extend(release.iter().map(|s| s.to_string()));
    run_env("cargo", &build, root, &[])?;
    if !wasm.is_file() {
        return Err(format!("未生成 {}", wasm.display()));
    }
    let _ = fs::remove_dir_all(&out);
    fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let out_arg = out.to_string_lossy().into_owned();
    let wasm_arg = wasm.to_string_lossy().into_owned();
    run(
        "wasm-bindgen",
        &[
            "--target",
            "web",
            "--no-typescript",
            "--out-dir",
            &out_arg,
            &wasm_arg,
        ],
        root,
    )?;
    fs::copy(&template, out.join("index.html"))
        .map_err(|e| format!("packaging/web/index.html: {e}"))?;
    // Rune 在首帧后到 app.js 旁边取整份 Inter（缺了就只能用回退字体）。
    let fonts = root.join("packaging/web/fonts");
    for name in [
        "Inter-Regular.ttf",
        "Inter-Medium.ttf",
        "Inter-SemiBold.ttf",
    ] {
        let from = fonts.join(name);
        fs::copy(&from, out.join(name)).map_err(|e| format!("{}: {e}", from.display()))?;
    }
    println!("==> {}", out.join("index.html").display());
    println!("==> {}", out.join("ander_bg.wasm").display());
    Ok(())
}

/// `wasm-bindgen` CLI 必须与依赖同版本；版本从 Cargo.lock 取，不写死。
fn wasm_bindgen_version(root: &Path) -> Result<String, String> {
    let lock = fs::read_to_string(root.join("Cargo.lock")).map_err(|e| e.to_string())?;
    wasm_bindgen_version_in(&lock).ok_or_else(|| "Cargo.lock 里没有 wasm-bindgen".to_string())
}

/// 只认包名完全相等的 `wasm-bindgen`，不误取 `wasm-bindgen-backend`。
fn wasm_bindgen_version_in(lock: &str) -> Option<String> {
    let mut matched = false;
    for line in lock.lines() {
        if line == "[[package]]" {
            matched = false;
        } else if line == "name = \"wasm-bindgen\"" {
            matched = true;
        } else if matched {
            if let Some(version) = line
                .strip_prefix("version = \"")
                .and_then(|rest| rest.strip_suffix('"'))
            {
                return Some(version.to_string());
            }
        }
    }
    None
}

/// 默认只出 deb（不依赖 appimagetool）；`--format appimage` 时不要报一个不存在的 deb 路径。
fn linux_wants_deb(args: &[String]) -> bool {
    if !linux_formats(args).is_empty() {
        return true;
    }
    let mut deb = false;
    let mut i = 0;
    while i < args.len() {
        let value = if let Some(value) = args[i].strip_prefix("--format=") {
            Some(value)
        } else if args[i] == "--format" {
            i += 1;
            args.get(i).map(String::as_str)
        } else {
            None
        };
        if let Some(value) = value {
            deb |= value.split(',').any(|fmt| fmt.trim() == "deb");
        }
        i += 1;
    }
    deb
}

/// Linux 的 `-o/--out-dir` 覆盖；没给就用 `rune.toml` 里的 `dist`。
fn linux_out_dir(args: &[String]) -> Option<String> {
    required_value(args, "--out-dir")
        .ok()
        .flatten()
        .or_else(|| required_value(args, "-o").ok().flatten())
        .map(str::to_owned)
}

/// 跨平台打 Linux 包要先 `cargo zigbuild` 出 ELF，再让 rune 直接打包这份二进制。
fn build_linux_cross(root: &Path, triple: &str, profile: &str) -> Result<String, String> {
    if !in_path("zig") {
        return Err(
            "跨平台打 Linux 包需要 zig：brew install zig（或 pip install ziglang 后把 zig 放进 PATH）"
                .into(),
        );
    }
    if !in_path("cargo-zigbuild") {
        return Err("缺少 cargo-zigbuild：cargo install cargo-zigbuild --locked".into());
    }
    let mut args = vec!["zigbuild".to_string(), "--bin".into(), "ander".into()];
    args.extend(["--target".to_string(), triple.to_string()]);
    if profile == "release" {
        args.push("--release".into());
    }
    run_env("cargo", &args, root, &[])?;
    Ok(format!("target/{triple}/{profile}/ander"))
}

/// `rune bundle --format deb` 的产物名：`<包名>_<版本>_<deb 架构>.deb`。
fn deb_artifact_name(root: &Path, arch: &str) -> Result<String, String> {
    let text = fs::read_to_string(root.join("Cargo.toml")).map_err(|e| e.to_string())?;
    let package = package_key(&text, "name").ok_or("Cargo.toml 的 [package] 段里没有 name")?;
    let version =
        package_key(&text, "version").ok_or("Cargo.toml 的 [package] 段里没有 version")?;
    deb_file_name(&package, &version, arch).ok_or_else(|| format!("Rune 的 deb 不支持 {arch} 架构"))
}

/// 非 Linux 主机默认交叉到与宿主机同架构的 Linux 目标。
fn linux_triple_for(arch: &str) -> &'static str {
    match arch {
        "aarch64" => "aarch64-unknown-linux-gnu",
        _ => "x86_64-unknown-linux-gnu",
    }
}

/// 目标 triple 的 CPU 部分（只认 Rune 能出 deb 的两个）。
fn target_arch(triple: &str) -> Option<&'static str> {
    match triple.split('-').next()? {
        "x86_64" => Some("x86_64"),
        "aarch64" => Some("aarch64"),
        _ => None,
    }
}

fn deb_file_name(package: &str, version: &str, arch: &str) -> Option<String> {
    let arch = deb_arch(arch)?;
    Some(format!("{}_{version}_{arch}.deb", deb_name(package)))
}

/// Rune 只给 x86_64 / aarch64 出 deb，架构名按 Debian 的叫法。
fn deb_arch(arch: &str) -> Option<&'static str> {
    match arch {
        "x86_64" => Some("amd64"),
        "aarch64" => Some("arm64"),
        _ => None,
    }
}

/// 与 `rune bundle` 的 `debian_package_name` 同一规则：小写，只留字母数字与 `+.-`。
fn deb_name(raw: &str) -> String {
    let mapped: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-') {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = mapped.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    match trimmed.len() {
        0 => "rune-app".to_string(),
        1 => format!("rune-{trimmed}"),
        _ => trimmed.to_string(),
    }
}

fn linux_formats(args: &[String]) -> Vec<String> {
    if args
        .iter()
        .any(|a| a == "--format" || a.starts_with("--format="))
    {
        return Vec::new();
    }
    vec!["--format".into(), "deb".into()]
}

/// 缺 exe 时的编译命令：Windows 主机直接 `cargo build`，其它主机用 `cargo xwin`。
fn windows_build_plan(profile: &str, triple: &str) -> (String, Vec<String>) {
    let mut args = vec!["build".to_string()];
    if profile == "release" {
        args.push("--release".to_string());
    }
    args.push("--target".to_string());
    args.push(triple.to_string());
    if cfg!(windows) {
        ("cargo".into(), args)
    } else {
        let mut with_xwin = vec!["xwin".to_string()];
        with_xwin.extend(args);
        ("cargo".into(), with_xwin)
    }
}

/// `--flag value` 或 `--flag=value` 的值；只给了 flag 没有值时直接报错，
/// 别让下游把后一条参数当成它的值。
fn required_value<'a>(args: &'a [String], flag: &str) -> Result<Option<&'a str>, String> {
    let inline = args.iter().find_map(|arg| {
        arg.strip_prefix(flag)
            .and_then(|rest| rest.strip_prefix('='))
    });
    if let Some(value) = inline {
        return Ok(Some(value));
    }
    match args.iter().position(|a| a == flag) {
        Some(i) => match args.get(i + 1) {
            Some(value) => Ok(Some(value.as_str())),
            None => Err(format!("{flag} 需要一个值")),
        },
        None => Ok(None),
    }
}

/// 打包前校验 exe：资源树里必须能取到 RT_MANIFEST/1，且内容与源码清单逐字节一致。
/// 少了语言级的资源树（旧的 `.rsrc` 生成器只写 类型→名字→数据 两层）Windows 查不到
/// 图标与清单；清单不生效时 `TaskDialogIndirect` 的静态导入会让进程加载即失败
/// （0xC0000139）。
fn check_windows_bin(root: &Path, bin: &Path) -> Result<(), String> {
    let bytes = fs::read(bin).map_err(|err| format!("{}: {err}", bin.display()))?;
    let manifest = embedded_manifest(&bytes).ok_or_else(|| {
        format!(
            "{} 里找不到 RT_MANIFEST/1（资源树缺语言级时 Windows 查不到清单与图标）：\
             重新 cargo xwin build --release --target {WINDOWS_TRIPLE}",
            bin.display()
        )
    })?;
    let expected = fs::read(root.join("packaging/windows/ander.manifest"))
        .map_err(|err| format!("packaging/windows/ander.manifest: {err}"))?;
    if manifest != expected.as_slice() {
        return Err(format!(
            "{} 里的清单与 packaging/windows/ander.manifest 不一致：comctl32 v6 不会生效，\
             重新 cargo xwin build --release --target {WINDOWS_TRIPLE}",
            bin.display()
        ));
    }
    Ok(())
}

/// 资源段数据条目里的清单负载：只认标准的 类型→名字→语言→数据 四级树。
/// 资源目录条目的最高位为 1 表示指向子目录，否则直接指向数据。
fn entry_is_dir(target: u32) -> bool {
    target & 0x8000_0000 != 0
}

fn embedded_manifest(bytes: &[u8]) -> Option<&[u8]> {
    let (sections, rsrc_rva) = pe_layout(bytes)?;
    let rsrc = rva_to_offset(&sections, rsrc_rva)?;
    let entry = |dir: usize, want: u32| -> Option<(usize, bool)> {
        let at = rsrc + dir;
        // NumberOfIdEntries 才是数字 id 的条目数（+12 是命名条目的数量）。
        let count = u16::from_le_bytes(bytes.get(at + 14..at + 16)?.try_into().ok()?) as usize;
        (0..count).find_map(|i| {
            let rec = at + 16 + 8 * i;
            let id = u32::from_le_bytes(bytes.get(rec..rec + 4)?.try_into().ok()?);
            if id != want {
                return None;
            }
            let target = u32::from_le_bytes(bytes.get(rec + 4..rec + 8)?.try_into().ok()?);
            Some(((target & 0x7fff_ffff) as usize, entry_is_dir(target)))
        })
    };

    let (types, is_dir) = entry(0, 24)?;
    if !is_dir {
        return None;
    }
    let (names, is_dir) = entry(types, 1)?;
    if !is_dir {
        return None;
    }
    // 语言目录的第一条就是负载；语言级若又是个目录，树就是坏的。
    let languages = rsrc + names;
    let count = u16::from_le_bytes(bytes.get(languages + 14..languages + 16)?.try_into().ok()?);
    if count == 0 {
        return None;
    }
    let target = u32::from_le_bytes(bytes.get(languages + 20..languages + 24)?.try_into().ok()?);
    if target & 0x8000_0000 != 0 {
        return None;
    }
    let leaf = rsrc + (target & 0x7fff_ffff) as usize;
    let data_rva = u32::from_le_bytes(bytes.get(leaf..leaf + 4)?.try_into().ok()?);
    let size = u32::from_le_bytes(bytes.get(leaf + 4..leaf + 8)?.try_into().ok()?) as usize;
    let offset = rva_to_offset(&sections, data_rva)?;
    bytes.get(offset..offset + size)
}

/// PE 里校验清单需要的两样东西：段表与资源目录 RVA。
fn pe_layout(bytes: &[u8]) -> Option<(Vec<(u32, u32, u32, u32)>, u32)> {
    let lfanew = u32::from_le_bytes(bytes.get(0x3c..0x40)?.try_into().ok()?) as usize;
    let header = bytes.get(lfanew..lfanew + 24)?;
    if &header[..4] != b"PE\0\0" {
        return None;
    }
    let count = u16::from_le_bytes([header[6], header[7]]) as usize;
    let optional = lfanew + 24;
    let optional_size = u16::from_le_bytes([header[20], header[21]]) as usize;
    let magic = u16::from_le_bytes([*bytes.get(optional)?, *bytes.get(optional + 1)?]);
    let dirs = optional + if magic == 0x20b { 112 } else { 96 };
    let rsrc_rva = u32::from_le_bytes(bytes.get(dirs + 16..dirs + 20)?.try_into().ok()?);
    let table = optional + optional_size;
    let mut sections = Vec::with_capacity(count);
    for i in 0..count {
        let at = table + 40 * i;
        let vsize = u32::from_le_bytes(bytes.get(at + 8..at + 12)?.try_into().ok()?);
        let va = u32::from_le_bytes(bytes.get(at + 12..at + 16)?.try_into().ok()?);
        let raw_size = u32::from_le_bytes(bytes.get(at + 16..at + 20)?.try_into().ok()?);
        let raw = u32::from_le_bytes(bytes.get(at + 20..at + 24)?.try_into().ok()?);
        sections.push((va, vsize, raw, raw_size));
    }
    Some((sections, rsrc_rva))
}

fn rva_to_offset(sections: &[(u32, u32, u32, u32)], rva: u32) -> Option<usize> {
    sections.iter().find_map(|&(va, vsize, raw, raw_size)| {
        (rva >= va && rva < va + vsize.max(raw_size)).then(|| raw as usize + (rva - va) as usize)
    })
}

fn run(program: &str, args: &[&str], cwd: &Path) -> Result<(), String> {
    run_env(
        program,
        &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        cwd,
        &[],
    )
}

/// 日志里的命令行要能直接复制重跑：带空格/引号的参数加引号，纯标识符保持原样。
fn quote(arg: &str) -> String {
    if !arg.is_empty() && arg.chars().all(is_plain_arg_char) {
        arg.to_string()
    } else {
        format!("{arg:?}")
    }
}

fn is_plain_arg_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '=' | ':' | ',' | '@' | '+')
}

fn run_env(
    program: &str,
    args: &[String],
    cwd: &Path,
    envs: &[(&str, String)],
) -> Result<(), String> {
    let shown: Vec<String> = args.iter().map(|arg| quote(arg)).collect();
    println!("+ {} {}", quote(program), shown.join(" "));
    let mut cmd = Command::new(program);
    cmd.args(args).current_dir(cwd).stdin(Stdio::null());
    for (key, value) in envs {
        cmd.env(key, value);
    }
    let status = cmd
        .status()
        .map_err(|e| format!("无法执行 {program}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} 退出码 {status}"))
    }
}

// ---------------------------------------------------------------- Kotlin 工具链

/// Android Studio 自带的 kotlinc 没有可执行位，而 `rune android build` 直接 exec 它。
/// 这里把 `KOTLIN_HOME` 指向一个影子目录：`bin/kotlinc` 是 `sh` 包装，`lib` 软链到真身。
fn kotlin_env(root: &Path) -> Result<Vec<(&'static str, String)>, String> {
    if env::var_os("KOTLIN_HOME").is_some() {
        return Ok(Vec::new());
    }
    let Some(home) = home_dir() else {
        return Ok(Vec::new());
    };
    let candidates = [
        home.join("Applications/Android Studio.app/Contents/plugins/Kotlin/kotlinc"),
        PathBuf::from("/Applications/Android Studio.app/Contents/plugins/Kotlin/kotlinc"),
    ];

    for dir in candidates {
        let kotlinc = dir.join("bin/kotlinc");
        if !kotlinc.is_file() {
            continue;
        }
        if executable(&kotlinc) {
            return Ok(vec![("KOTLIN_HOME", dir.to_string_lossy().into_owned())]);
        }
        let shim = root.join("target/kotlin-home");
        let bin = shim.join("bin/kotlinc");
        fs::create_dir_all(shim.join("bin")).map_err(|e| e.to_string())?;
        let script = format!("#!/bin/sh\nexec sh \"{}\" \"$@\"\n", kotlinc.display());
        fs::write(&bin, script).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755))
                .map_err(|e| e.to_string())?;
            let _ = fs::remove_file(shim.join("lib"));
            std::os::unix::fs::symlink(dir.join("lib"), shim.join("lib"))
                .map_err(|e| e.to_string())?;
        }
        return Ok(vec![("KOTLIN_HOME", shim.to_string_lossy().into_owned())]);
    }
    // 交给 rune 报错：它会提示安装 kotlinc 或设置 KOTLIN_HOME。
    Ok(Vec::new())
}

#[cfg(unix)]
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .map(|m| m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn executable(_: &Path) -> bool {
    true
}

// ---------------------------------------------------------------- 版本号

/// `version` 是唯一的版本来源：Cargo.toml。其余清单只被同步，不被手工编辑。
/// macOS 的 Info.plist 由 `rune bundle` 现场生成，所以不在这里同步。
fn version(root: &Path, args: &[String]) -> Result<(), String> {
    let Some(next) = args.first() else {
        let now = cargo_version(root)?;
        println!("当前版本 {now}（versionCode {}）", version_code(&now)?);
        return Ok(());
    };
    if let Some(extra) = args.get(1) {
        return Err(format!("只接受一个版本号，多余的参数：{extra}"));
    }
    let parts: Vec<&str> = next.split('.').collect();
    if parts.len() != 3 || parts.iter().any(|p| p.parse::<u32>().is_err()) {
        return Err(format!("版本号要写成 X.Y.Z：{next}"));
    }
    let code = version_code(next)?;
    let changed = sync_version(root, next)?;
    if changed.is_empty() {
        println!("版本已是 {next}（versionCode {code}），文件未改动");
    } else {
        println!(
            "版本 → {next}（versionCode {code}）：{}",
            changed.join("、")
        );
    }
    Ok(())
}

/// 把版本号写进三个清单，返回真正改过的文件。
fn sync_version(root: &Path, next: &str) -> Result<Vec<&'static str>, String> {
    let code = version_code(next)?;
    let mut changed = Vec::new();
    sync_cargo_version(root, next, &mut changed)?;
    sync_plist_version(root, next, &code, &mut changed)?;
    sync_android_version(root, next, &code, &mut changed)?;
    Ok(changed)
}

fn sync_cargo_version(
    root: &Path,
    next: &str,
    changed: &mut Vec<&'static str>,
) -> Result<(), String> {
    sync_file(root, "Cargo.toml", changed, |text| {
        set_cargo_version(text, next)
    })
}

fn sync_plist_version(
    root: &Path,
    next: &str,
    code: &u32,
    changed: &mut Vec<&'static str>,
) -> Result<(), String> {
    sync_file(root, "packaging/ios/Info.plist", changed, |text| {
        let text = set_plist_string(text, "CFBundleShortVersionString", next);
        Ok(set_plist_string(
            &text,
            "CFBundleVersion",
            &code.to_string(),
        ))
    })
}

fn sync_android_version(
    root: &Path,
    next: &str,
    code: &u32,
    changed: &mut Vec<&'static str>,
) -> Result<(), String> {
    sync_file(
        root,
        "packaging/android/AndroidManifest.xml",
        changed,
        |text| {
            let text = set_xml_attr(text, "android:versionCode", &code.to_string())?;
            set_xml_attr(&text, "android:versionName", next)
        },
    )
}

/// 读清单 → 改文本 → 内容变了才写回；三个清单只在「改哪几行」上不同。
fn sync_file(
    root: &Path,
    file: &'static str,
    changed: &mut Vec<&'static str>,
    transform: impl FnOnce(&str) -> Result<String, String>,
) -> Result<(), String> {
    let path = root.join(file);
    let text = fs::read_to_string(&path).map_err(|err| format!("{file}: {err}"))?;
    let text = transform(&text)?;
    write_if_changed(&path, &text, file, changed)
}

/// 内容没变就不写：重写未变的文件会把 mtime 推新，下一次 `cargo build` 整棵重编。
fn write_if_changed(
    path: &Path,
    text: &str,
    label: &'static str,
    changed: &mut Vec<&'static str>,
) -> Result<(), String> {
    if fs::read_to_string(path).is_ok_and(|old| old == text) {
        return Ok(());
    }
    fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    changed.push(label);
    Ok(())
}

fn cargo_version(root: &Path) -> Result<String, String> {
    let text = fs::read_to_string(root.join("Cargo.toml")).map_err(|e| e.to_string())?;
    package_key(&text, "version")
        .ok_or_else(|| "Cargo.toml 的 [package] 段里没有 version".to_string())
}

/// `[package]` 段里某个 `key = "value"` 的值。
fn package_key(text: &str, key: &str) -> Option<String> {
    let mut in_package = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_package = trimmed == "[package]";
            continue;
        }
        if !in_package {
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        if name.trim() != key {
            continue;
        }
        return value
            .trim()
            .strip_prefix('"')?
            .split('"')
            .next()
            .map(str::to_owned);
    }
    None
}

/// 只改 `[package]` 段里的 `version` 行，依赖表里的版本号不动；其余字节原样保留。
fn set_cargo_version(text: &str, next: &str) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut in_package = false;
    let mut replaced = false;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with('[') {
            in_package = trimmed.trim_end() == "[package]";
        }
        if in_package && !replaced {
            if let Some((name, _)) = line.split_once('=') {
                if name.trim() == "version" {
                    let indent = &line[..line.len() - trimmed.len()];
                    let newline = if line.ends_with('\n') { "\n" } else { "" };
                    out.push_str(&format!("{indent}version = \"{next}\"{newline}"));
                    replaced = true;
                    continue;
                }
            }
        }
        out.push_str(line);
    }
    if replaced {
        Ok(out)
    } else {
        Err("Cargo.toml 的 [package] 段里没有 version".into())
    }
}

/// 0.1.0 → 100，与 scripts/lib.sh 的 `ander_version_code` 一致。
fn version_code(v: &str) -> Result<u32, String> {
    let mut it = v.split('.');
    let mut num = || -> Result<u32, String> {
        it.next()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| format!("版本号要写成 X.Y.Z：{v}"))
    };
    Ok(num()? * 10_000 + num()? * 100 + num()?)
}

fn set_plist_string(text: &str, key: &str, value: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        out.push_str(line);
        out.push('\n');
        if line.trim() == format!("<key>{key}</key>") {
            if let Some(old) = lines.next() {
                let indent: String = old.chars().take_while(|c| c.is_whitespace()).collect();
                out.push_str(&format!("{indent}<string>{value}</string>\n"));
            }
        }
    }
    out
}

/// 把 `attr="..."` 的值换成 `value`，不依赖旧值（幂等）。
fn set_xml_attr(text: &str, attr: &str, value: &str) -> Result<String, String> {
    let needle = format!("{attr}=\"");
    let start = text
        .find(&needle)
        .ok_or_else(|| format!("清单里找不到 {attr}"))?
        + needle.len();
    let len = text[start..]
        .find('"')
        .ok_or_else(|| format!("{attr} 的值没有闭合引号"))?;
    Ok(format!(
        "{}{}{}",
        &text[..start],
        value,
        &text[start + len..]
    ))
}

// ---------------------------------------------------------------- 图标

const ICON_SIZES: [u32; 6] = [16, 32, 64, 128, 256, 512];

/// 从 `assets/icon-1024.png` 派生所有平台图标。只依赖 macOS 自带的 sips / iconutil。
fn icons(root: &Path) -> Result<(), String> {
    let src = root.join("assets/icon-1024.png");
    if !src.is_file() {
        return Err("缺少 assets/icon-1024.png（先用 SVG 工具从 assets/icon.svg 导出）".into());
    }
    if !in_path("sips") || !in_path("iconutil") {
        return Err("重生成图标需要 macOS 自带的 sips 与 iconutil".into());
    }
    // 带 pid：两个终端同时跑 `cargo pkg icons` 不会互删对方的中间产物。
    let tmp = std::env::temp_dir().join(format!("ander-iconset-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;

    let resize = |size: u32, out: &Path| -> Result<(), String> {
        run(
            "sips",
            &[
                "-z",
                &size.to_string(),
                &size.to_string(),
                &src.to_string_lossy(),
                "--out",
                &out.to_string_lossy(),
            ],
            root,
        )
    };

    // macOS .icns：16..512 各带 @2x。
    let iconset = tmp.join("AppIcon.iconset");
    fs::create_dir_all(&iconset).map_err(|e| e.to_string())?;
    for size in ICON_SIZES {
        resize(size, &iconset.join(format!("icon_{size}x{size}.png")))?;
        resize(
            size * 2,
            &iconset.join(format!("icon_{size}x{size}@2x.png")),
        )?;
    }
    run(
        "iconutil",
        &[
            "-c",
            "icns",
            &iconset.to_string_lossy(),
            "-o",
            &root.join("packaging/macos/AppIcon.icns").to_string_lossy(),
        ],
        root,
    )?;

    // 运行时 / 文档用 256。
    resize(256, &root.join("assets/icon-256.png"))?;

    // Android mipmap（mdpi..xxxhdpi）。
    for (density, size) in [
        ("mdpi", 48),
        ("hdpi", 72),
        ("xhdpi", 96),
        ("xxhdpi", 144),
        ("xxxhdpi", 192),
    ] {
        let dir = root
            .join("packaging/android/res")
            .join(format!("mipmap-{density}"));
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        resize(size, &dir.join("ic_launcher.png"))?;
    }

    // iOS：单张 1024。
    fs::copy(
        &src,
        root.join("packaging/ios/AppIcon.appiconset/icon-1024.png"),
    )
    .map_err(|e| e.to_string())?;

    // Windows .ico：PNG 内嵌的多尺寸图标。
    let mut images = Vec::new();
    for size in [16u32, 24, 32, 48, 64, 128, 256] {
        let png = tmp.join(format!("win-{size}.png"));
        resize(size, &png)?;
        images.push((size, fs::read(&png).map_err(|e| e.to_string())?));
    }
    fs::write(root.join("packaging/windows/ander.ico"), ico(&images)).map_err(|e| e.to_string())?;

    let _ = fs::remove_dir_all(&tmp);
    println!("图标已重生成：icns / 256 png / android mipmap / ios appiconset / windows ico");
    Ok(())
}

/// 最小 ICO 写入：ICONDIR + 每张图一条 16 字节的 ICONDIRENTRY，负载是 PNG。
fn ico(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, png) in images {
        let dim = if *size >= 256 { 0 } else { *size as u8 };
        out.push(dim);
        out.push(dim);
        out.push(0);
        out.push(0);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in images {
        out.extend_from_slice(png);
    }
    out
}

// ---------------------------------------------------------------- 验证

/// 测试 + 三个场景的无头快照；快照强制 CPU 渲染（老 macOS 的 Metal 探测会崩）。
fn verify(root: &Path) -> Result<(), String> {
    run("cargo", &["test"], root)?;
    // 三个场景共用一个二进制：`cargo run` 每种场景都要再走一遍 cargo 的锁与版本检查。
    run("cargo", &["build"], root)?;
    let bin = root
        .join("target/debug")
        .join(format!("ander{}", env::consts::EXE_SUFFIX));
    let out = std::env::temp_dir();
    for scene in ["home", "settings", "rent"] {
        let png = out.join(format!("ander-verify-{scene}.png"));
        let _ = fs::remove_file(&png);
        let status = Command::new(&bin)
            .args([
                "--snap",
                &png.to_string_lossy(),
                "--scene",
                scene,
                "--size",
                "1120x736",
                "--scale",
                "1",
            ])
            .env(
                "RUNE_CPU_FIRST",
                std::env::var("RUNE_CPU_FIRST").unwrap_or_else(|_| "only".into()),
            )
            .current_dir(root)
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("场景 {scene} 快照失败"));
        }
        let bytes = fs::metadata(&png).map(|m| m.len()).unwrap_or(0);
        if bytes < 5_000 {
            return Err(format!(
                "场景 {scene} 快照只有 {bytes} 字节，疑似空白：{}",
                png.display()
            ));
        }
        println!("==> {scene}: {} KiB", bytes / 1024);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = "[package]\nname = \"ander\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nander = { version = \"9.9.9\" }\n";

    #[test]
    #[cfg(unix)]
    fn in_path_finds_programs_without_running_them() {
        assert!(in_path("sh"));
        assert!(!in_path("ander-no-such-program-xyz"));
    }

    /// 造一个只有 `.rsrc` 段的最小 PE32+。资源树是标准的三张目录表
    /// （类型 → 名字 → 语言 → 数据）；`with_language=false` 模拟旧生成器少写语言表。
    #[test]
    fn resource_entry_kind_follows_high_bit() {
        assert!(entry_is_dir(0x8000_0000));
        assert!(!entry_is_dir(0x0000_0010));
    }

    fn pe_with_manifest(manifest: &[u8], with_language: bool) -> Vec<u8> {
        fn put(bytes: &mut [u8], at: usize, value: u32) {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        let (leaf, blob) = if with_language { (72, 88) } else { (48, 64) };
        let mut rsrc = vec![0u8; 0x100];
        // 根表：类型 24（RT_MANIFEST）→ 名字表。
        rsrc[14..16].copy_from_slice(&1u16.to_le_bytes());
        put(&mut rsrc, 16, 24);
        put(&mut rsrc, 20, 0x8000_0018);
        // 名字表：名字 1 → 语言表（或直接指向数据条目）。
        rsrc[38..40].copy_from_slice(&1u16.to_le_bytes());
        put(&mut rsrc, 40, 1);
        if with_language {
            put(&mut rsrc, 44, 0x8000_0030);
            // 语言表：1033 → 数据条目。
            rsrc[62..64].copy_from_slice(&1u16.to_le_bytes());
            put(&mut rsrc, 64, 1033);
            put(&mut rsrc, 68, leaf as u32);
        } else {
            put(&mut rsrc, 44, leaf as u32);
        }
        put(&mut rsrc, leaf, 0x1000 + blob as u32);
        put(&mut rsrc, leaf + 4, manifest.len() as u32);
        rsrc[blob..blob + manifest.len()].copy_from_slice(manifest);

        let raw = 0x400usize;
        let mut pe = vec![0u8; raw];
        pe[0x3c..0x40].copy_from_slice(&0x40u32.to_le_bytes());
        pe[0x40..0x44].copy_from_slice(b"PE\0\0");
        pe[0x44..0x46].copy_from_slice(&0x8664u16.to_le_bytes());
        pe[0x46..0x48].copy_from_slice(&1u16.to_le_bytes());
        pe[0x54..0x56].copy_from_slice(&0xF0u16.to_le_bytes());
        let opt = 0x58;
        pe[opt..opt + 2].copy_from_slice(&0x20bu16.to_le_bytes());
        pe[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes());
        let dirs = opt + 112;
        pe[dirs + 16..dirs + 20].copy_from_slice(&0x1000u32.to_le_bytes());
        pe[dirs + 20..dirs + 24].copy_from_slice(&(rsrc.len() as u32).to_le_bytes());
        let table = opt + 0xF0;
        pe[table..table + 8].copy_from_slice(b".rsrc\0\0\0");
        pe[table + 8..table + 12].copy_from_slice(&(rsrc.len() as u32).to_le_bytes());
        pe[table + 12..table + 16].copy_from_slice(&0x1000u32.to_le_bytes());
        pe[table + 16..table + 20].copy_from_slice(&(rsrc.len() as u32).to_le_bytes());
        pe[table + 20..table + 24].copy_from_slice(&(raw as u32).to_le_bytes());
        pe.extend(rsrc);
        pe
    }

    #[test]
    fn windows_manifest_is_read_through_the_language_level() {
        let manifest = br#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1">
            <assemblyIdentity name="Microsoft.Windows.Common-Controls"/>
        </assembly>"#;
        let good = pe_with_manifest(manifest, true);
        assert_eq!(embedded_manifest(&good), Some(manifest.as_slice()));
        // 类型→名字→数据 的两层树 Windows 查不到：必须判失败。
        assert_eq!(embedded_manifest(&pe_with_manifest(manifest, false)), None);
        // 非 PE、lfanew 越界、截断的段表都不能读出去。
        assert_eq!(embedded_manifest(b"MZ"), None);
        let mut beyond = vec![0u8; 0x40];
        beyond[0x3c..0x40].copy_from_slice(&0xffffu32.to_le_bytes());
        assert_eq!(embedded_manifest(&beyond), None);
        let mut cut = good;
        cut.truncate(0x150);
        assert_eq!(embedded_manifest(&cut), None);
    }

    #[test]
    fn all_packaging_always_asks_for_the_dmg() {
        assert_eq!(with_dmg(&["--release".into()]), ["--release", "--dmg"]);
        // 已经写了 dmg 就不重复：重复参数会让下游命令拿到两遍。
        assert_eq!(
            with_dmg(&["--release".into(), "--dmg".into()]),
            ["--release", "--dmg"]
        );
    }

    #[test]
    fn all_packaging_accepts_only_global_flags() {
        assert!(all_flags(&[]).unwrap().is_empty());
        assert_eq!(all_flags(&["--debug".into()]).unwrap(), ["--debug"]);
        assert_eq!(all_flags(&["--dry-run".into()]).unwrap(), ["--dry-run"]);
        // 平台专属开关混进 all 会让别的平台收到不认识的参数：`rune bundle --dmg`
        // 直接报 unknown argument，整步失败。
        let err = all_flags(&["--dmg".into()]).unwrap_err();
        assert!(err.contains("--dmg"), "{err}");
        assert!(all_flags(&["--release".into(), "--debug".into()]).is_err());
    }

    #[test]
    fn subcommands_default_to_release_and_take_debug_opt_in() {
        // 打包命令的产物就是交付物：不写开关按 release，`--debug` 才给调试版。
        assert_eq!(profile_of(&[]), Ok(Profile::Release));
        assert_eq!(profile_of(&["--debug".into()]), Ok(Profile::Debug));
        assert_eq!(profile_of(&["--release".into()]), Ok(Profile::Release));
        assert!(profile_of(&["--release".into(), "--debug".into()]).is_err());
    }

    #[test]
    fn all_packaging_summarizes_only_real_failures() {
        assert_eq!(failure_summary(&[]), None);
        let one = [("Windows", "缺少 ander.exe".to_string())];
        assert_eq!(
            failure_summary(&one).as_deref(),
            Some("1 个平台打包失败：Windows（缺少 ander.exe）")
        );
        let two = [
            ("Windows", "缺少 ander.exe".to_string()),
            ("iOS", "未生成 libander.a".to_string()),
        ];
        assert_eq!(
            failure_summary(&two).as_deref(),
            Some("2 个平台打包失败：Windows（缺少 ander.exe）、iOS（未生成 libander.a）")
        );
    }

    #[test]
    fn version_bump_touches_only_the_package_line() {
        let next = set_cargo_version(MANIFEST, "1.2.3").expect("包段里有 version");
        assert_eq!(
            next,
            "[package]\nname = \"ander\"\nversion = \"1.2.3\"\nedition = \"2024\"\n\n[dependencies]\nander = { version = \"9.9.9\" }\n"
        );
        assert_eq!(package_key(&next, "version").as_deref(), Some("1.2.3"));
    }

    #[test]
    fn wasm_bindgen_version_skips_backend_package() {
        let lock = "[[package]]\nname = \"wasm-bindgen-backend\"\nversion = \"9.9.9\"\n\n[[package]]\nname = \"wasm-bindgen\"\nversion = \"0.2.130\"\n";
        assert_eq!(wasm_bindgen_version_in(lock).as_deref(), Some("0.2.130"));
        assert_eq!(wasm_bindgen_version_in("[[package]]\nname = \"x\"\n"), None);
        // 没有 `[[package]]` 头的 `version` 不属于任何包，不能当 wasm-bindgen。
        assert_eq!(wasm_bindgen_version_in("version = \"9.9.9\"\n"), None);
    }

    #[test]
    fn linux_default_triple_matches_host_arch() {
        assert_eq!(linux_triple_for("x86_64"), "x86_64-unknown-linux-gnu");
        assert_eq!(linux_triple_for("aarch64"), "aarch64-unknown-linux-gnu");
        assert_eq!(linux_triple_for("i686"), "x86_64-unknown-linux-gnu");
        assert_eq!(target_arch(linux_triple_for("aarch64")), Some("aarch64"));
    }

    #[test]
    fn deb_arch_comes_from_target_triple() {
        assert_eq!(target_arch("x86_64-unknown-linux-gnu"), Some("x86_64"));
        assert_eq!(target_arch("aarch64-unknown-linux-gnu"), Some("aarch64"));
        assert_eq!(target_arch("x86_64-pc-windows-msvc"), Some("x86_64"));
        assert_eq!(target_arch("riscv64gc-unknown-linux-gnu"), None);
    }

    #[test]
    fn deb_artifact_name_follows_rune_naming() {
        assert_eq!(
            deb_file_name("ander", "0.1.0", "x86_64").as_deref(),
            Some("ander_0.1.0_amd64.deb")
        );
        assert_eq!(
            deb_file_name("My_App", "1.2.3", "aarch64").as_deref(),
            Some("my-app_1.2.3_arm64.deb")
        );
        assert_eq!(deb_file_name("ander", "0.1.0", "riscv64"), None);
        assert!(linux_wants_deb(&[String::from("--release")]));
        assert!(!linux_wants_deb(&[
            String::from("--format"),
            String::from("appimage")
        ]));
        assert!(linux_wants_deb(&[String::from("--format=deb,appimage")]));
        assert_eq!(deb_name(" a "), "rune-a");
        assert_eq!(deb_name("???"), "rune-app");
    }

    #[test]
    fn linux_injects_deb_unless_format_given() {
        let args = [String::from("--dry-run")];
        assert_eq!(linux_formats(&args), ["--format", "deb"]);
        let args = [String::from("--format"), String::from("appimage")];
        assert!(linux_formats(&args).is_empty());
        let args = [String::from("--format=appimage")];
        assert!(linux_formats(&args).is_empty());
    }

    #[test]
    fn windows_plan_matches_host_and_profile() {
        let (program, args) = windows_build_plan("release", "x86_64-pc-windows-msvc");
        assert_eq!(program, "cargo");
        assert_eq!(
            args,
            [
                if cfg!(windows) { "build" } else { "xwin" },
                "build",
                "--release",
                "--target",
                "x86_64-pc-windows-msvc"
            ]
            .map(String::from)
            .to_vec()
        );
        let (_, debug) = windows_build_plan("debug", "aarch64-pc-windows-msvc");
        assert!(!debug.iter().any(|a| a == "--release"));
    }

    #[test]
    fn version_bump_skips_version_outside_package() {
        let text = "[workspace.package]\nversion = \"9.9.9\"\n\n[package]\nname = \"ander\"\nversion = \"0.1.0\"\n";
        let next = set_cargo_version(text, "2.0.0").expect("包段里有 version");
        assert!(next.contains("version = \"9.9.9\""));
        assert!(next.contains("version = \"2.0.0\""));
    }

    #[test]
    fn version_bump_is_idempotent() {
        let once = set_cargo_version(MANIFEST, "0.1.0").expect("包段里有 version");
        assert_eq!(once, MANIFEST);
        let twice = set_cargo_version(&once, "0.1.0").expect("包段里有 version");
        assert_eq!(twice, once);
    }

    #[test]
    fn plist_and_manifest_writes_are_idempotent() {
        let plist = "<key>CFBundleVersion</key>\n    <string>1</string>\n";
        let plist = set_plist_string(plist, "CFBundleVersion", "100");
        assert_eq!(
            plist,
            "<key>CFBundleVersion</key>\n    <string>100</string>\n"
        );

        let xml = "<manifest android:versionCode=\"1\" android:versionName=\"0.1.0\">";
        let xml = set_xml_attr(xml, "android:versionCode", "100").expect("清单里有 versionCode");
        let xml = set_xml_attr(&xml, "android:versionName", "0.1.0").expect("清单里有 versionName");
        assert_eq!(
            xml,
            "<manifest android:versionCode=\"100\" android:versionName=\"0.1.0\">"
        );
    }

    #[test]
    fn mac_dmg_follows_out_dir() {
        let root = Path::new("/repo");
        let parsed =
            parse_mac(root, &["--dmg".into(), "--out-dir".into(), "out".into()]).expect("参数合法");
        assert!(parsed.dmg);
        assert_eq!(parsed.out, root.join("out"));
        assert_eq!(parsed.passthrough, ["--out-dir", "out"]);
        assert_eq!(
            parse_mac(root, &[]).expect("参数合法").out,
            root.join("dist")
        );
        assert!(parse_mac(root, &["--out-dir".into()]).is_err());
    }

    #[test]
    fn flag_values_never_dangle() {
        assert_eq!(required_value(&[], "--target"), Ok(None));
        assert_eq!(
            required_value(
                &["--target".into(), "aarch64-pc-windows-msvc".into()],
                "--target"
            ),
            Ok(Some("aarch64-pc-windows-msvc"))
        );
        assert_eq!(
            required_value(&["--target=aarch64-pc-windows-msvc".into()], "--target"),
            Ok(Some("aarch64-pc-windows-msvc"))
        );
        let dangling = required_value(&["--bin-path".into()], "--bin-path").expect_err("缺值");
        assert!(dangling.contains("--bin-path"), "{dangling}");
    }

    #[test]
    fn logged_commands_quote_arguments_with_spaces() {
        assert_eq!(quote("cargo"), "cargo");
        assert_eq!(quote("/a b/rune"), "\"/a b/rune\"");
        assert_eq!(quote(""), "\"\"");
        assert_eq!(quote("a'b"), "\"a'b\"");
    }

    #[test]
    fn cargo_home_prefers_the_variable_and_falls_back_to_profile() {
        assert_eq!(
            cargo_home_from(Some("/c".into()), Some("/h".into())),
            Some(PathBuf::from("/c"))
        );
        assert_eq!(
            cargo_home_from(None, Some("/h".into())),
            Some(PathBuf::from("/h/.cargo"))
        );
        assert_eq!(cargo_home_from(None, None), None);
        assert_eq!(
            home_dir_from(None, Some("C:\\Users\\a".into())),
            Some(PathBuf::from("C:\\Users\\a"))
        );
        assert_eq!(
            home_dir_from(Some("/h".into()), Some("C:\\Users\\a".into())),
            Some(PathBuf::from("/h"))
        );
    }

    #[test]
    fn plain_arg_chars_are_identifiers_and_path_punctuation() {
        for c in ['a', 'Z', '0', '-', '_', '.', '/', '=', ':', ',', '@', '+'] {
            assert!(is_plain_arg_char(c), "{c:?}");
        }
        for c in [' ', '"', '\'', '\\', '$', '&', ';'] {
            assert!(!is_plain_arg_char(c), "{c:?}");
        }
    }

    #[test]
    fn mac_flag_parsing_keeps_defaults_and_passthrough() {
        let root = Path::new("/repo");
        let plain = parse_mac(root, &[]).expect("参数合法");
        assert!(!plain.dmg && !plain.debug && !plain.dry_run);
        assert_eq!(plain.out, root.join("dist"));

        let debug =
            parse_mac(root, &["--debug".into(), "-o".into(), "out".into()]).expect("参数合法");
        assert!(debug.debug);
        assert_eq!(debug.out, root.join("out"));
        assert_eq!(debug.passthrough, ["-o", "out"]);

        let dry = parse_mac(root, &["--dry-run".into(), "--dmg".into()]).expect("参数合法");
        assert!(dry.dry_run && dry.dmg);
    }

    #[test]
    fn version_codes_match_the_store_formula() {
        assert_eq!(version_code("0.1.0"), Ok(100));
        assert_eq!(version_code("1.2.3"), Ok(10203));
        assert_eq!(version_code("12.34.56"), Ok(123456));
        assert!(version_code("1.2").is_err());
        assert!(version_code("1.2.x").is_err());
    }

    #[test]
    fn version_sync_touches_only_files_whose_text_changed() {
        let root = std::env::temp_dir().join(format!("ander-xtask-version-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("packaging/ios")).unwrap();
        fs::create_dir_all(root.join("packaging/android")).unwrap();
        fs::write(root.join("Cargo.toml"), MANIFEST).unwrap();
        fs::write(
            root.join("packaging/ios/Info.plist"),
            "<key>CFBundleShortVersionString</key>\n    <string>0.1.0</string>\n\
             <key>CFBundleVersion</key>\n    <string>100</string>\n",
        )
        .unwrap();
        fs::write(
            root.join("packaging/android/AndroidManifest.xml"),
            "<manifest android:versionCode=\"100\" android:versionName=\"0.1.0\">",
        )
        .unwrap();

        // 写同一个版本不该产生任何写操作：重写会把 mtime 推新，触发整棵重编。
        assert!(sync_version(&root, "0.1.0").expect("清单齐全").is_empty());

        let changed = sync_version(&root, "0.2.0").expect("清单齐全");
        assert_eq!(changed.len(), 3, "{changed:?}");
        let cargo = fs::read_to_string(root.join("Cargo.toml")).expect("可读");
        assert!(cargo.contains("version = \"0.2.0\""), "{cargo}");
        let manifest =
            fs::read_to_string(root.join("packaging/android/AndroidManifest.xml")).expect("可读");
        assert_eq!(
            manifest,
            "<manifest android:versionCode=\"200\" android:versionName=\"0.2.0\">"
        );
        assert!(sync_version(&root, "0.2.0").expect("清单齐全").is_empty());

        let _ = fs::remove_dir_all(&root);
    }
}
