//! 应用外壳：分栏布局、导航、主题与偏好持久化。
//!
//! 设计原则：
//! - 视图是状态的纯函数；派生数据（金额结果、搜索结果）在渲染时现算，不做二次缓存；
//! - 事件只改状态并 `touch(tx)`，偏好写入去抖到 `poll` 里，空闲时零开销；
//! - 窄窗口（< [`MOBILE_WIDTH`]）切换为单栏 + 顶栏返回，桌面端为侧边栏 + 工具栏分栏。

use std::time::Duration;

use rune::prefs::Prefs;
use rune::{
    App, AppSpec, Color, Cx, El, GridTrack, KeyEvent, QuitResponse, TextEdit, Tx, col, el, oklch,
    row, text,
};
use rune_kit::shell::{
    PaneState, Sidebar, SidebarRow, SidebarSection, SidebarToggle, SplitView, Toolbar,
};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit, PaletteSeed, TextInput};

use crate::icons;
use crate::plugins::{self, Group, Tool, Tools};
use crate::ui;

/// 偏好文件命名空间。
pub const APP_ID: &str = "dev.ander.app";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 低于此宽度切换为移动端单栏布局。
const MOBILE_WIDTH: f32 = 760.0;
/// 侧边栏默认/可选宽度。
const SIDEBAR_WIDTH: f32 = 248.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Home,
    Tool(&'static str),
    Settings,
}

impl Screen {
    /// 持久化用的键：首页为空串。
    pub fn key(self) -> &'static str {
        match self {
            Screen::Home => "",
            Screen::Tool(id) => id,
            Screen::Settings => "settings",
        }
    }
}

fn screen_from_key(key: Option<&str>) -> Screen {
    match key {
        Some("settings") => Screen::Settings,
        Some(id) => plugins::find(id).map_or(Screen::Home, |t| Screen::Tool(t.id)),
        None => Screen::Home,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub const ALL: [ThemeMode; 3] = [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark];

    pub const fn index(self) -> usize {
        match self {
            ThemeMode::System => 0,
            ThemeMode::Light => 1,
            ThemeMode::Dark => 2,
        }
    }

    pub fn from_index(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or_default()
    }

    pub const fn key(self) -> &'static str {
        match self {
            ThemeMode::System => "system",
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
        }
    }

    pub fn from_key(key: Option<&str>) -> Self {
        match key {
            Some("light") => ThemeMode::Light,
            Some("dark") => ThemeMode::Dark,
            _ => ThemeMode::System,
        }
    }

    pub fn resolve(self, system_dark: bool) -> bool {
        match self {
            ThemeMode::System => system_dark,
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
        }
    }

    pub fn next(self) -> Self {
        Self::from_index((self.index() + 1) % Self::ALL.len())
    }
}

pub struct AppState {
    pub screen: Screen,
    pub search: TextEdit,
    pub theme: ThemeMode,
    pub tools: Tools,
    pub sidebar: PaneState,
    prefs: Prefs,
    dirty: bool,
}

impl AppState {
    /// 导航：同一目标不重复提交。
    pub fn go(&mut self, screen: Screen, tx: &mut Tx) {
        if self.screen == screen {
            return;
        }
        self.screen = screen;
        self.touch(tx);
    }

    pub fn set_theme(&mut self, mode: ThemeMode, tx: &mut Tx) {
        if self.theme == mode {
            return;
        }
        self.theme = mode;
        self.touch(tx);
    }

    pub fn cycle_theme(&mut self, tx: &mut Tx) {
        self.theme = self.theme.next();
        self.touch(tx);
    }

    /// 标记偏好已变更，并安排一次去抖写入。
    pub fn touch(&mut self, tx: &mut Tx) {
        self.dirty = true;
        tx.wake_after(Duration::from_millis(350));
    }

    fn flush(&mut self) {
        self.dirty = false;
        let _ = self.prefs.set("theme", self.theme.key());
        let _ = self.prefs.set("screen", self.screen.key());
        self.tools.save(&mut self.prefs);
    }

    /// 偏好文件位置（内存后端返回 `None`），设置页展示用。
    pub fn prefs_path(&self) -> Option<String> {
        self.prefs.path().map(|p| p.display().to_string())
    }

    /// 最近一次写入是否成功；`false` 时设置页提示「改动不会保存」。
    pub fn prefs_ok(&self) -> bool {
        self.prefs.last_save_ok()
    }
}

