<p align="center">
  <img src="assets/icon-1024.png" width="120" alt="Ander">
</p>

<h1 align="center">Ander</h1>

<p align="center">把日常小事，做成顺手的工具。</p>

<p align="center">
一套 Rust 代码，用 <a href="https://github.com/anomalyco/rune">Rune</a> 原生 GPU 渲染，<br>
同源构建到 macOS / Windows / Linux / iOS / Android / Web，工具以插件方式加入。
</p>

<p align="center">
  <img alt="platforms" src="https://img.shields.io/badge/macOS%20%7C%20Windows%20%7C%20Linux%20%7C%20iOS%20%7C%20Android%20%7C%20Web-6D5DFC">
  <img alt="rust" src="https://img.shields.io/badge/Rust-1.100.1-DEA584?logo=rust&logoColor=black">
  <img alt="rune rev" src="https://img.shields.io/badge/Rune-rev%2012d3a1c-4B5563">
  <img alt="tests" src="https://img.shields.io/badge/tests-60%20passed-2EA043">
  <img alt="license" src="https://img.shields.io/badge/license-MIT-2EA043">
</p>

<p align="center">
  <a href="#截图">截图</a> ·
  <a href="#特性">特性</a> ·
  <a href="#快速开始">快速开始</a> ·
  <a href="#打包">打包</a> ·
  <a href="#目录结构">目录结构</a> ·
  <a href="#发布">发布</a>
</p>

## 截图

<p align="center">
  <img src="docs/home.png" alt="工作台：工具网格、搜索与分组侧栏" width="880">
</p>

| 房租分摊 | 设置 |
| --- | --- |
| <img src="docs/rent.png" alt="房租分摊工具：输入月总费用与基础房租，实时给出分摊结果" width="440"> | <img src="docs/settings.png" alt="设置页：外观、版本、已启用工具与偏好文件" width="440"> |

> 1120×736 窗口在 2x 屏下的实拍；深浅色跟随系统，工具栏右侧的三态图标可在「跟随系统 / 浅色 / 深色」间循环。

## 特性

- **同一套代码，六个平台目标**：桌面走 Rune 的平台后端（macOS Metal、Windows DX12、Linux Vulkan/X11/Wayland），移动端走各自的原生宿主，浏览器走 wasm32；已实机验证的是 macOS / Android / iOS。Web 能构建并加载 wasm，但当前模板还没有 canvas / 应用入口，页面暂不渲染内容。
- **工具即插件**：`src/plugins/` 里每个工具一个自包含模块，导出 `Tool` 静态、状态与 `render`，注册表加一行即可上线。
- **唯一状态源**：界面是保留模式，`AppState` 是唯一可变状态；派生数据每次现算，不会出现两份真相。
- **可无头验证**：`--snap` / `--tree` 走真实布局与渲染管线但不出窗口，`cargo dist verify` 对三个场景的出图做空白体检（像素基线比对见 `AGENTS.md` 的升级流程）。
- **打包只补缺口**：macOS `.app`、Windows 包、Linux deb 与 Android APK 交给 Rune 官方 CLI；dmg 安装盘、iOS xcframework/zip、Web wasm 包与跨目标工具链由 `cargo dist` 补齐。
- **一键整页截图分享**：工具栏的分享按钮把当前页面**整页**渲染成 PNG（页面再长也完整，与滚动位置、
  窗口大小无关）。出口按平台走：macOS/iOS 交给系统分享面板；Windows/Linux/Android/Web
  把位图放进剪贴板，到需要的地方粘贴即可发送（Linux 同时提供 `image/png` 与 WSLg 剪贴板桥
  只认的 `image/bmp`）。分享的内容只有那张图，
  不带文字——微信的分享扩展只收图片，附一段摘要会让它从面板里消失，QQ 则会只发文字。结果不再挤进
  页面：右下角浮出一条小提示（复制成功是绿色对勾，截图或分享失败是红色圆叉）。选中分享服务后会把
  截图复制一份并提示“截图已复制”，服务没发出去也能直接粘贴；分享失败则提示“分享失败，截图已复制”。
  3 秒后自动消失；
  鼠标停在上面或键盘焦点留在提示里时暂停倒计时。设置里可以把停留时间改成 10 秒 / 30 秒，或选“手动”
  一直留到点 ×；手动档下悬停不再计时。
- **交付物只有代码**：release 二进制 `strip` 掉符号、`panic = "abort"`，`.app` 从 43 MB 降到 32 MB；
  比 Tauri 同款大是正常的——Tauri 复用系统 WebView，Rune 自带渲染器与排版栈，不依赖系统控件。
- **没有前端工具链**：不需要 `npm`、`make`、Gradle；`cargo run` 即跑，`cargo dist` 即出包。

## 平台支持

