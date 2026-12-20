# rune-pkg：Rune 多平台打包工具（计划）

目标：把 `tools/xtask` 从“一个 2130 行的 main.rs”重构为独立的 `rune-pkg` crate——
高内聚、启动快、行为可测、容易加平台。`cargo pkg` 及快捷别名保持不变。

## 1. 目标与验收

| 维度 | 目标 | 验收方式 |
|---|---|---|
| 高内聚 | `main.rs` 只做分发；每个平台一个模块；共享状态只有 `root`/`args`，缓存用 `OnceLock` | 文件行数上限、`mod` 清单、无跨平台调用 |
| 高性能 | 一次运行只解析一次配置/工具链；复用已编译二进制；不重复安装 `rune` | `--dry-run` 启动耗时；重复打包不触发多余 `cargo build` |
| 高质量 | 零第三方 crate；行为测试覆盖每个平台的计划与命名；新代码 CRAP < 10；mutator 0 survivors | `cargo test`、crapper、dryer、mutator、rustfmt、clippy |
| 易用 | `cargo pkg <平台>`、`--dry-run`、失败汇总、错误带修复建议 | 逐命令跑 `--help` 与 dry-run |
| 易维护 | 模块 < 450 行、函数 < 60 行；每个模块有 `//!` 契约；平台差异只在该平台模块 | 行数检查、评审、新增平台清单 |

## 2. 调研结论（决定设计的事实）

1. **不能把 `rune-cli` 当库依赖。** 它是 `lib.rs` + `main.rs`，公开 `bundle::{BundleArgs, run,
   run_with_extras, config}`，但 `Cargo.toml` 写着 `publish = false`。实测 git 依赖
   `rune-json` 成功、`rune-cli` 报 `could not be found`（Cargo 不把未发布包放进可选集合）。
   要链接，必须先让上游发布 `rune-bundle` 之类的库 crate；本计划不等待上游。
2. **`rune bundle` 已覆盖桌面格式**：app、app-zip、dmg；win-dir/zip/setup/msix；
   linux-dir/tar-gz/deb/appimage。缺口只有 iOS、Web、跨目标工具链驱动与多平台编排。
3. **xtask 现状**：2130 行、70 个函数、38 处 `Ander`/`ander` 字面量、0 个第三方依赖、25 个测试。
   平台代码与通用函数交错，`main.rs` 同时承担 CLI、配置解析、工具链、打包与版本同步。
4. **主机限制**：本机 macOS x86_64，无 Linux/Windows 实机；Linux deb 与 Windows 产物只能做
   结构校验与 dry-run，不能宣称实机启动。

## 3. 架构

```text
tools/rune-pkg/
├── Cargo.toml              # 零依赖；独立 [workspace]
└── src/
    ├── main.rs             # 分发 + usage（不含平台逻辑）
    ├── cli.rs              # Profile、flag 读取、Target/Format 解析、shell 引号
    ├── config.rs           # Cargo.toml / rune.toml 子集 → BundleConfig
    ├── process.rs          # 子进程、PATH 探测、rustup、环境变量
    ├── rune.rs             # 按 rev 定位/安装/调用 rune CLI
    ├── all.rs              # 多平台编排与失败汇总
    ├── mac.rs              # app/dmg + hdiutil 拖拽盘
    ├── android.rs          # rune android build
    ├── ios.rs              # xcframework + zip
    ├── windows.rs          # xwin 构建 + PE 清单校验
    ├── linux.rs            # zigbuild + deb/appimage
    ├── wasm.rs             # wasm-bindgen + web 模板
    ├── icons.rs            # png/icns/ico/android 图标派生
    ├── version.rs          # 版本号唯一来源同步
    └── verify.rs           # 测试 + 无头快照体检
```

**数据流**

```text
argv ──> main::main(root) ──> platform::{mac,android,ios,windows,linux,wasm}(root, args)
                                ├── cli::{profile_of, required_value}
                                ├── config::BundleConfig（身份/产物目录）
                                ├── process::{cargo, zigbuild, xwin, rustup}
                                └── rune::{bundle, android}
```

**规则**

