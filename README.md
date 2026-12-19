# Ander

个人工具集：一个用 [Rune](https://github.com/anomalyco/rune)（原生 GPU 渲染的 Rust UI）写的跨平台应用。
一套 Rust 代码同时跑在 macOS / Windows / iOS / Android 上，工具以插件方式加入。

## 平台支持

| 平台 | 状态 | 说明 |
| --- | --- | --- |
| macOS 13+ | ✅ 构建、`.app` 打包、ad-hoc 签名已验证 | 低于 13 的 Metal 后端会在适配器探测阶段失败，界面无法启动 |
| Windows 10 / 11 (x64) | ✅ 走 `win32` + DX12 后端 | 需在 Windows 上构建（或交叉编译 + MSVC 链接器）；本仓库未在 Windows 实机验证 |
| iOS 16+ | ✅ `aarch64-apple-ios` 静态库交叉编译已验证 | 打包脚本产出静态库 + Xcode 模板（`packaging/ios/`） |
| Android 8.0+ (API 26) | ✅ `arm64-v8a` 交叉编译 + 签名 APK 已验证 | 需 NDK、SDK build-tools ≥ 35、kotlinc（自动找 Android Studio 自带的） |
| HarmonyOS NEXT | ❌ 暂不支持 | Rune 没有 OHOS 后端（见下文「鸿蒙」） |
| Web (wasm32) | 🧪 可编译，未做场景验证 | `wasm_start` 已导出；桌面外壳布局在浏览器里未经验证 |

## cargo 命令

`cargo` 支持两类自定义入口，本仓库都用上了：`[alias]`（短命令）与一个 `xtask` 二进制（真正的脚本宿主，
见 `tools/xtask`，无第三方依赖）。所以下面这些命令在任何平台都成立，不需要 `npm`/`make`。

```sh
# 日常
cargo run                                  # 桌面运行
cargo test                                 # 单元测试 + 无窗口 UI 测试（17 个）
cargo run --release                        # 日常使用建议这个，渲染更顺

# 无头工具（无窗口 / 无显卡）
cargo snap out.png --size 1120x736 --theme dark   # = cargo run -- --snap ...
cargo tree out.json --scene rent                  # = cargo run -- --tree ...
cargo scenes                                      # = cargo run -- --list-scenes

# 打包与维护：cargo pkg <子命令>，转发给 Rune 官方 CLI
cargo pkg mac     [--release] [--dmg]   # macOS .app + dmg（rune bundle）
cargo pkg android [--abi arm64-v8a] [--release]
cargo pkg ios     [--release] [--out DIR]
cargo pkg windows [--release]           # exe + zip + setup.exe（rune bundle）
cargo pkg icons                         # 从 assets/icon-1024.png 重生成所有平台图标
cargo pkg version 0.2.0                 # 同步 Cargo.toml / iOS Info.plist / AndroidManifest
cargo pkg verify                        # cargo test + 三个场景的快照体检
```

`cargo pkg` 定义在 `.cargo/config.toml`，等价于
`cargo run --quiet --manifest-path tools/xtask/Cargo.toml --`；`cargo pkg --help` 列出全部子命令。

打包本体不自研：macOS / Windows / Linux 交给 Rune 官方 CLI 的 `rune bundle`，Android 交给 `rune android build`
（配置在 `rune.toml`）。`cargo pkg` 只负责定位/安装与 `Cargo.toml` 同 rev 的 `rune`（装进 `target/rune-cli`，
不依赖 PATH）、补齐本机工具链环境、维护版本号唯一来源。首次打包会多花 1–2 分钟编译这个 CLI。

快捷键：`⌘/Ctrl ,` 打开设置页；工具栏太阳/月亮/自动图标循环 `跟随系统 → 浅色 → 深色`。

### 无头渲染（不需要显示器 / 显卡）

`--snap` 与 `--tree` 走 Rune 的真实布局与渲染管线，但用 `CpuPainter` 出图，不打开窗口：

```sh
RUNE_CPU_FIRST=only cargo snap out.png --scene settings --theme dark
```

- **为什么要这个环境变量**：Rune 的无头渲染默认仍会探测 GPU。macOS 13 以下的 Metal 探测会崩（`MACOS_FLOOR = 13`），
  所以老系统或没有可用适配器的机器上必须 `RUNE_CPU_FIRST=only`（等价于 `App::cpu_first(CpuFirst::Only)`）。
  `cargo pkg verify` 已默认带上它。
- **可复现**：命令行里出现 `--snap` / `--tree` / `--script` 等工具参数时，App 用内存偏好启动，
  不会读也不会改写你的真实设置，快照只由 `--scene` / `--theme` / `--size` 决定。
- **帧耗时自检**：每次运行 Rune 都会打印 `frame cpu mean/p95`，例如
  `first frame 63.67 ms, frame cpu mean 63.667 ms`。这就是「卡不卡」的客观指标。
- **实测（本机 macOS 12.6，1120×736）**：依赖未优化时首帧 907 ms；给依赖开 `opt-level = 3` 后 63 ms。
  剩下的时间几乎全在 CPU 光栅化：进程内重建整棵界面 + 布局只需 11.5 ms（空白 `el()` 为 0.3 ms），
  由 `--snap` 报出的几十毫秒是软渲染画字，GPU 路径上不存在。

### 性能

- `[profile.dev.package."*"] opt-level = 3`：Rune 自身在未优化构建下单帧要几百毫秒，`cargo run` 会明显卡顿；
  这个设置让依赖始终优化、本 crate 保留调试信息。改完第一次构建会久一些，之后正常。
- 界面是保留模式（retained），只有状态变化才重跑 `view` 并重新布局；空闲帧不重绘（`at-rest frames` 为 0 即证明）。
- 视图里不缓存派生数据：金额、搜索结果每次现算，代价是几次浮点运算，换取不会出现两份真相。
- 滚动与悬停走 Rune 的 `Live` 通道，不触发 `view` 重跑。

### 目录

```
src/
  app.rs          外壳：分栏布局、导航、快捷键与启动
  app/tests.rs    外壳测试：真实运行时 + 无障碍树
  state.rs        唯一可变状态（页面/搜索/主题/工具状态）与偏好持久化
  theme.rs        深浅调色板
  settings.rs     设置页：外观（跟随系统/浅色/深色）与关于
  plugins/        工具注册表；每个工具一个自包含模块，纯计算与渲染分离
  ui.rs           与业务无关的排版、金额格式化等小工具
  icons.rs        线性图标
assets/           图标源（icon.svg）、1024 源 PNG、运行时 256 PNG
packaging/
  macos/          AppIcon.icns
  android/        AndroidManifest.xml、res/mipmap-*
  ios/            Info.plist、AnderView.swift、AppIcon.appiconset
  windows/        ander.ico、ander.rc（由 build.rs 编进 exe）
tools/xtask/      cargo pkg 的实现（含上游没有的 iOS 打包）
rune.toml         rune bundle / rune android build 的配置
build.rs          仅 windows 目标：嵌入 exe 图标
.cargo/config.toml  cargo 别名
```

### 图标

图标是一张 1024×1024 的圆角方形渐变底 + 白色「A」，源文件 `assets/icon.svg`，派生文件已入库：

| 平台 | 文件 | 接线 |
| --- | --- | --- |
| macOS（Dock / Finder） | `packaging/macos/AppIcon.icns` | `rune bundle --icon` 复制进 `Contents/Resources/` 并写进 Info.plist 的 `CFBundleIconFile` |
| 运行时窗口 / 任务栏 | `assets/icon-256.png` | `app()` 里 `rune::set_app_icon(include_bytes!(..))` |
| Windows 可执行文件 | `packaging/windows/ander.ico` | `ander.rc`（`1 ICON "ander.ico"`）由 `build.rs` 在 windows 目标上编进 exe |
| Android | `packaging/android/res/mipmap-*/ic_launcher.png` | 清单 `android:icon="@mipmap/ic_launcher"` |
| iOS | `packaging/ios/AppIcon.appiconset/` | 打包脚本把整个 appiconset 拷进 Xcode 模板 |

改图标只需重画 `assets/icon.svg`，导出为 `assets/icon-1024.png`（透明背景），然后：

```sh
cargo pkg icons
```

一条命令覆盖 icns（16–512 含 @2x）、256 运行时 PNG、五档 Android mipmap、iOS 1024、Windows 多尺寸 ico
（只依赖 macOS 自带的 `sips` / `iconutil`）。

### 加一个工具

1. 新建 `src/plugins/<id>/mod.rs`，导出 `pub static TOOL: Tool`、`State`、`render`：

```rust
pub static TOOL: Tool = Tool {
    id: "todo",
    title: "待办",
    blurb: "一句话说明这个工具做什么。",
    group: Group::Life,
    icon: &crate::icons::HOME,
    keywords: &["todo", "待办"],
    render,
};
```

2. 把 `&todo::TOOL` 加进 `src/plugins/mod.rs` 的 `TOOLS`。
3. 在 `Tools` 里加 `pub todo: todo::State` 字段，并同步 `load` / `save`。

纯计算放模块内的 `calc.rs`，用普通单元测试覆盖；`render` 只读状态，派生数据现算不缓存。

## 打包

配置在 `rune.toml`：`[bundle]`（macOS / Windows 的名称、id、图标、类别、版权、输出目录）与
`[android]`（清单、资源、ABI、输出目录）。命令行只覆盖本次需要的项。

版本号只有一处来源：`Cargo.toml` 的 `version`。`cargo pkg version X.Y.Z` 同步 iOS `Info.plist` 与
`AndroidManifest.xml`（`versionCode = major*10000 + minor*100 + patch`）；macOS 的 `Info.plist` 与 Windows
安装器由 `rune bundle` 现场生成，`cargo pkg mac` 把同一个 versionCode 作为 `--build-version` 传进去。

每次打包都会写 `dist/ander.bundle.json`：每个产物的字节数、`sha256`、`blake3` 与 `target_key`，
发布时直接贴，不需要自己算校验和。

### macOS

```sh
cargo pkg mac --release          # → dist/Ander.app + dist/ander.bundle.json
cargo pkg mac --release --dmg    # → 另加 dist/ander-macos-x86_64.dmg
```

`--dmg` 必须配 `--release`：debug 二进制带完整调试信息（约 85 MB），上游 `hdiutil create -srcfolder`
按源目录估算卷大小且不留余量，会以「设备上无剩余空间」失败（macOS 12.6 实测复现）。
`cargo pkg mac` 对 `--dmg` 不带 `--release` 的组合直接报错，不让它烂在 hdiutil 里。

`rune bundle` 做的事：`cargo build` → 生成 `Info.plist`（显示名、bundle id、最低系统 13.0、类别、版权、图标）
→ 组装 `.app`（`MacOS/ander`、`PkgInfo`、`Resources/AppIcon.icns`）→ `codesign`（默认 ad-hoc，可选 hardened runtime）
→ `hdiutil` 出 dmg。签名与公证走环境变量和上游标志：

最低系统默认 13.0：Rune 的原生 Metal 后端写 MSL 3.0、预编译 metallib 也按 13 构建，低于 13 会被
`gate()` 踢到 wgpu——而该 rev 已把 Apple 的 wgpu 回退退役（`wgpu-metal-fallback` 是空别名），
实际得到 CPU 渲染器。要在 macOS 12 上跑（开发机就是 12.6）：

```sh
cargo pkg mac --release --min-macos 12.0   # Info.plist 写 12.0，LaunchServices 才允许双击
```

实测 `LSMinimumSystemVersion=13.0` 时 `open` 报 `kLSIncompatibleSystemVersionErr (-10825)`；
改成 12.0 后能启动，但每帧走 CPU 软光栅（整窗重绘约 40–50 ms），只有 13+ 才是 GPU 路径。

```sh
APPLE_SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)" \
APPLE_NOTARY_PROFILE=AC_PASSWORD \
cargo pkg mac --release --dmg --notarize
```

### Windows

在 Windows 上（VS 2022 + “使用 C++ 的桌面开发”）：

```powershell
cargo pkg windows --release
# → dist/ander-windows-x86_64.zip（exe 目录）
# → dist/ander-windows-x86_64-setup.exe（自解压安装器，认 Authenticode 签名）
# → dist/ander.bundle.json
```

- exe 图标来自 `packaging/windows/ander.rc`，由 `build.rs` 在 windows 目标上编进去；exe 是 GUI 子系统（不会多一个控制台窗口）。
- exe 启动时先处理 `--install-windows` / `--uninstall`（`rune-update` 的 `win-install`，带 `RNWININSTALL_V1` 标记），
  所以 `setup.exe` 双击即可自解压安装，并写入 HKCU 的卸载项。
- 签名不需要 Windows：`WINDOWS_SIGN_TOOL=osslsigncode`（或 `jsign`）+ `WINDOWS_SIGN_PFX` +
  `WINDOWS_SIGN_PFX_PASS` 可在 macOS/Linux 上签 Windows 产物；也可以用 `WINDOWS_SIGN_CMD` 给任意命令行签名器。
- 从 macOS/Linux 交叉编译：`rustup target add x86_64-pc-windows-msvc` + `cargo xwin build --target x86_64-pc-windows-msvc`，
  然后把得到的 exe 交给 `cargo pkg windows`（存在 `target/x86_64-pc-windows-msvc/<profile>/ander.exe` 时自动用它打包，
  不再要求 Windows 主机）。

### Android

先决条件：`ANDROID_HOME`（SDK，含 `build-tools` ≥ 35 与至少一个 `platforms/android-*`）、NDK、JDK（`keytool`）、
以及 Rust 目标：

```sh
rustup target add aarch64-linux-android   # 真机
rustup target add x86_64-linux-android    # 模拟器
```

`kotlinc` 优先用 `KOTLIN_HOME` / PATH；都没有时 `cargo pkg android` 会自动使用 Android Studio 自带的
（`/Applications/Android Studio.app/Contents/plugins/Kotlin/kotlinc`）。它没有可执行位，
`cargo pkg` 会造一个 `target/kotlin-home` 影子目录（`bin/kotlinc` 是 `sh` 包装、`lib` 软链真身）交给上游。

```sh
cargo pkg android --abi arm64-v8a                # 调试包 → dist/ander-arm64-v8a.apk
cargo pkg android --abi arm64-v8a --release      # 发布包
cargo pkg android --abi arm64-v8a,x86_64         # 一个 universal APK 装两个 ABI
cargo pkg android --abi arm64-v8a --release --compact   # R8 压缩 dex + 压缩 .so，体积最小
adb install -r dist/ander-arm64-v8a.apk
```

`rune android build` 不需要 Gradle：`cargo build --target …` → 校验 `.so` 导出符号与 `DT_NEEDED`（缺库当场报错）
→ `llvm-strip` → `aapt2 compile/link`（`packaging/android/`）→ `kotlinc` 编译 Rune 的 Kotlin 宿主
（从 pinned rev 的 `rune` 源码里取）→ `d8`（可换 R8）→ `zipalign -P 16 4` → 签名。正式发布用自己的 keystore：

```sh
RUNE_ANDROID_KEYSTORE=~/keys/ander.jks RUNE_ANDROID_STORE_PASS=… \
RUNE_ANDROID_KEY_ALIAS=ander RUNE_ANDROID_KEY_PASS=… \
cargo pkg android --abi arm64-v8a --release
```

手机上的返回（Android 返回键 / 侧滑、iOS 边缘侧滑）由应用接管：不在工作台时回到工作台，
在工作台上把手势交还系统（Android 退到后台，保留界面状态）。

### iOS

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
cargo pkg ios --release
# → dist/ios/Ander.xcframework（有 xcodebuild 时）+ dist/ios/Template/（Info.plist、AppIcon、AnderView.swift）+ VERSION.txt
# 没有 xcodebuild 时：dist/ios/lib/{iphoneos,iphonesimulator}/libander.a
```

`cargo pkg ios` 直接构建两个目标（`IPHONEOS_DEPLOYMENT_TARGET=16.0`，模拟器用 `iphonesimulator` SDK），
不依赖 shell 脚本；缺目标或缺模板时报出可执行的修复命令。

Xcode 里新建 iOS App，链接上面的静态库与系统框架 `UIKit`、`QuartzCore`、`Metal`、`CoreText`、
`CoreGraphics`、`CoreFoundation`，然后把 `Template/AnderView.swift` 与 `Template/AppIcon.appiconset`
拖进工程（`AnderView` 内部调 `ander_create_view()`，见 `src/lib.rs`，唯一一处 `unsafe` 出口）。

### 鸿蒙（HarmonyOS NEXT）

**暂不支持**，且不是配置问题：

- Rune 的平台后端只有 macOS / win32 / x11 / wayland / android / ios / web（`crates/rune/src/platform/`），没有 OHOS；
- OHOS 的应用窗口要通过 ArkUI 的 `XComponent` 拿 `OH_NativeWindow`，再建 EGL/GLES 表面；Rune 的 Linux 路径假设 X11/Wayland，
  与之不兼容；
- Rust 侧 `aarch64-unknown-linux-ohos` 是 tier 3 目标（需 `-Z build-std`），能编译 `rune-rand` 等纯逻辑 crate，
  但 UI 需要新增一整套平台后端（窗口表面、输入、IME、安全区、无障碍、深色模式）。

要真正上鸿蒙，需要给 Rune 补一个 `platform/ohos` 后端（`NativeXComponent` → wgpu 表面 + ArkTS 宿主），
再加一个 `cargo pkg harmony`（DevEco 工程 + `.hap` 签名）。这笔工作量不在本仓库范围内。

## 发布

```sh
# 1. 改版本（唯一来源），同步各平台清单
cargo pkg version 0.2.0
# 2. 全绿再出包
cargo pkg verify
cargo pkg mac --release --dmg
cargo pkg android --abi arm64-v8a --release
# 3. 打 tag 并上传产物（校验和见 dist/ander.bundle.json）
git tag -a v0.2.0 -m "Ander 0.2.0" && git push origin v0.2.0
gh release create v0.2.0 dist/ander-macos-x86_64.dmg dist/ander-arm64-v8a.apk \
  --title "Ander 0.2.0" --notes "…"
```

| 产物 | 位置 |
| --- | --- |
| macOS | `dist/Ander.app`、`dist/ander-macos-x86_64.dmg` |
| Windows | `dist/ander-windows-x86_64.zip`、`dist/ander-windows-x86_64-setup.exe` |
| Android | `dist/ander-<abi>.apk`（多 ABI 时是 universal APK） |
| iOS | `dist/ios/Ander.xcframework` + `dist/ios/Template/`，Xcode Archive → TestFlight |
| 收据 | `dist/ander.bundle.json`：每个产物的 bytes / sha256 / blake3 |

发布检查单：`cargo pkg verify` 全绿、`cargo clippy` 无新增告警、`cargo pkg version` 后各清单一致、
macOS 已公证并 staple、Android 用正式 keystore（debug keystore 不能上架）、iOS 用 Distribution 证书 Archive。
