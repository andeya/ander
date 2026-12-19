//! 应用外壳：分栏布局、导航与快捷键。
//!
//! 设计原则：
//! - 视图是状态的纯函数；派生数据（金额结果、搜索结果）在渲染时现算，不做二次缓存；
//! - 状态与持久化在 [`crate::state`]，主题在 [`crate::theme`]，本模块只负责界面；
//! - 窄窗口（< [`crate::state::MOBILE_WIDTH`]）切换为单栏 + 顶栏返回，桌面端为侧边栏 + 工具栏分栏。

use std::cell::Cell;

use rune::{
    App, AppSpec, Cx, El, Env, GridTrack, KeyEvent, QuitResponse, Runtime, TextEdit, Tx, col, el,
    row, text,
};
use rune_kit::shell::{Sidebar, SidebarRow, SidebarSection, SidebarToggle, SplitView, Toolbar};
use rune_kit::{Callout, ControlSize, IconButton, IconButtonVariant, Kit, TextInput};

use crate::icons;
use crate::plugins::{self, Group, Tool};
use crate::state::{AppState, MOBILE_WIDTH, Screen, ShareStatus, VERSION, init, poll};
use crate::theme::{ThemeMode, kit};
use crate::ui;

pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let dark = s.theme.resolve(cx.system_dark());
    let k = kit(dark, cx.system_increased_contrast());
    let width = cx.window_width();
    FRAME.with(|f| {
        f.set(FrameMetrics {
            width,
            height: cx.window_height(),
            env: cx.env(),
            safe: cx.safe_area(),
        })
    });
    // 搜索只在每帧过滤一次：侧边栏与首页网格共用同一份结果。
    let tools = plugins::visible(s.search.text.trim());
    if width < MOBILE_WIDTH {
        mobile(s, cx, &k, &tools)
    } else {
        desktop(s, cx, &k, width, &tools)
    }
}

// ---------------------------------------------------------------- 桌面端

