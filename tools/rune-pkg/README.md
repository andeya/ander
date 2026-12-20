# cargo-rune-pkg

Rune 应用的 Cargo 打包子命令：把 `rune bundle` / `rune android build` 没覆盖的
dmg 拖拽盘、iOS xcframework、Web wasm-bindgen 包、跨目标工具链、图标与版本同步
收敛到一个入口，并给所有平台统一的产物目录与清单。

零第三方依赖（无 serde/clap/anyhow），单文件二进制。

## 安装与调用

```sh
# 从仓库安装
cargo install --path tools/rune-pkg
cargo rune-pkg --version
cargo rune-pkg mac --dmg

# 发布到 crates.io 后
cargo install cargo-rune-pkg
```

Cargo 的子命令规则：`cargo rune-pkg ...` 会执行 PATH 里的 `cargo-rune-pkg`，并把
`rune-pkg` 作为第一个参数传入；本工具会剥掉它，因此直接执行
`cargo-rune-pkg mac` 也能用。宿主项目不需要任何 alias 或 `[alias]` 配置。

在项目根运行；不在项目根时用 `--manifest-path <Cargo.toml>`（项目根 = 该文件父目录）。
`rune` CLI 的解析顺序：

1. `$RUNE` 指向的文件（指错直接报错，不回退）；
2. PATH 里的 `rune`（项目 pin 了 rev 时先比对版本，不匹配则跳过）；
3. 项目内 `target/rune-cli` 按 rev 缓存的安装；
4. 项目 `Cargo.toml` pin 了 `anomalyco/rune` 时，从 cargo checkout 安装匹配 rev。

没有 pin 的项目只走 1/2/3，不会安装。

## 初始化项目

在 Rune 应用 crate 根（`Cargo.toml` 的 `[dependencies]` 含 `rune` 或 `rune-kit`）运行：

```sh
cargo rune-pkg init
cargo rune-pkg init --dry-run     # 只列出将写入的文件
cargo rune-pkg init --force       # 覆盖已有模板（会丢用户修改）
```

`init` 从 `Cargo.toml` 取 `package.name/version`、`[lib] name`、`[[bin]] name`，生成：

- `rune.toml`：`[bundle]` / `[android]` 与 `[rune-pkg.*]` 的最小可用配置；
- `packaging/{macos,windows,android,ios,web}/`：平台清单、模板、Windows `.rc`；
- `assets/icon-1024.png` + `icon-256.png` + `icon.svg`，以及由它们派生的 `.icns`、`.ico`、Android mipmap、iOS appiconset。

默认图标是同源的蓝底白圆，不依赖 `sips`/`iconutil`；替换 `assets/icon-1024.png` 后运行
`cargo rune-pkg icons`（macOS）即可重生成整套。未加 `--force` 时只补缺失文件，不覆盖
`rune.toml`、图标或平台清单；已有 `rune.toml` 会作为元数据来源继续使用。

## 配置标准

唯一配置源是项目根的 `rune.toml`。三层职责固定：

| 表 | 读取者 | 职责 |
|---|---|---|
| `[bundle]` | `rune bundle` | 包名/bin/id/格式/图标等上游字段；本工具只取 `name`、`bin`、`out_dir` |
| `[android]` | `rune android build` | manifest/res/ABI 等上游字段 |
| `[rune-pkg]` | `cargo-rune-pkg` | 平台编排 |
| `[rune-pkg.*]` | `cargo-rune-pkg` | 项目 glue（模板、图标、验证） |

### `[rune-pkg]`

| 键 | 默认 | 含义 |
|---|---|---|
| `all` | `["mac","windows","android","ios"]` | `cargo rune-pkg all` 的平台与顺序；可选 `mac/windows/android/ios/linux/wasm`（`web` 是 `wasm` 别名） |

### `[rune-pkg.ios]`

| 键 | 默认 |
|---|---|
| `template` | `packaging/ios`（整目录递归复制） |
| `min` | `16.0`（写入 `IPHONEOS_DEPLOYMENT_TARGET`） |

### `[rune-pkg.web]`