fn init() -> AppState {
    // 快照 / 元素树等工具化运行不读用户偏好，否则上一次的界面会污染快照。
    if is_tooling_run() {
        init_with(Prefs::memory())
    } else {
        init_with(Prefs::open(APP_ID))
    }
}

/// 命令行里出现无头工具参数时，本次运行必须可复现。
fn is_tooling_run() -> bool {
    std::env::args().skip(1).any(|arg| {
        matches!(
            arg.as_str(),
            "--snap"
                | "--tree"
                | "--tree-at"
                | "--script"
                | "--video"
                | "--trace"
                | "--frames"
                | "--every"
                | "--strip"
                | "--list-scenes"
                | "--playground"
                | "--cpu-boot"
        )
    })
}

fn init_with(prefs: Prefs) -> AppState {
    let theme = ThemeMode::from_key(prefs.get::<String>("theme").as_deref());
    let screen = screen_from_key(prefs.get::<String>("screen").as_deref());
    let tools = Tools::load(&prefs);
    AppState {
        screen,
        search: TextEdit::new(""),
        theme,
        tools,
        sidebar: PaneState::new(SIDEBAR_WIDTH).range(208.0, 320.0),
        prefs,
        dirty: false,
    }
}

fn poll(s: &mut AppState, _now: f64, _tx: &mut Tx) -> bool {
    if s.dirty {
        s.flush();
    }
    false
}

/// 主题：暖中性色打底，靛蓝作强调色；外层画布比主面板略深，形成分栏的层次。
pub fn kit(dark: bool) -> Kit {
    let seed = if dark {
        PaletteSeed {
            bg: oklch(0.175, 0.006, 265.0),
            fg: oklch(0.955, 0.004, 95.0),
            accent: oklch(0.76, 0.115, 262.0),
        }
    } else {
        PaletteSeed {
            bg: oklch(0.975, 0.004, 95.0),
            fg: oklch(0.235, 0.012, 265.0),
            accent: oklch(0.55, 0.145, 262.0),
        }
    };
    let mut k = Kit::from_palette(seed);
    let c = &mut k.c;
    let mut deep = c.page.to_oklab();
    deep[0] = (deep[0] - 0.028).max(0.0);
    c.bg_deep = Color::from_oklab(deep);
    let mut base = c.bg_base.to_oklab();
    base[0] = (base[0] + if dark { 0.03 } else { 0.014 }).min(1.0);
    c.bg_base = Color::from_oklab(base);
    k
}

pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let dark = s.theme.resolve(cx.system_dark());
    let k = kit(dark);
    let width = cx.window_width();
    if width < MOBILE_WIDTH {
        mobile(s, cx, &k)
    } else {
        desktop(s, cx, &k, width)
    }
}

// ---------------------------------------------------------------- 桌面端

fn desktop(s: &AppState, cx: &mut Cx<AppState>, k: &Kit, width: f32) -> El {
    // 工具网格的列数：主栏宽度决定一屏放几个工具。
    let cols = if width >= 1000.0 {
        3
    } else if width >= 760.0 {
        2
    } else {
        1
    };
    let theme_btn = IconButton::new(theme_icon(s.theme))
        .variant(IconButtonVariant::GhostMuted)
        .label("切换外观")
        .help(format!("切换外观：{}", theme_name(s.theme)))
        .on_press(|s: &mut AppState, tx: &mut Tx| s.cycle_theme(tx))
        .build(k)
        .key("theme-toggle");

    let toolbar = Toolbar::new().title("Ander").trailing(theme_btn);

    SplitView::new(ui::page_scroll(page(s, k, cols).padding(26.0)))
        .sidebar(&s.sidebar, |s: &mut AppState| &mut s.sidebar, sidebar(s, k))
        .toolbar(toolbar)
        .titlebar_inset(cx.titlebar_inset())
        .frame_inset(8.0)
        .toolbar_in_panel()
        .sidebar_padding(16.0, 8.0)
        .sidebar_toggle(
            SidebarToggle::new()
                .size(ControlSize::Large)
                .past_lights(16.0)
                .edge(18.0)
                .gap(4.0)
                .in_header(),
        )
        .reduced_motion(cx.is_reduced_motion())
        .build(k)
}