* `Ctx` 只读；一次运行只加载一次；平台函数不互相调用。
* `rune` 路径与 rustup 目标列表用 `OnceLock` 缓存，`all` 里不重复探测。
* 平台模块拥有自己的参数、构建命令、产物命名与测试；共享的只有 `process`/`config`/`rune`。
* `main.rs` 的 `match` 是唯一新增平台的入口；新增平台不得改其它平台模块。
* 错误统一为 `Result<(), String>`，消息必须包含“下一步怎么做”（安装什么、跑什么命令）。

## 4. 维护性约束

* 单文件 ≤ 450 行，单函数 ≤ 60 行；超限就拆测试或拆函数（CRAP < 10 是硬门）。
* 每个模块顶部写 `//!`：输入、输出、依赖的外部工具、失败模式。
* 平台差异只允许出现在该平台模块；`config.rs` 是唯一读取 `Cargo.toml`/`rune.toml` 的地方。
* 项目字面量（`Ander`、`ander`、模板路径）先进 `BundleConfig` 默认值，平台模块只读字段。
* 测试跟着行为走：命名、计划命令、参数转发、错误建议；不测 wiring 与源码文本。
* 提交前：`cargo test`、rustfmt、clippy、crapper、dryer、mutator。

## 5. 迁移步骤（每步可回退）

1. **建 crate**：复制 `tools/xtask` → `tools/rune-pkg`，package/bin 改名；测试全绿。
2. **拆通用层**：`process`、`rune`、`cli`、`config` 先搬，`main.rs` 缩小；每步编译 + 测试。
3. **拆平台层**：mac/android/ios/windows/linux/wasm 依次搬；每搬一个跑该平台 dry-run。
4. **加缓存**：`OnceLock` 管 `rune` 路径与 rustup 目标；重复 dry-run 的耗时对比。
5. **配置化**：`BundleConfig` 读 `[package]` 与 `[bundle]`，替换主要硬编码；产物 sha256 对比。
6. **切换入口**：`.cargo/config.toml` 指向 `tools/rune-pkg`；删除 `tools/xtask`；同步 README/AGENTS。
7. **全量验证**：tests、dry-run 矩阵、至少一次真实 macOS 打包、质量门。

## 6. 验证矩阵

| 检查 | 命令/方式 | 通过标准 |
|---|---|---|
| 单元与行为测试 | `cargo test --manifest-path tools/rune-pkg/Cargo.toml` | 全绿，数量 ≥ 25 |
| 计划输出 | `cargo rune-pkg {mac,linux,windows,android,ios,wasm,all} --dry-run` | 命令与产物路径正确，无需工具链已装 |
| 真实产物 | `cargo pkg mac --dmg`（或复用已有二进制） | `dist/` 结构与当前一致 |
| 启动性能 | `time target/release/cargo-rune-pkg --help` 与 dry-run | < 50 ms（本机） |
| 静态质量 | rustfmt、clippy、crapper、dryer、mutator | 0 警告 / 0 重复 / 0 survivors |
| 兼容性 | 旧命令逐条对照 | 参数、产物名、错误语义不变 |

## 7. 风险

* **产物回归**：迁移只做移动与改名，不改命令拼接；每步用 dry-run 命令文本对照旧版。
* **平台未实机**：Linux/Windows 标注“未实机验证”，不因结构测试通过就宣称支持。
* **`all` 语义**：维持现有集合（mac/Windows/Android/iOS），不偷偷加入 Linux/Web。
* **回滚**：`tools/xtask` 在切换前保留；一个提交整体替换别名，出问题直接 revert。

## 8. 调研修订（v2）

实测后调整：

* `rune-cli` 的 `publish = false` 是硬阻断，不是配置问题：同一 rev 下 `rune-json` 可作 git 依赖，
  `rune-cli` 直接 `could not be found`。因此“链接 Rune 打包 API”只能作为上游提案，不能进本期实现。
* clippy 组件已安装（`clippy 0.1.99`），质量门可以要求 `-D warnings`。
* `tools/xtask` 目录含 91 MB 的 `target/` 与 `.metrics/`；新 crate 只复制 `Cargo.toml`、`Cargo.lock`、
  `src/`，构建产物从零生成，避免把旧缓存带进新目录。