| 平台 | 状态 | 说明 |
| --- | --- | --- |
| macOS 12+ | ✅ 构建、`.app` 打包、安装到 `/Applications`、ad-hoc 签名已验证 | `LSMinimumSystemVersion` 默认写 12.0，12.x 也能双击启动；GPU（Metal）仍要求 13+，12.x 自动走 CPU 渲染器 |
| Windows 10 / 11 (x64) | ✅ 走 `win32` + DX12 后端 | Windows 原生构建，或任意主机 `cargo dist-win` 自动用 cargo-xwin 交叉；本仓库未在 Windows 实机验证 |
| Linux (x11 / Wayland) | 🧪 WSL2 + WSLg 1.0.79 实机安装运行（默认会叠加企鹅 overlay，关闭方法见 Linux 节）；原生 Linux 桌面未实机验证 | Rune 的 Vulkan 后端；`cargo dist-linux` 出 deb，自动判断本机构建或 zigbuild，并自动发现 `ZIG` / PATH / Python `ziglang` 中的 zig |
| iOS 16+ | ✅ `aarch64-apple-ios` 静态库交叉编译已验证 | `cargo dist ios` 产出静态库 + Xcode 模板（`packaging/ios/`） |
| Android 8.0+ (API 26) | ✅ `arm64-v8a` 交叉编译 + 签名 APK 已验证 | 需 NDK、SDK build-tools ≥ 35、kotlinc（自动找 Android Studio 自带的） |
| Web (wasm32) | 🧪 可构建，wasm 可加载；模板尚未接 canvas | `cargo dist-wasm` 产出 `dist/web`（页面 + wasm + 字体）；当前 `packaging/web/index.html` 只启动 wasm，没有 canvas / 应用入口，页面暂不渲染 |
| HarmonyOS NEXT | ❌ 暂不支持 | Rune 没有 OHOS 后端（见下文「鸿蒙」） |

## 快速开始

```sh
git clone https://github.com/andeya/ander.git
cd ander
cargo run
```

首次构建会编译 Rune 依赖（本仓库给依赖开了 `opt-level = 3`，冷构建约 15–25 分钟），之后增量很快。
日常使用建议 `cargo run --release`：渲染更顺，启动更快。

快捷键：`⌘/Ctrl ,` 打开设置页；工具栏太阳/月亮/自动图标循环「跟随系统 → 浅色 → 深色」。

