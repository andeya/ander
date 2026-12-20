# rune-pkg：通用 Rune 应用打包器

`tools/rune-pkg` 是零第三方依赖的独立 crate，入口仍是 `cargo pkg*`。它只做 Rune 官方 CLI
没覆盖的编排：iOS xcframework、Web wasm-bindgen 包、dmg 拖拽盘、Windows 清单校验、
跨目标工具链与图标/版本同步；桌面、Android、deb 等产物一律交给 `rune bundle` /
`rune android build`，配置与收据语义跟上游一致。

## 运行

```sh
cargo pkg mac|windows|linux|android|ios|wasm|all|size|verify ...
cargo pkg --manifest-path ../app/Cargo.toml mac   # 不在项目根时
rune-pkg --version
```

项目根按 `--manifest-path`，否则从当前目录向上找 `Cargo.toml`。`rune` 按以下顺序解析：

1. `$RUNE` 指向的可执行文件；
2. `PATH` 里的 `rune`（若项目 pin 了 rev，先跑 `rune --version` 比对，不匹配则跳过）；
3. 项目内 `target/rune-cli` 按 rev 缓存的安装；
4. 项目 `Cargo.toml` pin 了 `anomalyco/rune` 时，从 cargo checkout 安装匹配 rev。

没有 pin 的项目只走 1/2/3，不会尝试安装。

## 配置

`rune.toml` 仍是唯一配置源，分三层：

| 段 | 读取者 | 内容 |
|---|---|---|
| `[bundle]` | `rune bundle` | bin/name/id/icon/formats/out_dir/min_macos 等上游字段 |
| `[android]` | `rune android build` | manifest/res/abis/out_dir 等上游字段 |
| `[rune-pkg]` | 本工具 | 项目 glue 与打包编排，上游忽略 |

`[rune-pkg]` 全部可省略，默认值如下：

| 键 | 默认 | 用途 |
|---|---|---|
| `ios_template` | `packaging/ios` | 整个目录拷进 Xcode 模板（递归） |
| `ios_min` | `16.0` | `IPHONEOS_DEPLOYMENT_TARGET` |
| `web_template` | `packaging/web/index.html` | wasm 页面模板；`./%LIB%.js` 或 `./ander.js` 会改成实际入口 |
| `web_fonts` | `packaging/web/fonts` | 存在就整份拷到 `index.html` 旁；不存在则跳过 |
| `icon_source` | `assets/icon.png` | 图标派生的 1024 PNG |
| `mac_icon` | `packaging/macos/AppIcon.icns` | `icons` 输出 |
| `win_icon` | 空 → `packaging/windows/<bin>.ico` | Windows 包与 `icons` 输出 |
| `win_manifest` | 空 → `packaging/windows/<bin>.manifest` | 存在才校验 exe 内嵌清单 |
| `android_res` | `packaging/android/res` | `icons` 的 mipmap 输出 |
| `ios_iconset` | `packaging/ios/AppIcon.appiconset` | `icons` 的 1024 输出 |
| `runtime_icon` | `assets/icon-256.png` | `icons` 的运行时图 |
| `linux_icon` | `assets/icon.svg` | `rune bundle` 的 Linux 图标覆盖 |
| `linux_category` | `Utility` | FreeDesktop 分类 |
| `verify_scenes` | `[]` | `verify` 的无头场景；空则只跑 `cargo test` |
| `verify_size` | `1120x736` | 快照尺寸 |
| `all` | `["mac","windows","android","ios"]` | `cargo pkg all` 的平台与顺序 |

## release / debug

| 平台 | release（默认） | `--debug` |
|---|---|---|
| mac / windows / linux | `rune bundle`（不带 `--debug`） | `rune bundle --debug` |
| android | `rune android build --release` | 不传 `--release`（上游没有 `--debug`） |
| ios | `cargo build --release`，产物在 `release/` | 不传 `--release`，产物在 `debug/` |
| wasm | `cargo build --release` + wasm-bindgen | 不传 `--release` |

`--release` 与 `--debug` 同时给会直接报错。工具不覆盖 Cargo profile：release 体积由应用
`Cargo.toml` 的 `[profile.release]` 决定（本仓库用 `strip=symbols`、`lto=thin`、
`codegen-units=1`、`panic=abort`）。`cargo pkg size` 展示该 profile 与 `dist/` 每个产物体积，
缺少 `strip` 时给出提示，便于把体积回归当交付检查。

## 非目标

- 不复制 `rune bundle` 的签名/公证/MSIX/AppImage 逻辑，参数原样透传。
- 不猜项目模板：iOS/Web 的资源路径必须能在 `[rune-pkg]` 改，缺目录只在对应平台报错。
- 不并行打包：cargo 的全局锁会让并行构建互相等待。
