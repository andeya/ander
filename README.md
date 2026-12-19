# Ander

个人工具集：一个用 [Rune](https://github.com/anomalyco/rune)（原生 GPU 渲染的 Rust UI）写的跨平台应用。
一套 Rust 代码同时跑在 macOS / Windows / iOS / Android 上，工具以插件方式加入。

## 平台支持

| 平台 | 状态 | 说明 |
| --- | --- | --- |
| macOS 13+ | ✅ 构建、`.app` 打包、ad-hoc 签名已验证 | 低于 13 的 Metal 后端会在适配器探测阶段失败，界面无法启动 |
| Windows 10 / 11 (x64) | ✅ 走 `win32` + DX12 后端 | 需在 Windows 上构建（或交叉编译 + MSVC 链接器）；本仓库未在 Windows 实机验证 |
| iOS 16+ | ✅ `aarch64-apple-ios` 静态库交叉编译已验证 | 需要 Xcode 宿主工程调用 `ander_create_view()` |
| Android 8.0+ (API 26) | ✅ `arm64-v8a` 交叉编译 + 签名 APK 已验证 | 需 NDK、SDK build-tools ≥ 35、kotlinc |
| HarmonyOS NEXT | ❌ 暂不支持 | Rune 没有 OHOS 后端（见下文「鸿蒙」） |
| Web (wasm32) | 🧪 可编译，未做场景验证 | `wasm_start` 已导出；桌面外壳布局在浏览器里未经验证 |

## 开发

先决条件：Rust（版本由 `rust-toolchain.toml` 钉在 1.99.1，与 Rune 的 dev 分支一致）、Xcode Command Line Tools。
Rune 依赖固定在 `Cargo.toml` 里的一个不可变 rev 上，`rune` 与 `rune-kit` 必须同 rev。

```sh
cargo run                      # 桌面运行（依赖已在 dev profile 里开优化，交互不卡）
cargo test                     # 单元测试 + 无窗口 UI 测试（17 个）
cargo run --release            # 日常使用建议这个，渲染更顺
cargo run -- --snap out.png --size 1120x736 --theme dark   # 无窗口截图
cargo run -- --snap out.png --scene settings               # 指定快照场景
cargo run -- --list-scenes                                 # 列出场景
cargo run -- --tree out.json --scene rent                   # 导出元素树，布局自检（不需要 GPU）
```

快捷键：`⌘/Ctrl ,` 打开设置页；工具栏太阳/月亮/自动图标循环 `跟随系统 → 浅色 → 深色`。

### 无头渲染（不需要显示器 / 显卡）

`--snap` 与 `--tree` 走 Rune 的真实布局与渲染管线，但用 `CpuPainter` 出图，不打开窗口：

```sh
RUNE_CPU_FIRST=only cargo run -- --snap out.png --scene settings --theme dark
```

- **为什么要这个环境变量**：Rune 的无头渲染默认仍会探测 GPU。macOS 13 以下的 Metal 探测会崩（`MACOS_FLOOR = 13`），
  所以老系统或没有可用适配器的机器上必须 `RUNE_CPU_FIRST=only`（等价于 `App::cpu_first(CpuFirst::Only)`）。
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
  app.rs        外壳：分栏布局、导航、主题、偏好持久化与启动
  settings.rs   设置页：外观（跟随系统/浅色/深色）与关于
  plugins/      工具注册表；每个工具一个自包含模块，纯计算与渲染分离
  ui.rs         与业务无关的排版、金额格式化等小工具
  icons.rs      线性图标
assets/         应用图标源文件（icon.svg）与各平台派生图（icns / png）
android/res/    Android 启动图标（mipmap-*，由打包脚本 aapt2 编译）
packaging/      各平台打包用的模板（macOS Info.plist）
scripts/        打包脚本
```

### 图标

图标是一张 1024×1024 的圆角方形渐变底 + 白色「A」，源文件 `assets/icon.svg`，派生文件已入库：

| 平台 | 文件 | 接线 |
| --- | --- | --- |
| macOS（Dock / Finder） | `assets/AppIcon.icns` | `Info.plist` 的 `CFBundleIconFile` + 打包脚本复制进 `Contents/Resources/` |
| 运行时窗口 / 任务栏 | `assets/icon-256.png` | `app()` 里 `rune::set_app_icon(include_bytes!(..))`（macOS Dock、Windows 窗口、Linux 窗口） |
| Windows 可执行文件 | 需要 `.ico` 资源 | 用 `rune::set_app_icon_resource(id)` 配合自建 `.rc`；当前窗口/任务栏图标已由运行时接管 |
| Android | `android/res/mipmap-*/ic_launcher.png` | 清单 `android:icon="@mipmap/ic_launcher"`，打包脚本 `aapt2 compile --dir android/res` |
| iOS | Assets.xcassets 的 AppIcon | 在 Xcode 工程里放 1024 PNG（即 `assets/icon-1024.png`） |

改图标只需重画 `assets/icon.svg`，然后：

```sh
# 1. 用任意 SVG 工具把 assets/icon.svg 导出为 assets/icon-1024.png（透明背景）
sips -z 256 256 assets/icon-1024.png --out assets/icon-256.png
# icns：把 16/32/64/128/256/512(+@2x) 放进 AppIcon.iconset，再 iconutil -c icns
for pair in mdpi:48 hdpi:72 xhdpi:96 xxhdpi:144 xxxhdpi:192; do
  sips -z ${pair#*:} ${pair#*:} assets/icon-1024.png --out android/res/mipmap-${pair%:*}/ic_launcher.png
done
```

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

> 版本号在三处：`Cargo.toml` 的 `version`、`packaging/macos/Info.plist`、
> `AndroidManifest.xml` 的 `versionCode` / `versionName`。打包脚本支持用 `VERSION=` 覆盖 macOS 的值。

### macOS

```sh
scripts/package-macos.sh --release          # → dist/Ander.app
scripts/package-macos.sh --release --dmg    # → 另外产出 dist/Ander-0.1.0.dmg
VERSION=0.2.0 scripts/package-macos.sh --release
```

脚本做的事：`cargo build --release` → 组 `.app`（`Contents/MacOS/Ander` + `Info.plist` + `PkgInfo` + `Resources/AppIcon.icns`）→ `codesign`。
默认 ad-hoc 签名（`-`），可分发给自己；对外分发用开发者证书：

```sh
CODESIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)" scripts/package-macos.sh --release --dmg
xcrun notarytool submit dist/Ander-0.1.0.dmg --keychain-profile "AC_PASSWORD" --wait
xcrun stapler staple dist/Ander-0.1.0.dmg
```

### Windows

在 Windows 上（VS 2022 + “使用 C++ 的桌面开发”）：

```powershell
cargo build --release
# 产物：target\release\ander.exe（Rune 自带渲染，不依赖额外运行时）
Compress-Archive -Path target\release\ander.exe -DestinationPath dist\ander-0.1.0-x64.zip
```

从 macOS/Linux 交叉编译需要 `rustup target add x86_64-pc-windows-msvc` 并安装 MSVC 链接器
（或改用 `x86_64-pc-windows-gnu`），首推在 Windows 上出包。

### Android

先决条件：`ANDROID_HOME`（SDK，含 `build-tools` ≥ 35 与至少一个 `platforms/android-*`）、NDK、`kotlinc`、JDK（`keytool`），
以及 Rust 目标：

```sh
rustup target add aarch64-linux-android   # 真机
rustup target add x86_64-linux-android    # 模拟器
```

```sh
scripts/package-android.sh --abi arm64-v8a           # 调试包 → dist/ander-arm64-v8a.apk
scripts/package-android.sh --abi arm64-v8a --release # 发布包
adb install -r dist/ander-arm64-v8a.apk
```

手机上的返回（Android 返回键 / 侧滑、iOS 边缘侧滑）由应用接管：不在工作台时回到工作台，
在工作台上把手势交还系统（Android 退到后台，保留界面状态）。

脚本不需要 Gradle：`cargo build --target …` → `llvm-strip` → `aapt2 compile/link`（`android/res` 图标）→
`kotlinc` 编译 Rune 的 Kotlin 宿主（从 `rune` crate 源码里取）→ `d8` → 16 KiB 页对齐 → 签名。
正式发布用自己的 keystore：

```sh
ANDROID_KEYSTORE=~/keys/ander.jks \
ANDROID_KEYSTORE_PASS=… ANDROID_KEY_ALIAS=ander ANDROID_KEY_PASS=… \
scripts/package-android.sh --abi arm64-v8a --release
```

### iOS

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
cargo build --release --target aarch64-apple-ios       # → target/aarch64-apple-ios/release/libander.a
cargo build --release --target aarch64-apple-ios-sim   # 模拟器切片
```

Xcode 里新建 iOS App，链接 `libander.a` 与系统框架 `UIKit`、`QuartzCore`、`Metal`、`CoreText`、
`CoreGraphics`、`CoreFoundation`，然后：

```swift
// AnderView.swift
import SwiftUI

@_silgen_name("ander_create_view")
private func ander_create_view() -> UnsafeMutableRawPointer
@_silgen_name("rune_ios_view_destroy")
private func rune_ios_view_destroy(_ view: UnsafeMutableRawPointer)

struct AnderView: UIViewRepresentable {
    func makeUIView(context: Context) -> UIView {
        let ptr = ander_create_view()
        return Unmanaged<UIView>.fromOpaque(ptr).takeUnretainedValue()
    }
    func updateUIView(_ uiView: UIView, context: Context) {}
    static func dismantleUIView(_ uiView: UIView, coordinator: ()) {
        rune_ios_view_destroy(Unmanaged.passUnretained(uiView).toOpaque())
    }
}
```

`ander_create_view` 见 `src/lib.rs`（唯一一处 `unsafe` 出口）。

### 鸿蒙（HarmonyOS NEXT）

**暂不支持**，且不是配置问题：

- Rune 的平台后端只有 macOS / win32 / x11 / wayland / android / ios / web（`crates/rune/src/platform/`），没有 OHOS；
- OHOS 的应用窗口要通过 ArkUI 的 `XComponent` 拿 `OH_NativeWindow`，再建 EGL/GLES 表面；Rune 的 Linux 路径假设 X11/Wayland，
  与之不兼容；
- Rust 侧 `aarch64-unknown-linux-ohos` 是 tier 3 目标（需 `-Z build-std`），能编译 `rune-rand` 等纯逻辑 crate，
  但 UI 需要新增一整套平台后端（窗口表面、输入、IME、安全区、无障碍、深色模式）。

要真正上鸿蒙，需要给 Rune 补一个 `platform/ohos` 后端（`NativeXComponent` → wgpu 表面 + ArkTS 宿主），
再加一个 `scripts/package-harmony.sh`（DevEco 工程 + `.hap` 签名）。这笔工作量不在本仓库范围内。

## 发布

```sh
# 1. 改版本：Cargo.toml / Info.plist / AndroidManifest.xml
# 2. 全绿再出包
cargo test && cargo build --release
scripts/package-macos.sh --release --dmg
scripts/package-android.sh --abi arm64-v8a --release
# 3. 打 tag 并上传产物
git tag -a v0.1.0 -m "Ander 0.1.0" && git push origin v0.1.0
gh release create v0.1.0 dist/Ander-0.1.0.dmg dist/ander-arm64-v8a.apk \
  --title "Ander 0.1.0" --notes "首个版本：工作台、房租分摊、设置页"
```

| 产物 | 位置 |
| --- | --- |
| macOS | `dist/Ander.app`、`dist/Ander-<version>.dmg` |
| Windows | `dist/ander-<version>-x64.zip`（内含 `ander.exe`） |
| Android | `dist/ander-<abi>.apk` |
| iOS | `target/aarch64-apple-ios/release/libander.a` + Xcode Archive → TestFlight |

发布检查单：`cargo test` 全绿、`cargo clippy` 无新增告警、三处版本号一致、macOS 已公证并 staple、
Android 用正式 keystore（debug keystore 不能上架）、iOS 用 Distribution 证书 Archive。
