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
cargo run                      # 桌面运行
cargo test                     # 单元测试 + 无窗口 UI 测试（13 个）
cargo run -- --snap out.png --size 1120x736 --theme dark   # 无窗口截图
cargo run -- --snap out.png --scene settings               # 指定快照场景
cargo run -- --list-scenes                                 # 列出场景
cargo run -- --tree out.json --scene rent                   # 导出元素树，布局自检（不需要 GPU）
```

快捷键：`⌘/Ctrl ,` 打开设置页；工具栏太阳/月亮/自动图标循环 `跟随系统 → 浅色 → 深色`。

### 目录

```
src/
  app.rs        外壳：分栏布局、导航、主题、偏好持久化与启动
  settings.rs   设置页：外观（跟随系统/浅色/深色）与关于
  plugins/      工具注册表；每个工具一个自包含模块，纯计算与渲染分离
  ui.rs         与业务无关的排版、金额格式化等小工具
  icons.rs      线性图标
packaging/      各平台打包用的模板（macOS Info.plist）
scripts/        打包脚本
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

脚本做的事：`cargo build --release` → 组 `.app`（`Contents/MacOS/Ander` + `Info.plist` + `PkgInfo`）→ `codesign`。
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

脚本不需要 Gradle：`cargo build --target …` → `llvm-strip` → `aapt2 link` → `kotlinc` 编译 Rune 的
Kotlin 宿主（从 `rune` crate 源码里取）→ `d8` → 16 KiB 页对齐 → 签名。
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