| 键 | 默认 |
|---|---|
| `template` | `packaging/web/index.html` |
| `fonts` | `packaging/web/fonts`（目录不存在则跳过） |

模板里的 `./%LIB%.js` 或 `./ander.js` 会替换成 `./<lib>.js`。

### `[rune-pkg.icons]`

| 键 | 默认 | 用途 |
|---|---|---|
| `source` | `assets/icon.png` | 1024 图标源 |
| `mac` | `packaging/macos/AppIcon.icns` | `icons` 输出 |
| `android` | `packaging/android/res` | `icons` 的 mipmap 根 |
| `ios` | `packaging/ios/AppIcon.appiconset` | `icons` 的 1024 输出 |
| `runtime` | `assets/icon-256.png` | 运行时图 |

### `[rune-pkg.windows]`

| 键 | 默认 | 说明 |
|---|---|---|
| `icon` | 空 → `packaging/windows/<bin>.ico` | 打包与 `icons` 共用 |
| `manifest` | 空 → `packaging/windows/<bin>.manifest` | 文件存在才校验 exe 内嵌清单 |

### `[rune-pkg.linux]`

| 键 | 默认 |
|---|---|
| `icon` | `assets/icon.svg` |
| `category` | `Utility`（FreeDesktop 分类） |

### `[rune-pkg.verify]`

| 键 | 默认 | 含义 |
|---|---|---|
| `scenes` | `[]` | 空则 `verify` 只跑 `cargo test` |
| `size` | `1120x736` | 无头快照尺寸 |

**校验规则**：`[rune-pkg*]` 里的未知表、未知键、拼错的平台名、非法 `size` 都在加载时
报错并给出行号；旧版扁平键（如 `ios_template`）会提示迁移到新表。上游
`[bundle]` / `[android]` 未知字段仍由 Rune 自己处理，本工具不越权。

## 产物标准

### 目录

`<out>` 默认取 `[bundle] out_dir`，缺省 `dist`；`-o/--out-dir` 单次覆盖 `<out>`。
所有平台固定落在自己的子目录，互不覆盖：

```text
<out>/
├── manifest.json           # 最近一次运行的成功平台汇总
├── mac/
│   ├── <Name>.app
│   ├── <bin>-macos-<arch>.dmg
│   └── manifest.json
├── windows/
├── linux/
├── android/
├── ios/
│   ├── <Name>.xcframework      # 无 xcodebuild 时是 lib/<sdk>/
│   ├── Template/               # [rune-pkg.ios] template 的整目录副本
│   ├── VERSION.txt
│   ├── <Name>-ios.zip
│   └── manifest.json
└── web/
    ├── index.html
    ├── <lib>.js
    ├── <lib>_bg.wasm
    ├── <fonts>                 # 可选
    └── manifest.json
```

- 平台内文件名保持 Rune 上游/操作系统约定（`.app`、Debian 的
  `<package>_<version>_<arch>.deb`、APK 的 ABI 名等），因为改名会破坏安装器与签名；
  rune-pkg 保证的是**目录稳定 + 清单索引**。
- `--dry-run` 不创建目录、不写清单；真构建成功后才写。
- 每次运行会重建该平台目录下的 `manifest.json`（列出顶层文件/目录及递归字节数），
  并写 `<out>/manifest.json` 记录本次成功平台。`all` 在所有平台结束后写一次汇总。
- 清单是确定性 JSON（按文件名排序、无时间戳），可直接进 CI 缓存/差异比较；
  `schema` 变更才需要消费方改代码。

`<out>/<platform>/manifest.json`：

```json
{
  "schema": 1,
  "package": "ander",
  "version": "0.1.0",
  "platform": "mac",
  "profile": "release",
  "path": "mac",
  "artifacts": [
    {"path": "Ander.app", "bytes": 34603008},
    {"path": "ander-macos-x86_64.dmg", "bytes": 20234240}
  ]
}
```

`<out>/manifest.json`：