打包（下文的 `cargo dist*`）需要打包工具 [`rune-dist`](https://github.com/andeya/rune-dist)，
运行应用不需要。本仓库的 `dist*` 别名直接运行同级的工具检出，改工具源码后下一次调用自动重编：

```sh
git clone https://github.com/andeya/rune-dist.git ../rune-dist
```

不想检出工具源码的话，改为安装发布版，并把 `.cargo/config.toml` 里的 `dist = "run …"`
改成 `dist = "rune-dist"`（其余 `dist-*` 同理）：

```sh
cargo install cargo-rune-dist
```

## cargo 命令

`cargo` 支持两类自定义入口，本仓库都用上了：`[alias]`（短命令）与一个 `rune-dist` 二进制（真正的脚本宿主，
见 `rune-dist`，无第三方依赖）。所以下面这些命令在任何平台都成立，不需要 `npm`/`make`。

```sh
# 日常
cargo run                                  # 桌面运行
cargo test                                 # 单元测试 + 无窗口 UI 测试（60 个）
cargo run --release                        # 日常使用建议这个，渲染更顺

# 无头工具（无窗口 / 无显卡）
cargo snap out.png --size 1120x736 --theme dark   # = cargo run -- --snap ...
cargo layout out.json --scene rent                # = cargo run -- --tree ...
cargo scenes                                      # = cargo run -- --list-scenes

# 打包（默认 release；--debug 调试版；--dry-run 只打计划；-o DIR 改产物根目录）
cargo dist-mac                           # = cargo dist mac --dmg    .app + 可拖拽 dmg
cargo dist-win                           # = cargo dist windows      zip + setup.exe（缺 exe 自动交叉编译）
cargo dist-linux                         # = cargo dist linux        deb（自动判断本机构建 / zigbuild）
cargo dist-android                       # = cargo dist android      APK（ABI 等取自 rune.toml）
cargo dist-ios                           # = cargo dist ios          静态库 + Xcode 模板 + zip
cargo dist-wasm                          # = cargo dist wasm         dist/web（wasm-bindgen 包）
cargo dist-all                           # = cargo dist all          默认四平台（不含 Linux / Web）

# 维护
cargo dist-init                          # 新应用：生成 rune.toml、packaging/、.cargo/config.toml 与默认图标
cargo dist-doctor                        # 只读检查各平台外部工具与 Rust 目标，给出安装提示
cargo dist-version [X.Y.Z]               # 不带参数查版本；带参数同步 Cargo.toml / iOS / Android
cargo dist-icons                         # 从 assets/icon-1024.png 重生成各平台图标（需 macOS）
cargo dist-verify                        # cargo test + [rune-dist.verify] 配置的场景快照
cargo dist size                          # release profile 与 dist/ 产物体积

# 本地开发与设备循环
cargo dist-dev [--inspect]               # 宿主机热开发（rune dev）
cargo dist-headless --scene home         # 离屏出图 + 布局树
cargo dist-inspect hello                 # 查询运行中的 dev 会话
cargo dist-android-run                   # 构建、安装并启动 Android（可选 --inspect/--logs/--watch）
cargo dist-ios-run                       # 构建并启动 iOS 模拟器（可选 --inspect/--logs/--watch）

# 需要单次改参数时用完整命令（六平台开关形状一致：[-o DIR] [--debug] [--dry-run]）
cargo dist mac     [--dmg] [-o DIR]
cargo dist windows [--target TRIPLE] [-o DIR]
cargo dist linux   [--format FMT] [-o DIR]
cargo dist ios     [-o DIR]
cargo dist android [--abi ABI] [-o DIR]
cargo dist wasm    [-o DIR]
```

`rune-dist` 是标准 Cargo 子命令 crate（package/binary 均为 `cargo-rune-dist`）：
`cargo install --path ../rune-dist` 后，任何项目无需 alias 直接 `cargo rune-dist mac`；
新项目先在应用 crate 根跑 `cargo rune-dist init`，生成 `rune.toml`、`packaging/`、
`.cargo/config.toml`（Windows 静态 CRT + 可选覆盖全部通用命令的 `cargo dist*` 别名）与可替换的默认图标。
本仓库的 `cargo dist` / `cargo dist-*` 是开发期快捷别名，定义在 `.cargo/config.toml`，等价于
`cargo rune-dist`。在其它目录打包时加
`--manifest-path <Cargo.toml>`。

产物按平台分目录：`dist/mac/`、`dist/windows/`、`dist/linux/`、`dist/ios/`、`dist/android/`、
`dist/web/`；每个平台目录和 `dist/` 根都有确定性 `manifest.json`（文件、字节数、profile）。
平台内文件名保持上游/安装器约定，不做重命名。

格式组装优先交给上游：macOS / Windows / Linux 用 `rune bundle`，Android 用 `rune android build`
（配置在 `rune.toml` 的 `[bundle]` / `[android]`）。iOS 的静态库/xcframework 与 Web 的 wasm-bindgen 包
由 `cargo rune-dist` 直接构建；`rune` 依次取 `$RUNE`、`PATH`（先比对项目 pin 的 rev）、项目内
`target/rune-cli` 缓存、按 rev 安装。iOS/Web 模板、图标源、verify 场景与 `all` 平台列表放在
`rune.toml` 的 `[rune-dist.*]`，未知键会在加载时报错。

`cargo dist size` 报告 `[profile.release]` 与 `dist/` 各产物体积；完整规范见
[the rune-dist repository](https://github.com/andeya/rune-dist)，本仓库接入示例见
[docs/rune-dist.md](docs/rune-dist.md)。

“哪些能力该进 Rune、哪些留作项目 glue、通用化怎么切片”的边界与依赖预算见
[`docs/packaging-tool.md`](docs/packaging-tool.md)。

## 打包

打包命令由 [`rune-dist`](https://github.com/andeya/rune-dist) 提供；`dist*` 别名运行同级的工具检出，
见「快速开始」。

| 平台 | 命令 | 产物（`dist/<平台>/`） | 主机要求 |
|---|---|---|---|
| macOS | `cargo dist-mac` | `mac/Ander.app`、`mac/ander-macos-<arch>.dmg` | macOS |
| Windows | `cargo dist-win` | `windows/ander-windows-<arch>.zip`、`windows/...-setup.exe` | Windows，或任意主机（自动 cargo-xwin） |
| Linux | `cargo dist-linux` | `linux/ander_<version>_amd64.deb`（或 `arm64`） | 任意主机：Linux 同架构本机构建，其余自动 zigbuild；自动发现 zig（`ZIG` / PATH / Python `ziglang`） |
| iOS | `cargo dist-ios` | `ios/Ander.xcframework`（或 `lib/`）、`ios/Ander-ios.zip` | macOS + Xcode |
| Android | `cargo dist-android` | `android/ander-<abi>.apk` | SDK/NDK/JDK，任意主机 |
| Web | `cargo dist-wasm` | `web/index.html`、`web/ander.js`、`web/ander_bg.wasm`、`web/*.ttf` | 任意主机 + rustup 的 wasm32 目标 + 同版本的 wasm-bindgen-cli |
| macOS + Windows + iOS + Android | `cargo dist-all` | 上述四项 | 默认四平台；Linux / Web 加入 `[rune-dist] all` 后也会包含 |

配置在 `rune.toml`：`[bundle]`（macOS / Windows 的名称、id、图标、类别、版权、输出目录）与
`[android]`（清单、资源、ABI、输出目录）。命令行只覆盖本次需要的项。

版本号只有一处来源：`Cargo.toml` 的 `version`。`cargo dist version X.Y.Z` 同步 iOS `Info.plist` 与
`AndroidManifest.xml`（`versionCode = major*10000 + minor*100 + patch`）；macOS 的 `Info.plist` 与 Windows
安装器由 `rune bundle` 现场生成，`cargo dist mac` 把同一个 versionCode 作为 `--build-version` 传进去。

`rune bundle` 覆盖的 macOS/Windows/Linux 会写 `dist/<平台>/ander.bundle.json`：每个产物的字节数、`sha256`、`blake3`
与 `target_key`，发布时直接贴；iOS/Web 的产物索引看同目录的 `manifest.json`。

### 打包耗时

打包不另起构建：`cargo dist mac` 就是 `cargo build --release` + 组装。
热缓存实测：`mac` 8 s、`windows` 12 s、`ios` 21 s、`android` 42 s，`cargo dist all` 共 83 s；
Linux 在 zigbuild 缓存命中后约 7 s。Web 的 wasm 冷编译约 15 分钟，且默认不包含在 `all` 里。
全量重编只在构建输入真的变了时发生，而输入不止源码：

- **`CARGO_HOME` 必须固定**。Rune 是 git 依赖，换一个 `CARGO_HOME` 后 Rune 依赖链会重建：
  同一台机器上实测换走 21 分钟、换回 4 分钟（并行度不同）。临时 `CARGO_HOME=/tmp/...` 再改回来，
  等于每次打包前先做两次全量重建。
- Rune 的 `rev`、`.cargo/config.toml` 的 `rustflags`、profile、`Cargo.lock` 改动同样会让对应目标重编。
- 首次打包额外编译 `target/rune-cli` 里的 Rune CLI（约 1–2 分钟），按 `rev` 记账，之后复用。

### macOS

```sh
cargo dist mac                  # → dist/mac/Ander.app + dist/mac/ander.bundle.json
cargo dist mac --dmg            # → 另加 dist/mac/ander-macos-x86_64.dmg
```

`--dmg` 走 `cargo dist` 自己的组装：`rune bundle` 只出 `.app`，然后 `cargo dist` 铺一个 staging 目录
（`Ander.app` + 指向 `/Applications` 的符号链接）再 `hdiutil create -fs HFS+ -format UDZO`。
上游的 dmg 只有 app 本身，卷里没有「应用程序」图标，装的时候无东西可拖；现在打开 dmg 就是
「左面 app、右面应用程序」，拖过去即安装。

`rune bundle` 做的事：`cargo build` → 生成 `Info.plist`（显示名、bundle id、最低系统取 `rune.toml` 的 `min_macos`、类别、版权、图标）
→ 组装 `.app`（`MacOS/ander`、`PkgInfo`、`Resources/AppIcon.icns`）→ `codesign`（默认 ad-hoc，可选 hardened runtime）。

`rune.toml` 把 `min_macos` 固定为 12.0 而不是上游默认的 13.0：上游默认会让 LaunchServices 在 12.x 上
直接拒绝打开成品（实测 `open` 报 `kLSIncompatibleSystemVersionErr -10825`，与 `cargo run` 能跑形成诡异反差——
`cargo run` 直接 exec 二进制，不经过 LaunchServices 的版本检查）。

为什么二进制本身能跑：Rune 的原生 Metal 后端写 MSL 3.0、预编译 metallib 也按 13 构建，低于 13 会被
`gate()` 踢到 wgpu——而该 rev 已把 Apple 的 wgpu 回退退役（`wgpu-metal-fallback` 是空别名），于是落到
`CpuPainter` 软件光栅。界面完整可用，只是整窗重绘约 40–50 ms；13+ 才是 GPU 路径。

```sh
cargo dist mac --dmg            # Info.plist 写 12.0（rune.toml 的 min_macos）
cargo dist mac --dmg --min-macos 13.0  # 只要 GPU 机器：装不上 12.x 是预期行为
```

签名与公证走环境变量和上游标志：

```sh
APPLE_SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)" \
APPLE_NOTARY_PROFILE=AC_PASSWORD \
cargo dist mac --dmg --notarize
```

### Windows

在 Windows 上（VS 2022 + “使用 C++ 的桌面开发”）：

```powershell
cargo dist windows
# → dist/windows/ander-windows-x86_64.zip（exe 目录）
# → dist/windows/ander-windows-x86_64-setup.exe（自解压安装器，认 Authenticode 签名）
# → dist/windows/ander.bundle.json
```

- exe 图标与应用程序清单由 `build.rs` 编进 `.rsrc` 段：图标来自 `packaging/windows/ander.ico`，清单是
  `packaging/windows/ander.manifest`（comctl32 v6 + Windows 10/11）。有资源编译器（Windows 自带 `rc.exe`，
  或装了 `llvm-rc` 的交叉环境）时用 `packaging/windows/ander.rc`，否则用 `build.rs` 内置的 `.rsrc` 生成器
  （macOS 上的 `cargo xwin` 只带 clang-cl/lld-link，没有 `llvm-rc`）；exe 是 GUI 子系统（不会多一个控制台窗口）。
- 双击 `setup.exe`（无参数）弹原生 TaskDialog 向导：默认勾选「创建桌面快捷方式」，安装期间显示不确定进度条，
  结束弹出完成框（默认按钮「启动 Ander」，但不自动启动；失败框给出上游的错误原因）。
  安装本体仍由同一个 exe 的子进程 `--install-windows --no-launch [--desktop-shortcut]` 完成；
  脚本/更新器显式传 `--install-windows` 时不弹界面。
- exe 启动时先处理 `--install-windows` / `--uninstall`（`rune-update` 的 `win-install`，带 `RNWININSTALL_V1` 标记），
  所以 `setup.exe` 双击即可自解压安装，并写入 HKCU 的卸载项。
- TaskDialog 依赖 comctl32 v6：缺清单时 `TaskDialogIndirect` 的导入会让进程在加载阶段失败（`0xC0000139`），
  清单必须与 exe 一起打包，不能只放侧车文件。
- 签名不需要 Windows：`WINDOWS_SIGN_TOOL=osslsigncode`（或 `jsign`）+ `WINDOWS_SIGN_PFX` +
  `WINDOWS_SIGN_PFX_PASS` 可在 macOS/Linux 上签 Windows 产物；也可以用 `WINDOWS_SIGN_CMD` 给任意命令行签名器。
- 交叉编译静态链接 CRT（`.cargo/config.toml` 的 `+crt-static`）：干净的 Windows 11 没有 VCRUNTIME140.dll。
  实测 hello 世界：动态 CRT 导入 `VCRUNTIME140.dll` + `api-ms-win-crt-*`（125 KB），静态 CRT 只导入
  `KERNEL32.dll`（226 KB）。安装包必须自带运行时，否则双击就是「找不到 VCRUNTIME140.dll」。
- 交叉编译不用手动跑：`cargo dist-win` 发现 `target/<triple>/<profile>/ander.exe` 不存在时，
  自动执行 `cargo xwin build --release --target x86_64-pc-windows-msvc`（需要 `cargo install cargo-xwin --locked`
  与 `rustup target add x86_64-pc-windows-msvc`）；Windows 主机上自动换成 `cargo build`。
  已存在 exe 就直接打包，不会重编。Windows on ARM 用
  `cargo dist windows --target aarch64-pc-windows-msvc`，编译与打包都按这个 triple 走。
- `cargo dist windows` 打包前会读 exe 的段表与资源：缺 `.rsrc`（图标不生效）或缺应用程序清单（TaskDialog 会加载失败）都直接报错。

### Linux

```sh
cargo dist-linux                     # → dist/linux/ander_0.1.0_amd64.deb（默认只出 deb）
cargo dist linux --format appimage   # AppImage（需要 appimagetool 在 PATH）
cargo dist-linux --dry-run           # 任意主机可看计划与预计路径
```

产物根取 `rune.toml` 的 `[bundle] out_dir = "dist"`，实际落在 `dist/linux/`；
`-o/--out-dir` 可单次覆盖根目录。deb 名是 `<包名>_<版本>_<deb 架构>.deb`（x86_64 → `amd64`，aarch64 → `arm64`）。
Linux 桌面的图标、分类与 app id 由 `rune.toml` 的 `[rune-dist.linux]` 指定：
`assets/icon.svg`、FreeDesktop 的 `Utility` 和 app id `dev.ander`（缺省由 `[bundle] id`
去掉最后一段得到；`.icns` 和 UTI 只适合 macOS）。WSLg 只扫描 pixmaps、hicolor 的
16–128px 与 scalable；`rune bundle` 把 PNG 固定装到 256px，因此 Linux 用 SVG。
WSLg 还把带点的 `.desktop` 文件名截成最后一段，见 microsoft/wslg#1401。
窗口的 Wayland `app_id` / X11 `WM_CLASS` 由 `app()` 设为 `dev.ander`；WSLg 下退成 `ander`
以匹配被截断的 `.desktop`，GNOME 等桌面仍用完整 ID。WSLg 1.0.79 默认还会把自带的
`/usr/share/icons/wsl/linux.png`（企鹅）叠到开始菜单和任务栏的应用图标上；要看到纯 Ander
图标，需在 Windows 用户目录（Store 版 WSL）`C:\Users\<user>\.wslgconfig` 或
`C:\ProgramData\Microsoft\WSL\.wslgconfig`（系统版）写入：

```ini
[system-distro-env]
WESTON_RDPRAIL_SHELL_BLEND_OVERLAY_ICON_APPLIST=false
WESTON_RDPRAIL_SHELL_BLEND_OVERLAY_ICON_TASKBAR=false
```

然后 `wsl --shutdown` 重启 WSLg；这是全局设置，会影响所有 Linux 应用的图标叠加。
开始菜单和窗口图标会立即使用新图标；任务栏若仍显示旧企鹅，是 Explorer 的图标缓存，
执行 `ie4uinit.exe -show` 并重启 Explorer，或取消固定后从开始菜单重新固定。
截图剪贴板同时提供 `image/png` 与 `image/bmp`。

没有 Linux 机器也能直接打（本仓库在 macOS x86_64 实测）：

```sh
cargo install cargo-zigbuild --locked
rustup target add x86_64-unknown-linux-gnu
cargo dist-linux                       # → dist/linux/ander_0.1.0_amd64.deb
```

`rune-dist` 自动判断构建方式：Linux 主机上的同架构目标直接本机打包；非 Linux 主机或
跨架构目标先 `cargo zigbuild`。zig 的查找顺序是 `ZIG`、PATH、`python -m ziglang`——
用 `pip install ziglang` 安装后无需再把 zig 放进 PATH；也可以 `brew install zig`。
非 Linux 主机默认交叉到与宿主机同架构的 Linux 目标（x86_64 → x86_64-unknown-linux-gnu，
arm64 → aarch64-unknown-linux-gnu）；要显式指定时用 `--target`。

跨平台时 `rune-dist` 先 `cargo zigbuild` 出 Linux ELF，再用 `--bin-path` 让 `rune bundle`
直接打包，避免在非 Linux 主机上重新跑一次链接不上的 cargo build。

### iOS

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
cargo dist ios
# → dist/ios/Ander.xcframework（有 xcodebuild 时）+ dist/ios/Template/（Info.plist、AppIcon、AnderView.swift）+ VERSION.txt
# → dist/ios/Ander-ios.zip（上一条的压缩包，直接拖进 Xcode 工程或发给别人）
# 没有 xcodebuild 时：dist/ios/lib/{iphoneos,iphonesimulator}/libander.a，同样压进 Ander-ios.zip
```

`cargo dist ios` 直接构建两个目标（`IPHONEOS_DEPLOYMENT_TARGET=16.0`，模拟器用 `iphonesimulator` SDK），
不依赖 shell 脚本；缺目标或缺模板时报出可执行的修复命令。

Rust 侧只产出静态库（`xcframework` 是库的集合，不是能双击运行的 app）：要装到手机上，得用
`dist/ios/Template/` 在 Xcode 里建一个 iOS App 工程、链接它、Archive 出 `.ipa`。
`Ander-ios.zip` 只是让这个库能拷走/传出去——Finder 里点得开，不会再是一团目录。

Xcode 里新建 iOS App，链接上面的静态库与系统框架 `UIKit`、`QuartzCore`、`Metal`、`CoreText`、
`CoreGraphics`、`CoreFoundation`，然后把 `Template/AnderView.swift` 与 `Template/AppIcon.appiconset`
拖进工程（`AnderView` 内部调 `ander_create_view()`，见 `src/lib.rs`）。仓库里的 `unsafe` 只剩这个 C 入口
一处，带 `#[allow(unsafe_code)]` 与安全注释。

### Android

先决条件：`ANDROID_HOME`（SDK，含 `build-tools` ≥ 35 与至少一个 `platforms/android-*`）、NDK、JDK（`keytool`）、
以及 Rust 目标：

```sh
rustup target add aarch64-linux-android   # 真机
rustup target add x86_64-linux-android    # 模拟器
```

`kotlinc` 优先用 `KOTLIN_HOME` / PATH；都没有时 `cargo dist android` 会自动使用 Android Studio 自带的
（`/Applications/Android Studio.app/Contents/plugins/Kotlin/kotlinc`）。它没有可执行位，
`cargo dist` 会造一个 `target/kotlin-home` 影子目录（`bin/kotlinc` 是 `sh` 包装、`lib` 软链真身）交给上游。

```sh
cargo dist android --abi arm64-v8a                # → dist/android/ander-arm64-v8a.apk
cargo dist android --abi arm64-v8a --debug        # 调试包（默认 release）
cargo dist android --abi arm64-v8a,x86_64         # 一个 universal APK 装两个 ABI
cargo dist android --abi arm64-v8a --compact      # R8 压缩 dex + 压缩 .so，体积最小
adb install -r dist/android/ander-arm64-v8a.apk
```

`rune android build` 不需要 Gradle：`cargo build --target …` → 校验 `.so` 导出符号与 `DT_NEEDED`（缺库当场报错）
→ `llvm-strip` → `aapt2 compile/link`（`packaging/android/`）→ `kotlinc` 编译 Rune 的 Kotlin 宿主
（从 pinned rev 的 `rune` 源码里取）→ `d8`（可换 R8）→ `zipalign -P 16 4` → 签名。正式发布用自己的 keystore：

```sh
RUNE_ANDROID_KEYSTORE=~/keys/ander.jks RUNE_ANDROID_STORE_PASS=… \
RUNE_ANDROID_KEY_ALIAS=ander RUNE_ANDROID_KEY_PASS=… \
cargo dist android --abi arm64-v8a --release
```

手机上的返回（Android 返回键 / 侧滑、iOS 边缘侧滑）由应用接管：不在工作台时回到工作台，
在工作台上把手势交还系统（Android 退到后台，保留界面状态）。

### Web（wasm32）

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked   # 版本跟随 Cargo.lock
cargo dist-wasm                                              # → dist/web
```

产物（`dist/web/`）：`index.html`、`ander.js`、`ander_bg.wasm`、`snippets/`，以及三个 Inter 字体
（Rune 在首帧后到 `ander.js` 同目录取；缺了中文会落到回退字体）。

必须用 HTTP 打开（ES module 与 wasm 不走 `file://`）：

```sh
cd dist/web && python3 -m http.server 8000    # 打开 http://127.0.0.1:8000/
```

Chromium 实测：ES module、`ander_bg.wasm` 与 Rune 的 JS bridge 都能加载，控制台无报错；
但当前模板只调用 `init()`，没有 canvas / 应用入口（见 `packaging/web/index.html` 注释），
所以页面暂不渲染内容。接上 Rune 的 Web 宿主后，再补首页与主题切换的实机截图。
浏览器里没有临时目录与系统分享，截图分享、托盘、窗口按钮、全局快捷键等桌面能力也不存在。
wasm 冷编译约 15 分钟，所以 `cargo dist all` 默认不包含它。

### 鸿蒙（HarmonyOS NEXT）

**暂不支持**，且不是配置问题：

- Rune 的平台后端只有 macOS / win32 / x11 / wayland / android / ios / web（`crates/rune/src/platform/`），没有 OHOS；
- OHOS 的应用窗口要通过 ArkUI 的 `XComponent` 拿 `OH_NativeWindow`，再建 EGL/GLES 表面；Rune 的 Linux 路径假设 X11/Wayland，
  与之不兼容；
- Rust 侧 `aarch64-unknown-linux-ohos` 是 tier 3 目标（需 `-Z build-std`），能编译 `rune-rand` 等纯逻辑 crate，
  但 UI 需要新增一整套平台后端（窗口表面、输入、IME、安全区、无障碍、深色模式）。

要真正上鸿蒙，需要给 Rune 补一个 `platform/ohos` 后端（`NativeXComponent` → wgpu 表面 + ArkTS 宿主），
再加一个 `cargo dist harmony`（DevEco 工程 + `.hap` 签名）。这笔工作量不在本仓库范围内。

## 性能与无头渲染

- `[profile.dev.package."*"] opt-level = 3`：Rune 自身在未优化构建下单帧要几百毫秒，`cargo run` 会明显卡顿；
  这个设置让依赖始终优化、本 crate 保留调试信息。改完第一次构建会久一些，之后正常。
- 界面是保留模式（retained），只有状态变化才重跑 `view` 并重新布局；空闲帧不重绘（`at-rest frames` 为 0 即证明）。
- 视图里不缓存派生数据：金额、搜索结果每次现算，代价是几次浮点运算，换取不会出现两份真相。
- 滚动与悬停走 Rune 的 `Live` 通道，不触发 `view` 重跑。

`--snap` 与 `--tree` 走 Rune 的真实布局与渲染管线，但用 `CpuPainter` 出图，不打开窗口：

```sh
RUNE_CPU_FIRST=only cargo snap out.png --scene settings --theme dark
```

- **为什么要这个环境变量**：Rune 的无头渲染默认仍会探测 GPU。macOS 13 以下的 Metal 探测会崩（`MACOS_FLOOR = 13`），
  所以老系统或没有可用适配器的机器上必须 `RUNE_CPU_FIRST=only`（等价于 `App::cpu_first(CpuFirst::Only)`）。
  `cargo dist verify` 已默认带上它。
- **可复现**：命令行里出现 `--snap` / `--tree` / `--script` 等工具参数时，App 用内存偏好启动，
  不会读也不会改写你的真实设置，快照只由 `--scene` / `--theme` / `--size` 决定。
- **帧耗时自检**：每次运行 Rune 都会打印 `frame cpu mean/p95`，例如
  `first frame 63.67 ms, frame cpu mean 63.667 ms`。这就是「卡不卡」的客观指标。
- **实测（本机 macOS 12.6，1120×736）**：依赖未优化时首帧 907 ms；给依赖开 `opt-level = 3` 后 63 ms。
  剩下的时间几乎全在 CPU 光栅化：进程内重建整棵界面 + 布局只需 11.5 ms（空白 `el()` 为 0.3 ms），
  由 `--snap` 报出的几十毫秒是软渲染画字，GPU 路径上不存在。

## 目录结构

```
src/
  app.rs          外壳：分栏布局、导航、快捷键与启动
  app/tests.rs    外壳测试：真实运行时 + 无障碍树
  state.rs        唯一可变状态（页面/搜索/主题/工具状态）与偏好持久化
  theme.rs        深浅调色板
  settings.rs     设置页：外观（跟随系统/浅色/深色）、提示停留时间与关于
  toast.rs        右下角轻提示：成功/告警/失败/信息，3/10/30 秒或手动关闭，可复用
  plugins/        工具注册表；每个工具一个自包含模块，纯计算与渲染分离
  ui.rs           与业务无关的排版、金额格式化等小工具
  icons.rs        线性图标
assets/           图标源（icon.svg）、1024 源 PNG、运行时 256 PNG
docs/             设计说明与 README 截图
packaging/
  macos/          AppIcon.icns
  android/        AndroidManifest.xml、res/mipmap-*
  ios/            Info.plist、AnderView.swift、AppIcon.appiconset
  windows/        ander.ico、ander.rc（图标经 build.rs 编进 exe 的 .rsrc 段）
  web/            index.html、fonts/（Rune 的浏览器宿主模板）
rune-dist/   cargo rune-dist 的实现与产物规范（含上游没有的 iOS 打包）
rune.toml         rune bundle / rune android build 的配置
build.rs          仅 windows 目标：把图标编进 exe 的 .rsrc 段（rc 缺失时内置生成器兜底）
.cargo/config.toml  cargo 别名 + Windows 静态 CRT
```

## 图标

<p align="left">
  <img src="assets/icon-256.png" width="96" alt="运行时会话图标">
</p>

图标是一张 1024×1024 的圆角方形渐变底 + 白色「A」，与 `rune-dist` 默认图标的
靛蓝→青色渐变、白色字标和青色星点保持同一套视觉风格；源文件 `assets/icon.svg`，派生文件已入库：

| 平台 | 文件 | 接线 |
| --- | --- | --- |
| macOS（Dock / Finder） | `packaging/macos/AppIcon.icns` | `rune bundle --icon` 复制进 `Contents/Resources/` 并写进 Info.plist 的 `CFBundleIconFile` |
| 运行时窗口 / 任务栏（macOS / Windows） | `assets/icon-256.png` | `app()` 里 `rune::set_app_icon(include_bytes!(..))` |
| Windows 可执行文件 | `packaging/windows/ander.ico` | `build.rs` 编进 exe 的 `.rsrc` 段（`ander.rc`，缺 `rc` 时内置生成器） |
| Linux（桌面） | `assets/icon.svg` | `[rune-dist.linux]` 的 `id` 决定 `.desktop` 与 hicolor 文件名；`icon` 指定 SVG，装进 `hicolor/scalable/apps/`，WSLg 自带 librsvg 可读取 |
| iOS | `packaging/ios/AppIcon.appiconset/` | `cargo dist ios` 把整个 appiconset 拷进 Xcode 模板 |
| Android | `packaging/android/res/mipmap-*/ic_launcher.png` | 清单 `android:icon="@mipmap/ic_launcher"` |
| Web (wasm32) | 无独立图标 | 当前模板只启动 wasm；接入 Web 宿主后再补 favicon |

改图标只需重画 `assets/icon.svg`，导出为 `assets/icon-1024.png`（透明背景），然后：

```sh
cargo dist icons
```

一条命令覆盖 icns（16–512 含 @2x）、256 运行时 PNG、五档 Android mipmap、iOS 1024、Windows 多尺寸 ico
（只依赖 macOS 自带的 `sips` / `iconutil`）。

## 加一个工具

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

## 发布

```sh
# 1. 改版本（唯一来源），同步各平台清单
cargo dist version 0.2.0
# 2. 全绿再出包
cargo dist verify
cargo dist mac --release --dmg
cargo dist windows --release
cargo dist linux --release
cargo dist ios --release
cargo dist android --abi arm64-v8a --release
cargo dist wasm --release
# 3. 打 tag 并上传产物（校验和见 dist/<平台>/ander.bundle.json）
git tag -a v0.2.0 -m "Ander 0.2.0" && git push origin v0.2.0
gh release create v0.2.0 \
  dist/mac/ander-macos-x86_64.dmg \
  dist/windows/ander-windows-x86_64.zip dist/windows/ander-windows-x86_64-setup.exe \
  dist/linux/ander_0.2.0_amd64.deb dist/ios/Ander-ios.zip dist/android/ander-arm64-v8a.apk \
  --title "Ander 0.2.0" --notes "…"
# Web: 把 dist/web/ 整目录上传静态托管
```

| 产物 | 位置 |
| --- | --- |
| macOS | `dist/mac/Ander.app`、`dist/mac/ander-macos-x86_64.dmg` |
| Windows | `dist/windows/ander-windows-x86_64.zip`、`dist/windows/ander-windows-x86_64-setup.exe` |
| Linux | `dist/linux/ander_<version>_amd64.deb`（或 `arm64`） |
| iOS | `dist/ios/Ander-ios.zip`（内含 `Ander.xcframework` 或 `lib/`）+ `dist/ios/Template/`，Xcode Archive → TestFlight |
| Android | `dist/android/ander-<abi>.apk`（多 ABI 时是 universal APK） |
| Web | `dist/web/index.html`、`dist/web/ander.js`、`dist/web/ander_bg.wasm`、`dist/web/fonts/`；静态托管，当前模板仅加载 wasm，页面需补 canvas 宿主 |
| 收据 | `dist/<平台>/ander.bundle.json`（macOS/Windows/Linux）：bytes / sha256 / blake3 |

发布检查单：`cargo dist verify` 全绿、`cargo clippy` 无新增告警、`cargo dist version` 后各清单一致、
macOS 已公证并 staple、Android 用正式 keystore（debug keystore 不能上架）、iOS 用 Distribution 证书 Archive；
Web 把 `dist/web/` 整目录上传到静态托管，并让 `.wasm` 以 `application/wasm` 返回。

## 许可

[MIT](LICENSE)