* 保持 `Result<(), String>`：迁移期不引入自定义错误类型，避免 70 个签名同时变化；错误文本统一
  以“原因 + 下一步”呈现。等模块稳定后再评估 typed error。
* `all` 维持 mac/Windows/Android/iOS 四步；Linux/Web 仍单独跑（交叉工具链与浏览器验证成本不同）。
* 性能优化只做“不重复”的事：`rune` 路径、rustup 目标列表用 `OnceLock`；不做并行打包
  （cargo 全局锁会让并行构建互相等待，收益不稳定）。

## 9. 实测结果（执行后）

| 项 | 结果 |
|---|---|
| 结构 | `src/` 16 个文件；非测试 1,938 行；最大 `linux.rs` 221 行；`main.rs` 130 行只做分发 |
| 单元测试 | `cargo test` 27 passed |
| 行为等价 | `mac/android/ios/windows/linux/wasm --dry-run` 与重构前逐字节一致（6/6 SAME） |
| 启动耗时 | release 二进制 `--help` / 各平台 `--dry-run` 实测均 < 10 ms（`time` 分辨率 0.00s） |
| 缓存 | `rune` 路径与 rustup 目标用 `OnceLock`；`all` 不再每平台重复解析 |
| 真实产物 | `cargo pkg mac --dmg` → `dist/ander-macos-x86_64.dmg`（19 MB，4m33s 全量构建）<br>`cargo pkg-linux` → `dist/ander_0.1.0_amd64.deb` 18,463,330 B / sha256 `bc7880ca0f46`（9.3s）<br>`cargo pkg-wasm` → `dist/web/{ander.js,ander_bg.wasm,index.html}`（4.6s） |
| 静态质量 | clippy `-D warnings` 干净；rustfmt 干净；dryer 0 重复；mutator 288 个变异体 0 survived |
| 配置化 | `BundleConfig` 读 `[package]` 与 `[bundle]`（name/bin/out_dir/version）及 `[lib] name`；mac/windows/linux/wasm/ios 的产物名与路径已改用它 |

**未达标/明确边界**

- crapper：平台函数 CRAP 仍高（`ios` 37 CC、`linux` 25、`wasm` 24、`windows` 22），因为测试只覆盖纯函数，
  平台编排函数在单元测试里覆盖率为 0。要压到 CRAP < 10，需要把编排拆成可测的参数/路径构造器，
  并补 dry-run 级测试；本轮以“CRAP 不高于重构前、mutator 0 survivors”为门，未宣称达标。
- iOS 的 Swift/Info.plist 模板、Web 的字体清单仍按本项目目录约定；`{name}.xcframework`、
  `lib{lib}.a`、`{name}-ios.zip` 已参数化，但模板文件名未通用化。
- Linux/Windows 未实机验证；只验证了 dry-run、结构校验与 macOS 本机产物。

## 10. 通用化 v2（按 Rune 官方契约）

- 项目根改为 `--manifest-path` 或从 cwd 向上发现；工具不再依赖 `CARGO_MANIFEST_DIR`，
  因此可在任意 Rune 项目里运行。
- `rune` 解析顺序：`$RUNE` → `PATH`（先比对 pin 的 rev）→ 项目内按 rev 缓存的安装 → 按 pin 安装；
  没有 pin 的项目不尝试安装。
- `[rune-pkg.*]` 承载项目 glue：iOS 模板目录/部署版本、Web 模板/字体、图标源与各平台输出、
  verify 场景/尺寸、`all` 平台列表。上游 `[bundle]`/`[android]` 语义不变。
- iOS 模板改为递归复制整个目录；Web 支持 `./%LIB%.js` 占位；Windows 清单只在文件存在时校验；
  Linux 图标/分类可配置。
- 新增 `cargo pkg size`：打印 `[profile.release]` 与 `out_dir` 各产物体积，缺 `strip` 时提示。
- release/debug 逐平台实测：mac/windows/linux 传 `--debug`；android 仅 release 传 `--release`；
  iOS/wasm 只切 cargo profile。`--release` 与 `--debug` 同时给直接报错。
- 通用项目实测：临时 `Cargo.toml` + `rune.toml`（name=demo-app、lib=demo_core）下，
  `ios/wasm/size/all --dry-run` 均按新身份与路径输出，不依赖仓库内布局。
