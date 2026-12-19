# Ander

个人工具集：一个用 [Rune](https://github.com/anomalyco/rune)（原生 GPU 渲染的 Rust UI）写的跨平台小应用。
macOS / Windows / Linux / iOS / Android / Web 共用同一份界面代码。

- 首次打开分三栏：`工作台` 工具网格、按分组排列的侧边栏、单栏移动端布局；
- 工具以插件方式加入，外壳零改动（见下文）；
- 外观支持 `跟随系统` / `浅色` / `深色`，选择即时生效并持久化。

## 工具

| 工具 | 说明 |
| --- | --- |
| 房租分摊 | 珠海合租：A、B 两间按 150 元差价分摊房租与水电 |

## 添加一个工具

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
3. 在 `Tools` 里加一个 `pub todo: todo::State` 字段，并同步 `load` / `save`。

纯计算放在模块内的 `calc.rs` 里，用普通单元测试覆盖；`render` 只读状态。

## 构建

Rune 固定在 `dev` 分支的一个 rev 上（`Cargo.toml`），工具链与 Rune 一致（`rust-toolchain.toml`）。

```sh
cargo run                      # 桌面
cargo test                     # 单元测试 + 无窗口 UI 测试
cargo run -- --snap out.png --size 1120x736 --theme dark   # 无窗口截图
cargo run -- --snap out.png --scene settings               # 指定场景
cargo run -- --tree out.json                               # 导出元素树（布局自检）
```

> 截图与真机渲染都需要可用的 GPU 后端。Rune 的原生 Metal 后端要求 **macOS 13+**（iOS 16+）；
> 更老的系统会在适配器探测阶段失败，与业务代码无关。

移动端：

- Android：`cargo apk`/`cargo ndk` 构建 `libander.so`，`AndroidManifest.xml` 的 `dev.rune.lib_name` 必须是 `ander`；
- iOS：`cargo build --target aarch64-apple-ios` 产出 `libander.a`，宿主调用 `ander_create_view()` 得到 `UIView *`，用完调 `rune_ios_view_destroy`；
- Web：`cargo build --target wasm32-unknown-unknown`，`wasm_start` 会在加载时启动。

## 结构

```
src/
  app.rs        外壳：分栏布局、导航、主题、偏好持久化与启动
  settings.rs   设置页：外观（跟随系统/浅色/深色）与关于
  plugins/      工具注册表；每个工具一个自包含模块，纯计算与渲染分离
  ui.rs         与业务无关的排版、金额格式化等小工具
  icons.rs      16pt 线性图标
```

设计约定：

- 视图是状态的纯函数；派生数据（分摊金额、搜索结果）渲染时现算，不存第二份；
- 事件只改状态并 `touch(tx)`，偏好写入去抖到 `poll`，退出前也会落盘；
- 窄窗口（< 760pt）切成单栏 + 顶栏返回，桌面端是侧边栏 + 工具栏分栏。