```json
{
  "schema": 1,
  "package": "ander",
  "version": "0.1.0",
  "platforms": [
    {
      "platform": "mac",
      "profile": "release",
      "path": "mac",
      "artifacts": [
        {"path": "Ander.app", "bytes": 34603008},
        {"path": "ander-macos-x86_64.dmg", "bytes": 20234240}
      ]
    }
  ]
}
```

`artifacts[].path` 相对平台目录；`platforms[].path` 相对 `<out>`。目录型产物（`.app`、
`.xcframework`）的 `bytes` 是递归求和。

### 产物大小

`cargo rune-pkg size` 打印 `[profile.release]` 与 `<out>/` 各平台体积；缺 `strip` 会提示。
release 的优化仍归应用 `Cargo.toml`（推荐 `strip = "symbols"`、`lto = "thin"`、
`codegen-units = 1`、`panic = "abort"`），本工具不注入、不偷偷改 profile。

## profile 与调试

| 平台 | release（默认） | `--debug` |
|---|---|---|
| mac/windows/linux | `rune bundle` | `rune bundle --debug` |
| android | `rune android build --release` | 不传 `--release`（上游无 `--debug`） |
| ios | `cargo build --release` | `cargo build`（目录切到 `debug/`） |
| wasm | `cargo build --release` | `cargo build` |

同一命令同时给 `--release` 与 `--debug` 会报错。`--dry-run` 只打印将要执行的命令与
路径，不创建目录、不写清单；但仍会加载项目配置，Android 的上游 dry-run 还会校验
`kotlinc`。

## 命令

| 命令 | 说明 |
|---|---|
| `mac [--dmg]` | `.app`；`--dmg` 追加可拖拽安装盘 |
| `windows [--target TRIPLE]` | zip + setup.exe；缺 exe 时 `cargo xwin` 交叉编译 |
| `linux [--target TRIPLE]` | deb；非 Linux 主机先 `cargo zigbuild` |
| `android [--abi ABI]` | APK |
| `ios` | 静态库、xcframework、Xcode 模板、zip |
| `wasm` | wasm-bindgen 包 |
| `all` | 按 `[rune-pkg] all` 依次执行，单个失败不阻断其余 |
| `init [--force] [--dry-run]` | 在应用 crate 根生成 `rune.toml`、`packaging/` 与默认图标；已存在文件默认跳过 |
| `icons` | 从 `[rune-pkg.icons] source` 生成各平台图标（需 macOS 工具） |
| `version [X.Y.Z]` | 查版本 / 同步 Cargo.toml、iOS、Android 清单 |
| `verify` | `cargo test` + 配置的无头场景 |
| `size` | release profile 与产物大小 |

公共开关：`[-o DIR] [--debug] [--dry-run]`。退出码 `0` 成功、`1` 任一失败；错误写 stderr。

## 平台依赖

- macOS：Xcode 命令行工具（dmg 用 `hdiutil`）。
- iOS：macOS + rustup 的 `aarch64-apple-ios` / `aarch64-apple-ios-sim`；缺失时按提示安装。
- Android：SDK/NDK + JDK；Kotlin 由 Android Studio 或 `KOTLIN_HOME` 提供。
- Windows：`cargo-xwin` 交叉编译（非 Windows 主机）。
- Linux：本机直编；跨平台用 `zig` + `cargo-zigbuild`。
- Web：`rustup target add wasm32-unknown-unknown`，`wasm-bindgen-cli` 版本与
  `Cargo.lock` 中的依赖完全一致。

## 开发

```sh
cargo test --manifest-path tools/rune-pkg/Cargo.toml
cargo clippy --manifest-path tools/rune-pkg/Cargo.toml --all-targets -- -D warnings
cargo install --path tools/rune-pkg --root /tmp/rune-pkg
/tmp/rune-pkg/bin/cargo-rune-pkg --help
```

## 非目标

- 不复制 `rune bundle` 的签名/公证/MSIX/AppImage 逻辑，未知参数原样透传。
- `init` 只生成默认模板并提供替换点；打包阶段不猜项目模板，缺目录/图标在对应平台报错。
- 不并行打包：cargo 的全局锁会让并行构建互相等待。
- 不生成 SBOM、校验和或时间戳；清单只描述本次文件与字节数。