fn sidebar(s: &AppState, k: &Kit) -> El {
    let query = s.search.text.trim();
    let search = TextInput::new(&s.search)
        .plain()
        .width(None)
        .leading_icon(&icons::SEARCH)
        .label("搜索工具")
        .placeholder("搜索工具")
        .clear_button()
        .on_edit(|s: &mut AppState| &mut s.search)
        .build(k)
        .key("search");

    let mut bar = Sidebar::new()
        .label("工具")
        .inset(0.0)
        .header_padding(6.0, 6.0)
        .row_gap(2.0)
        .header(search)
        .footer(footer(s, k))
        .child(home_row(s, k));

    let tools = plugins::visible(query);
    for group in Group::ALL {
        let rows: Vec<El> = tools
            .iter()
            .copied()
            .filter(|t| t.group == group)
            .map(|t| tool_row(t, s, k))
            .collect();
        if !rows.is_empty() {
            bar = bar.section(SidebarSection::new(group.title()).rows(rows));
        }
    }
    if tools.is_empty() {
        bar = bar.child(ui::empty(k, "没有匹配的工具", "换个关键词试试。"));
    }
    bar.build(k)
}

fn home_row(s: &AppState, k: &Kit) -> El {
    SidebarRow::new("工作台")
        .icon(&icons::HOME)
        .height(30.0)
        .selected(s.screen == Screen::Home)
        .on_select(|s: &mut AppState, tx: &mut Tx| s.go(Screen::Home, tx))
        .build(k)
        .key("nav-home")
}

fn tool_row(t: &'static Tool, s: &AppState, k: &Kit) -> El {
    SidebarRow::new(t.title)
        .icon(t.icon)
        .height(30.0)
        .selected(s.screen == Screen::Tool(t.id))
        .on_select(move |s: &mut AppState, tx: &mut Tx| s.go(Screen::Tool(t.id), tx))
        .build(k)
        .key(format!("nav-{}", t.id))
}

fn footer(s: &AppState, k: &Kit) -> El {
    col()
        .w_full()
        .gap(6.0)
        .pt(6.0)
        .child(
            SidebarRow::new("设置")
                .icon(&icons::GEAR)
                .height(30.0)
                .selected(s.screen == Screen::Settings)
                .on_select(|s: &mut AppState, tx: &mut Tx| s.go(Screen::Settings, tx))
                .build(k)
                .key("nav-settings"),
        )
        .child(
            text(format!("Ander v{VERSION}"))
                .font(k.ty.text_xsmall)
                .color(k.c.text_faint),
        )
}

fn theme_icon(mode: ThemeMode) -> &'static rune::Icon {
    match mode {
        ThemeMode::System => &icons::AUTO,
        ThemeMode::Light => &icons::SUN,
        ThemeMode::Dark => &icons::MOON,
    }
}

fn theme_name(mode: ThemeMode) -> &'static str {
    match mode {
        ThemeMode::System => "跟随系统",
        ThemeMode::Light => "浅色",
        ThemeMode::Dark => "深色",
    }
}

// ---------------------------------------------------------------- 移动端

fn mobile(s: &AppState, cx: &mut Cx<AppState>, k: &Kit) -> El {
    let [top, right, bottom, left] = cx.safe_area();
    let keyboard = cx.keyboard_inset();
    let pad = 16.0;
    col()
        .w_full()
        .h_full()
        .fill(k.c.bg_base)
        .pt(top)
        .pb(bottom.max(keyboard))
        .child(mobile_header(s, k, left, right))
        .child(ui::page_scroll(
            page(s, k, 1)
                .padding(pad)
                .pl(left.max(pad))
                .pr(right.max(pad)),
        ))
}

