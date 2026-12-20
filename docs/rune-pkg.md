# rune-pkg（本仓库用法）

`tools/rune-pkg` 是独立的 Cargo 子命令 crate（package `cargo-rune-pkg`，二进制
`cargo-rune-pkg`）。完整的配置/产物规范见
[tools/rune-pkg/README.md](../tools/rune-pkg/README.md)；本文只记本仓库的接入方式。

## 运行

```sh
cargo install --path tools/rune-pkg     # 之后任意项目直接 cargo rune-pkg ...
cargo pkg                               # 本仓库别名：cargo run --manifest-path tools/rune-pkg/Cargo.toml --
cargo pkg mac --dmg
cargo pkg init              # 新应用：生成 rune.toml + packaging/ + 默认图标
```

`cargo rune-pkg` 由 Cargo 在 PATH 中查找 `cargo-rune-pkg` 并传入 `rune-pkg` 参数，
工具会剥掉它；仓库里的 `cargo pkg*` 别名只是开发期快捷方式，不参与安装后的调用。

`cargo rune-pkg init` 是脚手架，不是打包步骤：在 Rune 应用 crate 根生成最小
`rune.toml`、`packaging/` 和一套可替换的默认图标；已有文件默认不覆盖，`--force` 才重写。

## 本仓库配置

```toml
[bundle]
name = "Ander"
bin = "ander"
out_dir = "dist"

[rune-pkg]
all = ["mac", "windows", "android", "ios"]

[rune-pkg.icons]
source = "assets/icon-1024.png"

[rune-pkg.windows]
icon = "packaging/windows/ander.ico"
manifest = "packaging/windows/ander.manifest"

[rune-pkg.verify]
scenes = ["home", "settings", "rent"]

[rune-pkg.ios]
template = "packaging/ios"       # 默认值，可省略
min = "16.0"
```

`[bundle] out_dir` 是所有平台的产物根；实际目录固定为：

```text
dist/
  manifest.json
  mac/      Ander.app、ander-macos-x86_64.dmg、manifest.json
  windows/  ander-windows-x86_64.zip、...-setup.exe、manifest.json
  linux/    ander_0.1.0_amd64.deb、manifest.json
  android/  ander-arm64-v8a.apk、manifest.json
  ios/      Ander.xcframework、Template、Ander-ios.zip、manifest.json
  web/      index.html、ander.js、ander_bg.wasm、字体、manifest.json
```

旧版本直接写在 `dist/` 根下的产物不会被移动或删除；新构建落在平台子目录。
`cargo pkg size` 会分别列出这些目录的体积；`dist/manifest.json` 是最近一次成功平台的汇总。

## 平台脚本的边界

- `[bundle]` / `[android]` 归 Rune 官方 CLI；rune-pkg 只读取 `name`、`bin`、`out_dir`。
- 平台内文件名保持上游约定；rune-pkg 不重命名 `.app`、`.deb`、`.apk`，避免破坏签名与安装器。
- `[rune-pkg]` 的未知键会让打包在配置加载阶段失败，避免拼错后静默用默认值。
- `--dry-run` 不创建目录、不写清单。
