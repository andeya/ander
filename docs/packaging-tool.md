# Rune 打包层：现状、边界与演进

`rune-dist`（`cargo dist`）要不要做成通用的 Rune 多平台打包器？结论先行：

* **可以，但不应长在 Ander 仓库里。** 通用格式与配置语义属于 Rune 上游；本仓库只该留项目 glue。
  否则会与 `AGENTS.md` 的两条不变量冲突：打包委托给 `rune`、`rune.toml` 是唯一配置源。
* **依赖已经很少。** 第三方 crate 为 0；剩下的“依赖”全是外部工具链，按平台按需检查。
* **先上游，后抽库。** 把 iOS、Web、跨目标工具链驱动补进 Rune；上游不接受时，再抽独立
  `rune-dist`，配置仍只读 `Cargo.toml` + `rune.toml`。

## 现状（可核对）

| 项 | 事实 |
|---|---|
| 规模 | `rune-dist` 33 个源文件；`src/` 13,553 行，其中 `tests.rs` 3,247 行；最大非测试文件 `config.rs` 793 行 |
| crate 依赖 | `rune-dist/Cargo.toml` 的 `[dependencies]` 为空 |
| 项目字面量 | 身份/产物名读 `Cargo.toml` + `rune.toml [bundle]`；剩余字面量集中在 iOS/Web 模板、图标源与测试夹具 |
| 委托 | `rune bundle`：app、app-zip、dmg、win-dir、win-zip、win-setup、msix、linux-dir、tar-gz、deb、appimage；`rune android build`：APK |
| 本地补齐 | iOS xcframework + zip、Web（wasm-bindgen + 模板；宿主 canvas 由应用模板提供）、Linux 交叉（zigbuild）、Windows 交叉（xwin）、按 rev 安装 `rune-cli`、图标/版本同步、`verify` |
| 外部工具 | cargo/rustup、`hdiutil`、`sips`/`iconutil`/`xcodebuild`、`zig`（PATH / `ZIG` / Python `ziglang`）+`cargo-zigbuild`、`cargo-xwin`、`wasm-bindgen`、Android SDK/NDK/JDK |
| 自写解析 | `package_key`（TOML 子集）、`pe_layout`/`rva_to_offset`/`embedded_manifest`（PE）、`ico`（ICO 编码），合计约 130 行 |

## 第一性原理

**数据形状。** 输入只有三样：`Cargo.toml`（name/version）、`rune.toml`（bundle/android）、
已编译的二进制或 Rust target。目标（Target）与格式（Format）在入口解析成枚举，内部不再拼字符串。
输出只有 `out_dir` 下的产物与一份收据。非法状态（未知架构、未知格式、非 Linux 目标）在入口拒绝。

**依赖方向。**

```text
Cargo.toml + rune.toml ──> driver ──> rune CLI ──> out_dir
                              └──────> 缺失格式适配器（iOS / Web）
```

**职责边界。**

| 层 | 拥有 | 不知道 |
|---|---|---|
| 项目 glue | 图标源、iOS/Web 模板、版本清单、`verify` 场景 | 打包格式细节 |
| 通用 driver | 目标矩阵、工具链检查、`cargo build`/交叉、`rune bundle --bin-path`、收据 | 应用名、图标、模板 |
| Rune | 格式语义、签名、收据 | 某个项目的私有模板 |

driver 里出现 `Ander`、`packaging/ios`、`assets/icon-1024.png`，就说明边界破了。今天
`mac`、`ios`、`windows`、`wasm` 各自带着这类常量，是把它们抽成 `BundleConfig` 的唯一理由；
抽的时候保持 `cargo dist` 行为与产物字节不变。

## 依赖预算

零 crate 的代价是自写 TOML 子集、PE 解析与 ICO 编码。对“只服务本仓库”的 rune-dist 这是划算的；
对“任意 Rune 项目”的通用工具则不划算：它必须读别人的 `rune.toml`，而自写解析器会与上游漂移。

两条路：

* **A（推荐）借用 Rune 的解析**：`rune bundle --dry-run --json` 已输出 `name`、`executable`、
  `app_id`、`version`、`target` 与各产物路径（实测 Ander 得到 `executable: "ander"`、
  `target: "macos-x86_64"`、`dist/Ander.app`）。driver 读这份 JSON（std 足够），
  不新增依赖，语义永远与 Rune 一致。
* **B 引入 `toml` + `serde`**：只有独立发布、且 Rune 不提供稳定 JSON 计划时才值得；
  代价是两个 crate 与一套需要跟随上游的 schema。

无论哪条，都不新增第三方配置格式；`rune.toml` 仍是唯一来源。

## 演进切片

每片单独可验收，失败可回退：

1. **定边界**（本文件）：README/usage 标出“glue vs driver vs rune”，不再宣称 rune-dist 自研打包。
2. **抽配置**：新增 `BundleConfig { name, bin, id, out_dir, version, icon }`，从 `Cargo.toml` /
   `rune.toml` 读取；`mac`/`ios`/`windows`/`wasm` 改用它。验收：`cargo dist verify` 绿，
   `dist/` 各产物 sha256 与改动前逐字节一致（签名/时间戳字段除外）。
3. **上游缺口**：向 Rune 提 `rune bundle --format ios`、`--format web`、`--target` 自动选
   zig/xwin。上游合并后删除本地适配器（“先减后加”）。
4. **多平台编排**：优先让 Rune 提供 `rune pkg --all`；否则 rune-dist 只保留矩阵与失败汇总。

前三片都不改 `dist/` 布局，也不增加 crate 依赖。

## 非目标

* 不复制 `rune` 的 dmg / MSIX / deb / AppImage 组装逻辑。
* 不引入 npm/make/Gradle，也不给 rune-dist 增加第三方依赖。
* 不为“通用”改平台内产物命名；目录统一为 `<out>/<platform>/` 并加 `manifest.json`，
  以 the rune-dist repository's README 为准。
* 不在 driver 里保留应用名、模板路径等 glue 常量。

## 一句话

通用能力向上游走，项目差异向下沉；rune-dist 的终点是一层薄编排，而不是第二个 `rune bundle`。