fn mobile_header(s: &AppState, k: &Kit, left: f32, right: f32) -> El {
    let back = match s.screen {
        Screen::Home => None,
        Screen::Tool(_) | Screen::Settings => Some(
            IconButton::new(&icons::BACK)
                .variant(IconButtonVariant::GhostMuted)
                .label("返回")
                .help("返回工作台")
                .on_press(|s: &mut AppState, tx: &mut Tx| s.go(Screen::Home, tx))
                .build(k)
                .key("nav-back"),
        ),
    };
    let title = match s.screen {
        Screen::Home => "工作台",
        Screen::Settings => "设置",
        Screen::Tool(id) => plugins::find(id).map_or("工具", |t| t.title),
    };
    row()
        .w_full()
        .h(52.0)
        .pl(left.max(10.0))
        .pr(right.max(10.0))
        .gap(2.0)
        .center_y()
        .children(back)
        .child(
            text(title)
                .font(ui::display(k, 16.0))
                .color(k.c.text_base)
                .pl(if s.screen == Screen::Home { 6.0 } else { 0.0 }),
        )
        .child(el().grow(1.0))
        .children((s.screen != Screen::Settings).then(|| {
            IconButton::new(&icons::GEAR)
                .variant(IconButtonVariant::GhostMuted)
                .label("设置")
                .help("打开设置")
                .on_press(|s: &mut AppState, tx: &mut Tx| s.go(Screen::Settings, tx))
                .build(k)
                .key("nav-settings-mobile")
        }))
        .child(
            IconButton::new(theme_icon(s.theme))
                .variant(IconButtonVariant::GhostMuted)
                .label("切换外观")
                .help(theme_name(s.theme))
                .on_press(|s: &mut AppState, tx: &mut Tx| s.cycle_theme(tx))
                .build(k)
                .key("theme-toggle-mobile"),
        )
}

// ---------------------------------------------------------------- 页面内容

fn page(s: &AppState, k: &Kit, cols: usize) -> El {
    let wide = cols > 1;
    let mut body = col().w_full().gap(18.0);
    match s.screen {
        Screen::Home => {
            body = body
                .child(
                    col()
                        .gap(5.0)
                        .child(
                            text("工作台")
                                .font(ui::display(k, 27.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            text("把日常小事，做成顺手的工具。")
                                .font(k.ty.ui)
                                .color(k.c.text_muted),
                        ),
                )
                .child(home_grid(s, k, cols));
        }
        Screen::Tool(id) => match plugins::find(id) {
            Some(t) => {
                body = body
                    .child(ui::heading(k, t.icon, t.title, t.blurb))
                    .child((t.render)(s, k, wide));
            }
            None => body = body.child(ui::empty(k, "工具不存在", "它可能已经被移除。")),
        },
        Screen::Settings => body = body.child(crate::settings::page(s, k)),
    }
    body
}

fn home_grid(s: &AppState, k: &Kit, cols: usize) -> El {
    let tools = plugins::visible(s.search.text.trim());
    if tools.is_empty() {
        return ui::empty(k, "没有匹配的工具", "换个关键词试试。");
    }
    let tracks = vec![GridTrack::new(220.0, 1.0); cols];
    col()
        .w_full()
        .grid_columns(&tracks)
        .gap(14.0)
        .children(tools.into_iter().map(|t| tool_card(t, k)))
}

fn tool_card(t: &'static Tool, k: &Kit) -> El {
    el().key(format!("tool-{}", t.id))
        .w_full()
        .min_w(0.0)
        .padding(16.0)
        .radius(k.radius.lg)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_weak)
        .hover_fill(k.c.surface_hover)
        .press_fill(k.c.pressed)
        .press_scale(0.985)
        .on_press(move |s: &mut AppState, tx: &mut Tx| s.go(Screen::Tool(t.id), tx))
        .child(
            col()
                .w_full()
                .min_w(0.0)
                .gap(10.0)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .child(ui::icon_badge(k, t.icon, 34.0))
                        .child(el().grow(1.0))
                        .child(
                            rune::icon(&icons::CHEVRON, k.text_size(13.0)).color(k.c.icon_faint),
                        ),
                )
                .child(
                    text(t.title)
                        .font(ui::display(k, 15.5))
                        .color(k.c.text_base),
                )
                .child(
                    text(t.blurb)
                        .font(k.ty.text_small)
                        .color(k.c.text_muted)
                        .wrap(),
                ),
        )
}

// ---------------------------------------------------------------- 启动

/// 快照场景：`cargo run -- --snap out.png --scene settings`。
const SCENES: &[(&str, fn(&mut AppState))] = &[
    ("home", |s| s.screen = Screen::Home),
    ("rent", |s| s.screen = Screen::Tool("rent")),
    ("settings", |s| s.screen = Screen::Settings),
];

/// 全局快捷键：⌘/Ctrl `,` 打开设置。
fn shortcut(ev: &KeyEvent) -> Option<Screen> {
    ev.is_command(',').then_some(Screen::Settings)
}

fn on_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match shortcut(ev) {
        Some(screen) => {
            s.go(screen, tx);
            true
        }
        None => false,
    }
}