fn desktop(
    s: &AppState,
    cx: &mut Cx<AppState>,
    k: &Kit,
    width: f32,
    tools: &[&'static Tool],
) -> El {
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

    // 桌面端内容区已有页面大标题，工具栏留品牌名，避免同一句话出现两次。
    let trailing = row().gap(2.0).child(share_button(k)).child(theme_btn);
    let toolbar = Toolbar::new().title("Ander").trailing(trailing);

    SplitView::new(ui::page_scroll(
        page(s, k, cols, tools).padding(ui::PAGE_PAD),
    ))
    .sidebar(
        &s.sidebar,
        |s: &mut AppState| &mut s.sidebar,
        sidebar(s, k, tools),
    )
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

fn sidebar(s: &AppState, k: &Kit, tools: &[&'static Tool]) -> El {
    // `clear_button()` 只负责画那个 ×：清空必须自己在 `on_action` 里做，
    // 而且清空后按钮就该消失，否则空输入框旁边留着一个按不出东西的 ×。
    let mut search = TextInput::new(&s.search)
        .plain()
        .width(None)
        .leading_icon(&icons::SEARCH)
        .label("搜索工具")
        .placeholder("搜索工具")
        .on_edit(|s: &mut AppState| &mut s.search)
        .on_action(|s: &mut AppState, tx: &mut Tx| {
            if s.search.text.is_empty() {
                return;
            }
            s.search.replace_text("");
            s.touch(tx);
        });
    if !s.search.text.is_empty() {
        search = search.clear_button();
    }
    let search = search.build(k).key("search");

    let mut bar = Sidebar::new()
        .label("工具")
        .inset(0.0)
        .header_padding(6.0, 6.0)
        .row_gap(2.0)
        .header(search)
        .footer(footer(s, k))
        .child(home_row(s, k));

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
        bar = bar.child(ui::empty(
            k,
            &icons::SEARCH,
            "没有匹配的工具",
            "换个关键词试试。",
        ));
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
                .color(k.c.text_faint)
                .pl(8.0),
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

/// 「截图分享」按钮：截图本身每个平台都能做（Rune 子树捕获），出口按平台选：
/// 有分享面板就交文件，没有就复制位图到剪贴板。
fn share_button(k: &Kit) -> El {
    IconButton::new(&icons::SHARE)
        .variant(IconButtonVariant::GhostMuted)
        .label("截图分享")
        .help(if crate::screenshot::share_sheet() {
            "整页截图，分享到微信等应用"
        } else {
            "整页截图，复制到剪贴板"
        })
        .on_press(|s: &mut AppState, tx: &mut Tx| share_shot(s, tx))
        .build(k)
        .key("share-shot")
}

/// 上一帧的窗口度量：离屏重画要和屏幕用同一套尺寸、缩放、安全区。
#[derive(Clone, Copy)]
struct FrameMetrics {
    width: f32,
    height: f32,
    env: Env,
    safe: [f32; 4],
}

thread_local! {
    static FRAME: Cell<FrameMetrics> = const { Cell::new(FrameMetrics { width: 0.0, height: 0.0, env: Env::new(true, 1.0), safe: [0.0; 4] }) };
}

/// 截整页 → 系统分享面板；没有分享面板的平台 → 位图剪贴板（粘贴进聊天窗口）。
///
/// 截的是 `page-body` 子树：窗口只有可见的一屏，子树有页面完整高度，滚动位置不影响结果。
/// 但**不在屏幕上那份画面上截**——屏幕那份是 GPU 保留图层与程序化滚动（软键盘把输入框
/// 顶进视野）的合成结果，`capture_subtree_with` 在部分帧会把上一帧图层与这一帧节点混在
/// 一起（Android 实测：键盘出现过一次后，截图多出上一帧的分摊结果、输入值变空、高度多
/// 211px，且同一进程内不再恢复）。所以每次按需新建一个离屏运行时，用同一尺寸 / 缩放 /
/// 安全区把同一状态重画一帧再截：结果只由状态决定，和屏幕上滚动到哪、键盘开没开无关。
fn share_shot(s: &mut AppState, tx: &mut Tx) {
    s.share = ShareStatus::Idle;
    let label = screen_title(s).to_owned();
    let share_sheet = crate::screenshot::share_sheet();
    let png = match capture_page(s) {
        Ok(png) => png,
        Err(why) => return s.share = ShareStatus::Failed(why),
    };
    match delivery(&label, png, share_sheet) {
        Ok(Delivery::Share(path)) => tx.share(
            share_payload(path),
            "share-shot",
            |s: &mut AppState, result, _| {
                s.share = match result {
                    Ok(_) => ShareStatus::Idle,
                    Err(err) => ShareStatus::Failed(share_error_text(err)),
                };
            },
        ),
        Ok(Delivery::Clipboard(offer)) => {
            tx.copy_formats_then(offer, |s: &mut AppState, result, _| {
                s.share = match result {
                    Ok(()) => ShareStatus::Copied,
                    Err(err) => ShareStatus::Failed(format!("复制到剪贴板失败：{err}")),
                };
            })
        }
        Err(why) => s.share = ShareStatus::Failed(why),
    }
}

/// 在离屏运行时里重画当前页并截成 PNG（见 [`share_shot`] 的说明）。
fn capture_page(s: &AppState) -> Result<Vec<u8>, String> {
    let frame = FRAME.with(|f| f.get());
    if frame.width <= 0.0 || frame.height <= 0.0 {
        return Err("截图失败：窗口还没有量出尺寸".to_owned());
    }
    let mut state = crate::state::init_with(rune::prefs::Prefs::memory());
    state.screen = s.screen;
    state.search = TextEdit::new(s.search.text.clone());
    state.theme = s.theme;
    state.sidebar = s.sidebar;
    state.tools.rent = plugins::rent::State {
        base: TextEdit::new(s.tools.rent.base.text.clone()),
        total: TextEdit::new(s.tools.rent.total.text.clone()),
    };
    let mut rt = Runtime::new(state, view, (frame.width, frame.height), frame.env);
    rt.set_safe_area(frame.safe);
    rt.frame(0.0);
    rt.capture_subtree_pixels(PAGE_BODY)
        .map_err(|why| format!("截图失败：{why}"))?
        .to_png()
        .map_err(|e| format!("编码 PNG 失败：{e}"))
}

/// 一张整页 PNG 的去向：有分享面板就落盘交出去，没有就做成剪贴板位图。
enum Delivery {
    Share(std::path::PathBuf),
    Clipboard(rune::ClipboardOffer),
}

fn delivery(label: &str, png: Vec<u8>, share_sheet: bool) -> Result<Delivery, String> {
    if share_sheet {
        crate::screenshot::save(label, &png).map(Delivery::Share)
    } else {
        crate::screenshot::clipboard_offer(png)
            .map(Delivery::Clipboard)
            .ok_or_else(|| "截图太大，复制不到剪贴板".to_owned())
    }
}

/// 分享的内容：只有那张 PNG。
///
/// 不能顺手塞一句摘要：`Share` 的文字在 macOS 上变成一个 `NSString` 条目，
/// `NSSharingServicePicker` 只列出能处理**全部**条目的服务——微信的扩展只收图片，
/// 混进文字后它整条消失；QQ 能收两种，于是只发那段文字、把截图丢掉。
fn share_payload(png: std::path::PathBuf) -> rune::Share {
    rune::Share::new().file(png)
}

fn share_error_text(err: rune::ShareError) -> String {
    match err {
        rune::ShareError::Empty => "没有可分享的内容".to_owned(),
        rune::ShareError::Busy => "分享面板已经打开了".to_owned(),
        rune::ShareError::Unsupported(_) => "这个平台没有系统分享面板".to_owned(),
        rune::ShareError::Failed(why) => format!("系统拒绝了这次分享：{why}"),
    }
}

/// 当前页面的名字：桌面工具栏标题与移动端顶栏共用一份定义。
fn screen_title(s: &AppState) -> &'static str {
    match s.screen {
        Screen::Home => "工作台",
        Screen::Settings => "设置",
        Screen::Tool(id) => plugins::find(id).map_or("工具", |t| t.title),
    }
}

// ---------------------------------------------------------------- 移动端

fn mobile(s: &AppState, cx: &mut Cx<AppState>, k: &Kit, tools: &[&'static Tool]) -> El {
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
            page(s, k, 1, tools)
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
    row()
        .w_full()
        .h(52.0)
        .pl(left.max(10.0))
        .pr(right.max(10.0))
        .gap(2.0)
        .center_y()
        .children(back)
        .child(
            text(screen_title(s))
                .font(ui::display(k, 16.0))
                .color(k.c.text_base)
                .pl(if s.screen == Screen::Home { 6.0 } else { 0.0 }),
        )
        .child(el().grow(1.0))
        .child(share_button(k))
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

/// 整页截图的抓取目标：这一层是页面的完整高度，外面还有滚动容器的裁切。
const PAGE_BODY: &str = "page-body";

fn page(s: &AppState, k: &Kit, cols: usize, tools: &[&'static Tool]) -> El {
    let wide = cols > 1;
    // 自己铺底色：子树截图不带上层背景，透明底在聊天里就是一片黑。桌面的主卡与移动端
    // 外壳背的都是 `bg_base`，这里铺同一种颜色，页面看上去不变。
    let mut body = col()
        .key(PAGE_BODY)
        .w_full()
        .fill(k.c.bg_base)
        .gap(ui::GAP_SECTION);
    body = match &s.share {
        ShareStatus::Idle => body,
        ShareStatus::Copied => body.child(
            Callout::success()
                .title("整页截图已复制到剪贴板")
                .description("在聊天窗口里粘贴即可发送。")
                .build(k),
        ),
        ShareStatus::Failed(why) => body.child(
            Callout::danger()
                .title("截图分享失败")
                .description(why)
                .build(k),
        ),
    };
    match s.screen {
        Screen::Home => {
            body = body
                .child(ui::page_header(
                    k,
                    &icons::HOME,
                    "工作台",
                    "把日常小事，做成顺手的工具。",
                ))
                .child(home_grid(k, cols, tools));
        }
        Screen::Tool(id) => match plugins::find(id) {
            Some(t) => {
                body = body
                    .child(ui::page_header(k, t.icon, t.title, t.blurb))
                    .child((t.render)(s, k, wide));
            }
            None => {
                body = body.child(ui::empty(
                    k,
                    &icons::GEAR,
                    "工具不存在",
                    "它可能已经被移除。",
                ))
            }
        },
        Screen::Settings => body = body.child(crate::settings::page(s, k)),
    }
    body
}

fn home_grid(k: &Kit, cols: usize, tools: &[&'static Tool]) -> El {
    if tools.is_empty() {
        return ui::empty(k, &icons::SEARCH, "没有匹配的工具", "换个关键词试试。");
    }
    let tracks = vec![GridTrack::new(220.0, 1.0); cols];
    col()
        .w_full()
        .grid_columns(&tracks)
        .gap(ui::GAP_GRID)
        .children(tools.iter().copied().map(|t| tool_card(t, k)))
}

fn tool_card(t: &'static Tool, k: &Kit) -> El {
    el().key(format!("tool-{}", t.id))
        .w_full()
        .min_w(0.0)
        .padding(ui::CARD_PAD)
        .radius(k.radius.lg)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_weak)
        .hover_fill(k.c.surface_hover)
        .hover_border(k.c.border_muted)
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
mod tests;
