# AGENTS.md

给在本仓库工作的 AI / 工程师的操作手册。所有改动以可量化验证为准；升级 Rune 时执行下文
「Rune 升级流程」，不得用「上游变了」当作跳过验证的理由。

## 项目速览

- Rust 2024；GUI 完全由 [Rune](https://github.com/anomalyco/rune) 原生渲染，无 WebView、无前端工具链。
- 同一套代码跑 macOS / Windows / Linux / iOS / Android / Web(wasm32)；已实机验证 macOS、Android、iOS。
- 唯一可变状态是 `src/state.rs` 的 `AppState`；工具是 `src/plugins/` 下的自包含模块。
- 打包入口是标准 Cargo 子命令 `cargo rune-dist`（`rune-dist`，package/binary 均为
  `cargo-rune-dist`，零第三方依赖）；`cargo install --path ../rune-dist` 后无需 alias。
  本仓库的 `cargo dist*` 是开发期别名。工具可在任意项目根运行：`--manifest-path` 指项目，
  `$RUNE` / `PATH` / 项目缓存依次解析 CLI。
- 产物标准：`<out>/<platform>/`（mac/windows/linux/android/ios/web）+ 每层确定性
  `manifest.json`；平台内文件名保持上游/安装器约定。`--dry-run` 不建目录、不写清单。
- 配置：`rune.toml`（`[bundle]`/`[android]` 归 Rune，`[rune-dist.*]` 是项目 glue）、
  `.cargo/config.toml`（别名 + Windows 静态 CRT）、`Cargo.toml`（profile 与 pin）。

```sh
cargo run                     # 桌面运行（release 更顺）
cargo test                    # 单元测试 + 无窗口 UI 测试
cargo dist init                # 新应用：生成 rune.toml、packaging/、.cargo/config.toml 与默认图标
cargo dist doctor              # 只读预检外部工具链；加 --strict 让缺失项返回非零
cargo dist verify              # cargo test + 三个场景的无头快照体检
cargo snap out.png --size 1120x736 --theme dark   # 无头出图
cargo layout out.json --scene rent                # 无头出布局树
cargo scenes                                      # 列出快照场景
```

## Rust 代码规范

Rust 改动以仓库内置的 [Beautiful Rust](https://github.com/morganlinton/BeautifulRust) skills 为工作流，
并以其汇集的 [Google Rust Style Guide](https://google.github.io/styleguide/rustguide.html)、
[Rust API Guidelines](https://rust-lang.github.io/api-guidelines/)、Effective Rust、
Rust Design Patterns、Microsoft Pragmatic Rust Guidelines 为审查基准。Google 指南中 Chrome 专属的
布局规则（例如单目录 flat layout）不适用于本 Cargo 项目；与本文不变量冲突时，以不变量为准。

- 写、改、重构、调试 Rust 前先读 `.agents/skills/rust-best-practices/SKILL.md`；
  需要原始论证时查它的 `references/`。
- 评审文件、crate 或 diff 时用 `.agents/skills/rust-review/SKILL.md`，输出按
  must fix / should fix / consider 分级，每条给出 `file:line`、规则来源和最小修复。
- 从 C/C++/Python/Go/JavaScript 迁移时用 `.agents/skills/rust-port/SKILL.md`：
  先移植测试，再设计 Rust API，最后写 `PORTING.md` 记录行为差异。
- skills 同时安装在系统 `~/.agents/skills/` 与项目 `.agents/skills/`；项目里的
  `.claude/skills`、`.cursor/skills`、`.github/skills`、`.gemini/skills` 是指向
  `.agents/skills` 的相对符号链接，供不同 agent 读取。来源版本记录在
  `.agents/skills/BeautifulRust-VERSION`（MIT，见 `BeautifulRust-LICENSE`）。
- 交付前跑 `cargo fmt --all -- --check`、
  `cargo clippy --all-targets --all-features -- -D warnings`、`cargo test`；
  公开 API 或文档改动再跑 `cargo doc --no-deps`。CI 用 `-D warnings`，不在源码里写
  `#![deny(warnings)]`。
- 格式以 `rustfmt --edition 2024` 为准，不手工规避；不使用 unstable feature。
- `use` 按模块组织，一条 `use` 只从一个模块导入；不新增 glob import（现有
  `rune-dist` 的 `prelude` 是历史例外，新增代码直接导入具体项）。
- 生产代码用 `?` / `expect("原因")` 携带失败上下文，不用 `unwrap()` 控制正常路径；
  测试代码可省略。每个 `expect` / `assert!` / `panic!` 的文案带上出错的输入或值。
- 不可变数据优先借用（`&str` / `&[T]` / `impl AsRef`），避免不必要的 `clone`、`Rc`、`Arc`。
- API 设计优先用 `enum` 代替 bool、具名字段代替元组；需要时使用 `#[must_use]` /
  `#[non_exhaustive]`。公开的 `Result` 文档写 `# Errors`，可触发的 panic 写 `# Panics`。
- 错误用 `Result` 表达，不用 `panic!` / `catch_unwind` 控制流程。抑制 lint 用
  `#[expect(lint, reason = "...")]`，不用裸 `#[allow]`；`unsafe` 只允许 `src/lib.rs` 的
  C 入口与 `src/install_ui.rs` 的 TaskDialog 消息封装，每个 `unsafe` 块写 `// SAFETY:`。
- 注释解释「为什么」与不变量，不复述代码；性能/体积结论必须给出前后可复现的数字。
- Beautiful Rust 的 `lints/` 是可选强化项，当前未全量启用；若要启用，单独提交并先清理
  所有告警。现有硬门槛是上面的 `clippy -D warnings`。

## 不变量

1. **Rune 版本只有一个来源**：`Cargo.toml` 里 `rune` / `rune-kit` / `rune-update` 三处 `rev` 必须完全相同；
   `Cargo.lock`、README 徽章与正文里的 rev、性能/体积/测试数等数字必须随之同步。
2. **打包配置只有一个来源**：`rune.toml`。命令行只覆盖单次需要的项，不在 `rune-dist` 里复制一份默认值。
   `[rune-dist.*]` 的未知表/未知键在加载时报错，新增字段必须同步 the rune-dist repository's README 的配置表。
3. **版本号只有一个来源**：`Cargo.toml` 的 `version`。只通过 `cargo dist version X.Y.Z` 同步各平台清单。
4. **界面是保留模式**：`view` 只读状态，派生数据（金额、搜索结果）每次现算，不缓存第二份真相；
   空闲帧不重绘。
5. **无头路径必须可复现**：带 `--snap` / `--tree` / `--script` 等工具参数时用内存偏好，
   不读写用户真实设置；输出只由 `--scene` / `--theme` / `--size` 决定。
6. `unsafe` 只允许出现在 `src/lib.rs` 的 C 入口与 `src/install_ui.rs` 的 Windows TaskDialog
   消息封装，并带 `#[expect(unsafe_code, reason = "...")]` 与每个块前的 `// SAFETY:` 注释；
   其他位置由 `#![deny(unsafe_code)]` 挡住。
7. 不引入前端工具链（npm/make/Gradle），不给 `rune-dist` 增加第三方依赖。
8. 新工具照现有插件模式：`TOOL` 静态 + `State` + `render`，纯计算放 `calc.rs` 并用普通单元测试覆盖；
   注册表与 `load` / `save` 同步更新。
9. **打包产物只有一个标准**：平台目录、`manifest.json` schema 与 `--dry-run` 行为以
   the rune-dist repository's README 为准；改目录/清单必须同步 README、`docs/rune-dist.md` 与消费方。

## Rune 升级流程

升级 = 换 `rev`，并以新版本为地基重新设计本项目；不是把编译错误逐个补掉的机械迁移。
全程使用 `/skill:ub-mode`（First Make it Work → Then Make it Right → Follow Practice）与
`/skill:preempting`（定范围 → 深挖 → 实锤 → 修复 → 证明 → 下一轮）保驾护航。

### 0. 锁基线

升级前记录，升级后逐项对比；没有基线就没有「提升」：

- `cargo test` 实际通过数；
- `RUNE_CPU_FIRST=only cargo dist verify` 结果；
- 无头基线：三个场景 × 深浅主题的 PNG、`--tree` 布局树与运行日志（见下节，存 `target/rune-upgrade/before/`）；
- 帧耗时：运行时打印的 `frame cpu mean/p95` 与 `first frame`、`at-rest frames`；
- 体积：`du -h dist/Ander.app/Contents/MacOS/ander`，以及 `dist/ander.bundle.json` 里各产物字节数；
- 平台现状：哪些平台本机可构建、可安装、可运行。

### 1. 调研新版本变更（先读，再动代码）

不要等编译器告诉你哪里坏了。拿到旧 rev 与新 rev 后：

```sh
git clone https://github.com/anomalyco/rune /tmp/rune
git -C /tmp/rune log --oneline OLD_REV..NEW_REV
git -C /tmp/rune diff --stat OLD_REV NEW_REV
git -C /tmp/rune diff OLD_REV NEW_REV -- crates/rune/src crates/rune-kit crates/rune-update docs README.md
```

同时读：release notes / CHANGELOG / 迁移指南 / 新 README / 新示例。产出变更清单，逐条归类：

- **破坏性 API**：`rune`、`rune-kit`（`shell-layout`）、`rune-update`（`win-install`）的类型、函数、trait 变化；
- **行为变化**：渲染后端、平台门槛（如 `MACOS_FLOOR`）、输入/IME、安全区、深色模式、无障碍、
  无头渲染与 `RUNE_CPU_FIRST` 语义；
- **CLI / 打包契约**：`rune bundle`、`rune android build` 的参数、`rune.toml` 字段、产物布局；
- **新能力**：能删掉我们本地补丁的新 API；
- **移除/退役**：我们仍在依赖的旧路径（例如已退役的 wgpu 回退）。

**必查「上游已补齐」清单**：`rune-dist` 里的 dmg 组装、iOS xcframework/zip、Windows 安装向导、
`build.rs` 的 `.rsrc` 生成、版本同步，以及 README 记录的平台 workaround。上游若已提供，
删除本地实现，不要两套并存。

### 2. 第一性原理再设计

先回答，再写代码：

1. 如果今天从零开始，用新版本 Rune 会怎么组织外壳、状态、插件、主题、打包？
2. 新版本让哪些抽象、兼容层、手写 workaround 变得不必要？**先减后加**。
3. 哪些数据形状/API 能让非法状态不可表达（而不是继续靠约定）？
4. 平台矩阵是否变化（新增后端、最低系统版本、Web/OHOS 状态）？同步 `rune.toml`、README、CI/命令。
5. 依赖特性是否可裁剪（`default-features`、feature 组合）以减小体积、缩短冷构建？

设计结论落到「六维目标」表，每项都有基线、目标、验证方式：

| 维度 | 必须回答 |
| --- | --- |
| 功能 | 新版本允许补哪些能力？哪些功能因 API 变化需要重写？ |
| UI 美观 | 排版、层次、图标、深浅色、窗口尺寸自适应如何变好？用快照前后对比证明。 |
| 多平台 | 每个平台（macOS/Windows/Linux/iOS/Android/Web）构建、启动、输入、安全区、分享出口是否仍正确？ |
| 性能 | 首帧、`frame cpu mean/p95`、启动时间、布局耗时相对基线不退化；有优化则给数字。 |
| 包体积 | macOS 二进制（当前约 32 MB）、APK、zip 不无理由增长；优先删依赖/裁剪 feature。 |
| 用户体验 | 快捷键、空状态、错误提示、Toast、返回手势、无头/分享等路径逐项回归。 |

不允许「为设计而设计」：没有可验证收益的抽象不加；删除代码同样要证明行为不变。

### 3. 实施

- 按 ub-mode：先让新 rev 编译并跑通（Make it Work），再对齐行为（Make it Right），最后做设计与性能（Practice）。
- 按 preempting 分轮：每轮只圈定一个范围（如「外壳 API 迁移」「截图分享」「打包/体积」），
  轮换产品、UI、领域、架构、测试、安全、Rust 专家视角挖问题，实锤后再修，修完给出证据，再进下一轮。
- 每轮保持小步可回滚：一次只动一个可验证单元，`cargo test` / 快照绿了再继续。
- 先删后加：上游已提供的包装、失效的 workaround、只为一个旧 bug 存在的分支，随迁移删除。
- 平台专属代码（Windows 安装、Android/iOS 宿主、macOS 最低版本）改动必须说明验证方式；
  本机无法验证时明确标注「未实机验证」，不得默认宣称支持。

### 4. 无头渲染与布局验证（Rune 回归护栏）

`cargo dist verify` 只保证三个场景能出图且不是空白（> 5 KB），**不做像素基线比对**；
它挡住「白屏/崩溃」，挡不住布局错位、配色漂移、字号回归。升级时必须自己留基线并对比：

```sh
# 升级前：固化旧版本的画面、布局树与帧指标（保留到升级结束）
mkdir -p target/rune-upgrade/before
for scene in home rent settings; do
  for theme in light dark; do
    RUNE_CPU_FIRST=only cargo snap "target/rune-upgrade/before/$scene-$theme.png" \
      --scene "$scene" --theme "$theme" --size 1120x736 --scale 1 \
      2>&1 | tee "target/rune-upgrade/before/$scene-$theme.log"
  done
  cargo layout "target/rune-upgrade/before/$scene.json" \
    --scene "$scene" --size 1120x736 --scale 1
done

# 升级后：完全相同的参数重出到 after/，再逐项对比
mkdir -p target/rune-upgrade/after
# ...同上，把 before 换成 after...

# 布局树结构对比（忽略格式化噪声）
git diff --no-index target/rune-upgrade/before/rent.json target/rune-upgrade/after/rent.json
```

注意用 `cargo layout` 而不是 `cargo tree`：cargo 内置的 `tree` 优先于 `.cargo/config.toml` 别名，
后者永远不会被执行（实测 `cargo tree out.json` 报 `unexpected argument`）。

对比标准：

- **同参可比**：只允许 `before` / `after` 的输出路径不同；`--scene` / `--theme` / `--size` / `--scale`
  必须一致。`--scale 1` 消除不同 DPI 机器的差异；`--tree` 同样接受 `--scale`，
  否则布局树会按本机 DPI 输出（实测 2x 屏为 `"scale": 2.0`），跨机器不可比。
- **图像**：逐像素比对（ImageMagick `compare` 或自写小工具）并肉眼复核。任何差异都要能解释为本次
  有意改动；无意差异修掉，有意改动同步更新 `docs/*.png`。
- **布局树**：关注节点 key、bounds、文本内容与层级；纯 JSON 格式差异不算回归。
- **CPU/GPU 路径**：macOS 12.x 或无可用 GPU 时必须 `RUNE_CPU_FIRST=only`（Metal 探测在
  `MACOS_FLOOR = 13` 以下会崩）；GPU 机器另跑一次真实窗口，确认 `first frame` 与
  `frame cpu mean/p95` 相对基线不退化。
- **保留模式**：确认空闲时 `at-rest frames` 为 0；若新版本开始空转重绘，视为性能回归。
- **可复现**：`--snap` / `--tree` 启动时使用内存偏好，不读写真实设置；同一参数重复跑两次结果应一致。

### 5. 验证矩阵（升级后全跑）

```sh
cargo test
RUNE_CPU_FIRST=only cargo dist verify          # 测试 + 三个场景快照（仅防空白，不等于基线比对）
cargo snap /tmp/ander-home.png --scene home --size 1120x736 --theme dark --scale 1
cargo layout /tmp/ander-rent.json --scene rent --size 1120x736 --scale 1
cargo scenes

cargo dist all --dry-run                        # 打包计划与工具链自检
cargo dist mac --dmg                            # macOS（含最低系统版本检查）
cargo dist android --abi arm64-v8a              # Android
cargo dist ios                                  # iOS 静态库 + 模板 + zip
cargo dist windows                              # Windows（或 cargo xwin 交叉后打包）
```

- 按上节对比升级前后的 PNG 与布局树，逐像素/逐布局确认 UI 变化是有意为之；更新 `docs/*.png` 时同步 README。
- 记录升级后的 `frame cpu mean/p95`、`first frame`、`at-rest frames`、二进制/APK 体积，与基线并列写进提交说明或 PR。
- 至少对每个可编译 target 执行 `cargo check`；Windows/Linux/Web 未实机验证时保持 README 的诚实标注。
- UI/交互回归可用 `/skill:dogfood` 做探索式走查：真实窗口里点一遍主路径与边界路径，截图留证。

### 6. 收尾与同步

- 同步三处 rev、`Cargo.lock`、README 徽章与正文（rev、测试数、体积、性能数字、平台支持表、
  上游 workaround 说明、rune.toml 字段）。
- 若 `rune bundle` / `rune android build` 的契约变化，同步 `rune.toml`、`rune-dist` 与 README 命令。
- 更新 `docs/*.png` 截图（若 UI 变了），确认 README 截图仍是实拍而非旧图。
- 提交信息写清：为什么升级、调研到哪些变更、六维目标达成情况、跑了哪些验证与结果。
- 遗留未验证项、未达标项、上游缺陷必须显式列出，不得静默降级支持范围。

## 通用改动要求

- 先读现有实现与约定，复用现有模式；不新增第二套约定。
- 行为变化跑对应测试与调用方测试；纯重构跑项目定义的检查（`cargo test` / `cargo dist verify`）。
- 不写只验证 wiring、源码文本或必然为真的测试；测试必须能抓住用户可见的回归。
- 新增依赖需给出必要性、体积与许可影响；能用现有 `rune`/`rune-kit`/标准库解决就不加。
- 文档只写用户可感知的事实，过期数字（测试数、体积、性能、rev）随代码一起改。