/// 应用配置；`init` 由调用方给，测试用内存偏好替换掉真实偏好。
fn spec(init: fn() -> AppState) -> AppSpec<AppState> {
    AppSpec {
        scenes: SCENES,
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::new("Ander", (1120.0, 736.0), init, view)
    }
}

/// 系统返回手势（Android 返回键/侧滑、iOS 边缘侧滑）：不在工作台时回工作台。
/// 在工作台上返回 `false`，把手势交还系统（Android 退到后台）。
fn back(s: &mut AppState, ev: rune::BackGestureEvent, tx: &mut Tx) -> bool {
    if s.screen == Screen::Home {
        return false;
    }
    if matches!(ev, rune::BackGestureEvent::Committed) {
        s.go(Screen::Home, tx);
    }
    true
}

/// 构造应用（桌面 `run` 与 iOS `view_app` 共用同一份配置）。
pub fn app() -> App<AppState> {
    // 运行时图标：Dock / 任务栏 / 窗口。打包成 .app 后以 Info.plist 的 icns 为准，无头运行不设置。
    if let Err(err) = rune::set_app_icon(include_bytes!("../assets/icon-256.png").to_vec()) {
        eprintln!("rune: 应用图标加载失败: {err}");
    }
    let app = App::new(spec(init)).on_back_gesture(back).on_quit_request(
        |s: &mut AppState, _tx: &mut Tx| {
            s.flush();
            QuitResponse::Quit
        },
    );
    #[cfg(target_os = "macos")]
    let app = app.chrome(rune::Chrome {
        full_size_content: true,
        traffic_lights: Some((16.0, 25.0)),
        drag_regions: true,
    });
    app
}

pub fn run() {
    app().run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::rune_json::Value;

    /// 深度优先遍历无障碍树。
    fn walk<'a>(node: &'a Value, f: &mut impl FnMut(&'a Value)) {
        f(node);
        if let Some(children) = node.get("children").and_then(|c| c.as_array()) {
            for child in children {
                walk(child, f);
            }
        }
    }

    /// 无障碍树里是否有节点文本包含 `needle`。
    fn a11y_says(rt: &rune::Runtime<AppState>, needle: &str) -> bool {
        let json = rt.accessibility_json();
        let mut hit = false;
        walk(&json, &mut |node| {
            if let Some(name) = node.get("name").and_then(|n| n.as_str()) {
                hit |= name.contains(needle);
            }
        });
        hit
    }

    /// `[x, y, w, h]`；滚动容器之类没有布局盒的节点返回 `None`。
    fn rect(node: &Value) -> Option<(f32, f32, f32, f32)> {
        let b = node.get("bounds")?.as_array()?;
        Some((
            b.first()?.as_f64()? as f32,
            b.get(1)?.as_f64()? as f32,
            b.get(2)?.as_f64()? as f32,
            b.get(3)?.as_f64()? as f32,
        ))
    }

    #[test]
    fn command_comma_opens_settings() {
        use rune::{Key, Mods};

        let comma = KeyEvent {
            key: Key::Command(','),
            mods: Mods::default(),
        };
        assert_eq!(shortcut(&comma), Some(Screen::Settings));
        let other = KeyEvent {
            key: Key::Command('k'),
            mods: Mods::default(),
        };
        assert_eq!(shortcut(&other), None);
    }

    #[test]
    fn theme_mode_roundtrips_through_keys() {
        for mode in ThemeMode::ALL {
            assert_eq!(ThemeMode::from_key(Some(mode.key())), mode);
            assert_eq!(ThemeMode::from_index(mode.index()), mode);
        }
        assert_eq!(ThemeMode::from_key(None), ThemeMode::System);
        assert_eq!(ThemeMode::System.next(), ThemeMode::Light);
        assert_eq!(ThemeMode::Dark.next(), ThemeMode::System);
    }

    #[test]
    fn prefs_roundtrip_restores_screen_theme_and_inputs() {
        let path = std::env::temp_dir().join(format!("ander-prefs-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut state = init_with(Prefs::at(path.clone()));
        state.screen = Screen::Tool("rent");
        state.theme = ThemeMode::Dark;
        state.tools.rent.total = TextEdit::new("4000");
        state.flush();

        let restored = init_with(Prefs::at(path.clone()));
        assert_eq!(restored.screen, Screen::Tool("rent"));
        assert_eq!(restored.theme, ThemeMode::Dark);
        assert_eq!(restored.tools.rent.total.text, "4000");
        assert_eq!(restored.tools.rent.base.text, "2500");

        // 设置页与「跟随系统」同样能往返，未知 id 回退到工作台。
        let mut state = restored;
        state.screen = Screen::Settings;
        state.theme = ThemeMode::System;
        state.flush();
        let restored = init_with(Prefs::at(path.clone()));
        assert_eq!(restored.screen, Screen::Settings);
        assert_eq!(restored.theme, ThemeMode::System);
        assert_eq!(screen_from_key(Some("no-such-tool")), Screen::Home);
    }

    #[test]
    fn desktop_shell_renders_both_screens() {
        use rune::{Env, Runtime};

        let mut rt = Runtime::new(
            init_with(Prefs::memory()),
            view,
            (1120.0, 736.0),
            Env::new(false, 1.0),
        );
        rt.frame(0.0);
        assert!(rt.find("nav-home").is_some(), "sidebar home row");
        assert!(rt.find("tool-rent").is_some(), "home tool card");
        assert!(rt.find("nav-settings").is_some(), "sidebar settings row");

        rt.update(|s, _| s.screen = Screen::Tool("rent"));
        rt.frame(0.0);
        assert!(rt.find("rent-base").is_some());
        assert!(rt.find("rent-total").is_some());
        assert!(rt.find("rent-a").is_some());
        assert!(rt.find("rent-b").is_some());

        rt.update(|s, _| s.screen = Screen::Settings);
        rt.frame(0.0);
        assert!(rt.find("settings-theme").is_some(), "appearance control");
        assert!(
            rt.find("nav-settings").is_some(),
            "settings row stays selected"
        );
    }

    /// 首页卡片内的内容不得超出卡片自身宽度（曾因内层列没有宽度约束而溢出）。
    #[test]
    fn home_card_content_stays_inside_the_card() {
        use rune::{Env, Runtime};

        for width in [1120.0_f32, 760.0, 390.0] {
            let mut rt = Runtime::new(
                init_with(Prefs::memory()),
                view,
                (width, 736.0),
                Env::new(false, 1.0),
            );
            rt.frame(0.0);
            let json = rt.accessibility_json();

            // 卡片是 key 为 tool-rent 的按钮节点；它的后代都必须落在卡片左右边界内。
            let mut card = None;
            walk(&json, &mut |node| {
                if card.is_none() && node.get("key").and_then(|k| k.as_str()) == Some("tool-rent") {
                    card = Some(node.clone());
                }
            });
            let card = card.unwrap_or_else(|| panic!("no card node at width {width}"));
            let (left, _, width_of_card, _) = rect(&card).unwrap();
            let right = left + width_of_card;
            let mut checked = 0;
            walk(&card, &mut |node| {
                let Some((x, _, w, _)) = rect(node) else {
                    return;
                };
                checked += 1;
                assert!(
                    x >= left - 0.5 && x + w <= right + 0.5,
                    "child [{x}, {}] escapes card [{left}, {right}] at width {width}",
                    x + w
                );
            });
            assert!(checked > 1, "card subtree carries bounds at width {width}");
        }
    }

    /// 无障碍树里的每个节点都应落在父节点盒子里：溢出、越界裁剪会在这里先暴露。
    #[test]
    fn accessibility_bounds_nest() {
        use rune::{Env, Runtime};

        let cases: [(&str, fn(&mut AppState)); 5] = [
            ("home", |s| s.screen = Screen::Home),
            ("settings", |s| s.screen = Screen::Settings),
            ("rent", |s| s.screen = Screen::Tool("rent")),
            ("home:no-search-match", |s| {
                s.screen = Screen::Home;
                s.search = TextEdit::new("zzz");
            }),
            ("missing-tool", |s| s.screen = Screen::Tool("missing")),
        ];
        for width in [1120.0_f32, 390.0] {
            for (case, setup) in cases {
                let mut state = init_with(Prefs::memory());
                setup(&mut state);
                let mut rt = Runtime::new(state, view, (width, 736.0), Env::new(false, 1.0));
                rt.frame(0.0);
                let json = rt.accessibility_json();
                let mut checked = 0;
                walk(&json, &mut |node| {
                    let Some((px, py, pw, ph)) = rect(node) else {
                        return;
                    };
                    // 滚动容器里的内容本来就比视口高：只校验横向不越界。
                    let scrolls = node.get("role").and_then(|r| r.as_str()) == Some("scroll-view");
                    let Some(children) = node.get("children").and_then(|c| c.as_array()) else {
                        return;
                    };
                    for child in children {
                        let Some((x, y, w, h)) = rect(child) else {
                            continue;
                        };
                        if w <= 0.0 || h <= 0.0 {
                            continue;
                        }
                        checked += 1;
                        let label = child.get("key").and_then(|k| k.as_str()).unwrap_or("?");
                        assert!(
                            x >= px - 0.6
                                && x + w <= px + pw + 0.6
                                && (scrolls || (y >= py - 0.6 && y + h <= py + ph + 0.6)),
                            "{label} [{x},{y},{w},{h}] escapes [{px},{py},{pw},{ph}] on {case} at {width}"
                        );
                    }
                });
                assert!(checked > 3, "a11y tree carries boxes on {case}");
            }
        }
    }

    /// 偏好写不进去时（目录只读、沙箱受限）设置页必须说出来，而不是静默丢改动。
    #[test]
    fn unwritable_prefs_are_reported_in_settings() {
        use rune::{Env, Runtime};

        let mut state = init_with(Prefs::at("/dev/null/ander/prefs.json"));
        state.screen = Screen::Settings;
        state.flush();
        assert!(!state.prefs_ok(), "写入必然失败");

        let mut rt = Runtime::new(state, view, (1120.0, 736.0), Env::new(false, 1.0));
        rt.frame(0.0);
        assert!(a11y_says(&rt, "偏好没有写入"), "设置页应提示偏好没有写入");

        // 内存偏好正常时不应出现这条提示。
        let mut ok_state = init_with(Prefs::memory());
        ok_state.screen = Screen::Settings;
        let mut rt = Runtime::new(ok_state, view, (1120.0, 736.0), Env::new(false, 1.0));
        rt.frame(0.0);
        assert!(!a11y_says(&rt, "偏好没有写入"), "内存后端不该报警");
    }

    /// 返回手势：工具页/设置页回工作台，工作台上交还系统。
    #[test]
    fn back_gesture_returns_home_then_falls_through() {
        use rune::{BackGestureEvent, BackSwipeEdge, Env};

        let app = App::new(spec(|| init_with(Prefs::memory()))).on_back_gesture(back);
        let mut rt = app.headless_runtime((390.0, 844.0), Env::default());
        rt.frame(0.0);

        rt.update(|s, _| s.screen = Screen::Tool("rent"));
        rt.frame(0.0);
        assert!(
            rt.back_gesture(BackGestureEvent::Started {
                touch_y: 220.0,
                edge: BackSwipeEdge::Left,
            }),
            "手势在工具页被应用接管"
        );
        rt.back_gesture(BackGestureEvent::Committed);
        rt.frame(0.0);
        assert_eq!(rt.state.screen, Screen::Home);

        assert!(
            !rt.back_gesture(BackGestureEvent::Committed),
            "工作台上不拦截，交还系统"
        );
    }

    #[test]
    fn rent_invalid_total_shows_placeholder_instead_of_zero() {
        use rune::{Env, Runtime};

        let mut state = init_with(Prefs::memory());
        state.screen = Screen::Tool("rent");
        state.tools.rent.total = TextEdit::new("1000");
        let mut rt = Runtime::new(state, view, (1120.0, 736.0), Env::new(false, 1.0));
        rt.frame(0.0);
        let a11y = rt.accessibility_json().to_string();
        assert!(a11y.contains("—"), "invalid amounts render a placeholder");
        assert!(
            !a11y.contains("¥0.00"),
            "no zero amount is shown as a result"
        );
    }

    #[test]
    fn mobile_shell_shows_header_back_button() {
        use rune::{Env, Runtime};

        let mut state = init_with(Prefs::memory());
        state.screen = Screen::Tool("rent");
        let mut rt = Runtime::new(state, view, (390.0, 780.0), Env::new(true, 2.0));
        rt.set_safe_area([59.0, 0.0, 34.0, 0.0]);
        rt.frame(0.0);
        assert!(rt.find("nav-back").is_some());
        assert!(rt.find("rent-total").is_some());
    }
}
