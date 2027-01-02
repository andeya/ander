//! 应用外壳：分栏布局、导航与快捷键。
//!
//! 设计原则：
//! - 视图是状态的纯函数；派生数据（金额结果、搜索结果）在渲染时现算，不做二次缓存；
//! - 状态与持久化在 [`crate::state`]，主题在 [`crate::theme`]，本模块只负责界面；
//! - 窄窗口（< `MOBILE_WIDTH`）切换为单栏 + 顶栏返回，桌面端为侧边栏 + 工具栏分栏。

use std::cell::Cell;

use rune::{
    App, AppSpec, Cx, El, Env, GridTrack, KeyEvent, QuitResponse, Runtime, Tx, col, el, row, text,
};
use rune_kit::shell::{Sidebar, SidebarRow, SidebarSection, SidebarToggle, SplitView, Toolbar};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit, TextInput};

use crate::icons;
use crate::plugins::{self, Group, Tool};
use crate::state::{AppState, MOBILE_WIDTH, Screen, VERSION, init, poll};
use crate::theme::{ThemeMode, kit};
use crate::toast::ToastLevel;
use crate::ui;

/// 渲染一帧；只读状态，派生数据在渲染时现算。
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
            increased_contrast: cx.system_increased_contrast(),
        });
    });
    // 搜索只在每帧过滤一次：侧边栏与首页网格共用同一份结果。
    let tools = plugins::visible(s.search.text.trim());
    let base = if width < MOBILE_WIDTH {
        // 截图没有顶栏，内容区要补回标题；屏幕上有顶栏就不重复。
        let compact = !CAPTURING.with(Cell::get);
        mobile(s, cx, &k, &tools, compact)
    } else {
        desktop(s, cx, &k, width, &tools)
    };
    // 提示挂在窗口根节点的覆盖层里：不占页面布局，滚动与切页都不影响它。
    // 即使没有提示也保留根容器，避免第一条提示出现时重挂整页、把滚动位置冲回顶部。
    let region = (!s.toasts.is_empty()).then(|| s.toasts.region(&k, cx));
    rune_kit::root(base, region)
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
        .on_press(AppState::cycle_theme)
        .build(k)
        .key("theme-toggle");

    // 桌面端内容区已有页面大标题，工具栏留品牌名，避免同一句话出现两次。
    let trailing = row().gap(2.0).child(share_button(k)).child(theme_btn);
    let toolbar = Toolbar::new().title("Ander").trailing(trailing);

    SplitView::new(ui::page_scroll(
        page(s, k, cols, tools, false).padding(ui::PAGE_PAD),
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
    mode.label()
}

/// 「截图分享」按钮：截图本身每个平台都能做（Rune 子树捕获），出口按平台选：
/// 有分享面板就交文件，没有就复制位图到剪贴板。
fn share_button(k: &Kit) -> El {
    IconButton::new(&icons::SHARE)
        .variant(IconButtonVariant::GhostMuted)
        .label("截图分享")
        .help(if crate::screenshot::share_sheet() {
            "整页截图，交给系统分享面板"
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
    /// 系统「提高对比度」也决定颜色，离屏重画必须带上。
    increased_contrast: bool,
}

thread_local! {
    static FRAME: Cell<FrameMetrics> = const {
        Cell::new(FrameMetrics {
            width: 0.0,
            height: 0.0,
            env: Env::new(true, 1.0),
            safe: [0.0; 4],
            increased_contrast: false,
        })
    };
    /// 离屏重画时置位：截图里没有顶栏，页面必须自己带标题。
    static CAPTURING: Cell<bool> = const { Cell::new(false) };
}

/// 截图期间置位，离开作用域自动还原（和别的离屏渲染互不干扰）。
struct Capturing(bool);

impl Capturing {
    fn enter() -> Self {
        Capturing(CAPTURING.with(|c| c.replace(true)))
    }
}

impl Drop for Capturing {
    fn drop(&mut self) {
        CAPTURING.with(|c| c.set(self.0));
    }
}

/// 截整页 → 系统分享面板；没有分享面板的平台 → 位图剪贴板（到需要的地方粘贴）。
///
/// 截的是 `page-body` 子树：窗口只有可见的一屏，子树有页面完整高度，滚动位置不影响结果。
/// 但**不在屏幕上那份画面上截**——屏幕那份是 GPU 保留图层与程序化滚动（软键盘把输入框
/// 顶进视野）的合成结果，`capture_subtree_with` 在部分帧会把上一帧图层与这一帧节点混在
/// 一起（Android 实测：键盘出现过一次后，截图多出上一帧的分摊结果、输入值变空、高度多
/// 211px，且同一进程内不再恢复）。所以每次按需新建一个离屏运行时，用同一尺寸 / 缩放 /
/// 安全区把同一状态重画一帧再截：结果只由状态决定，和屏幕上滚动到哪、键盘开没开无关。
fn share_shot(s: &mut AppState, tx: &mut Tx) {
    let label = screen_title(s).to_owned();
    let share_sheet = crate::screenshot::share_sheet();
    let png = match capture_page(s) {
        Ok(png) => png,
        Err(why) => {
            s.toasts.show_with(ToastLevel::Error, "截图失败", why, tx);
            return;
        }
    };
    match delivery(&label, png, share_sheet) {
        Ok(Delivery::Share(path)) => tx.share(
            share_payload(path.clone()),
            "share-shot",
            move |s, result, tx| finish_share(&path, result, s, tx),
        ),
        Ok(Delivery::Clipboard(offer)) => {
            tx.copy_formats_then(offer, |s: &mut AppState, result, tx| match result {
                Ok(()) => {
                    s.toasts.show_with(
                        ToastLevel::Success,
                        "整页截图已复制到剪贴板",
                        "到需要的地方粘贴即可。",
                        tx,
                    );
                }
                Err(err) => {
                    s.toasts
                        .show_with(ToastLevel::Error, "复制到剪贴板失败", err.to_string(), tx);
                }
            });
        }
        Err(why) => {
            let title = if share_sheet {
                "分享失败"
            } else {
                "复制到剪贴板失败"
            };
            s.toasts.show_with(ToastLevel::Error, title, why, tx);
        }
    }
}

/// 在离屏运行时里重画当前页并截成 PNG（见 [`share_shot`] 的说明）。
fn capture_page(s: &AppState) -> Result<Vec<u8>, String> {
    let frame = FRAME.with(std::cell::Cell::get);
    if frame.width <= 0.0 || frame.height <= 0.0 {
        return Err("窗口还没有量出尺寸".to_owned());
    }
    let mut rt = Runtime::new(
        s.page_snapshot(),
        view,
        (frame.width, frame.height),
        frame.env,
    );
    rt.set_safe_area(frame.safe);
    rt.set_system_increased_contrast(frame.increased_contrast);
    let _capturing = Capturing::enter();
    rt.frame(0.0);
    rt.capture_subtree_pixels(PAGE_BODY)
        .map_err(|why| format!("页面绘制失败：{why}"))?
        .to_png()
        .map_err(|e| format!("编码 PNG 失败：{e}"))
}

/// 分享面板回调只代表“用户选了服务”，服务随后才读文件，因此成功分支不能删 PNG，
/// 也不能宣称已经发出去。真正出错时把截图放进剪贴板兜底，用户仍能粘贴发送。
fn finish_share(path: &std::path::Path, result: rune::ShareResult, s: &mut AppState, tx: &mut Tx) {
    match result {
        // 选中服务 ≠ 已经送达：文件留给微信/隔空投送读，并复制一份到剪贴板，
        // 服务之后读文件失败时，用户仍能直接粘贴。
        Ok(Some(_)) => copy_after_share(path, None, s, tx),
        // 用户主动关掉面板：没有动作，文件可以删，也不报成功。
        Ok(None) => {
            let _ = std::fs::remove_file(path);
        }
        Err(err) => {
            copy_after_share(path, Some(share_error_text(err)), s, tx);
            let _ = std::fs::remove_file(path);
        }
    }
}

/// 把已经落盘的截图复制到剪贴板；只有剪贴板真的写成功才说“已复制”。
fn copy_after_share(path: &std::path::Path, why: Option<String>, s: &mut AppState, tx: &mut Tx) {
    let Some(offer) = std::fs::read(path)
        .ok()
        .and_then(crate::screenshot::clipboard_offer)
    else {
        if let Some(why) = why {
            s.toasts.show_with(ToastLevel::Error, "分享失败", why, tx);
        }
        return;
    };
    tx.copy_formats_then(offer, move |s: &mut AppState, result, tx| {
        match (result, why) {
            (Ok(()), None) => {
                s.toasts.show_with(
                    ToastLevel::Info,
                    "截图已复制",
                    "分享已交给所选应用；到需要的地方粘贴也可以。",
                    tx,
                );
            }
            (Ok(()), Some(why)) => {
                s.toasts.show_with(
                    ToastLevel::Warning,
                    "分享失败，截图已复制",
                    format!("{why}。到需要的地方粘贴即可发送。"),
                    tx,
                );
            }
            (Err(err), Some(why)) => {
                s.toasts.show_with(
                    ToastLevel::Error,
                    "分享失败",
                    format!("{why}；复制到剪贴板也失败：{err}"),
                    tx,
                );
            }
            (Err(_), None) => {}
        }
    });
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

fn mobile(
    s: &AppState,
    cx: &mut Cx<AppState>,
    k: &Kit,
    tools: &[&'static Tool],
    compact: bool,
) -> El {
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
            page(s, k, 1, tools, compact)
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
                .pl(if s.screen == Screen::Home { 6.0 } else { 0.0 })
                .key("mobile-title"),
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
                .on_press(AppState::cycle_theme)
                .build(k)
                .key("theme-toggle-mobile"),
        )
}

// ---------------------------------------------------------------- 页面内容

/// 整页截图的抓取目标：这一层是页面的完整高度，外面还有滚动容器的裁切。
const PAGE_BODY: &str = "page-body";

fn page(s: &AppState, k: &Kit, cols: usize, tools: &[&'static Tool], compact: bool) -> El {
    let wide = cols > 1;
    // 移动端顶栏已经写了页面名，内容区只留说明，别在同一屏重复两遍标题。
    let header = |icon, title, subtitle| {
        if compact {
            ui::page_caption(k, subtitle)
        } else {
            ui::page_header(k, icon, title, subtitle)
        }
    };
    // 自己铺底色：子树截图不带上层背景，透明底在聊天里就是一片黑。桌面的主卡与移动端
    // 外壳背的都是 `bg_base`，这里铺同一种颜色，页面看上去不变。
    let mut body = col()
        .key(PAGE_BODY)
        .w_full()
        .fill(k.c.bg_base)
        .gap(ui::GAP_SECTION);
    match s.screen {
        Screen::Home => {
            body = body
                .child(header(
                    &icons::HOME,
                    "工作台",
                    "把日常小事，做成顺手的工具。",
                ))
                .child(home_grid(k, cols, tools));
        }
        Screen::Tool(id) => match plugins::find(id) {
            Some(t) => {
                body = body
                    .child(header(t.icon, t.title, t.blurb))
                    .child((t.render)(s, k, wide));
            }
            None => {
                body = body.child(if compact {
                    ui::page_caption(k, "这个工具可能已经被移除。")
                } else {
                    ui::empty(k, &icons::GEAR, "工具不存在", "它可能已经被移除。")
                });
            }
        },
        Screen::Settings => body = body.child(crate::settings::page(s, k, compact)),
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
type SceneSetup = fn(&mut AppState);
const SCENES: &[(&str, SceneSetup)] = &[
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

/// Rune 自带文案（输入框右键菜单、窗口按钮、原生菜单）默认英文；应用整体是中文，
/// 启动时统一命名，别让用户在中文界面里遇到「Cut / Copy / Close」。
fn localize_labels() {
    rune::labels::set_locale("zh-CN");
    rune::set_labels(|label| {
        use rune::Label::*;
        Some(
            match label {
                Cut => "剪切",
                Copy => "复制",
                Paste => "粘贴",
                SelectAll => "全选",
                Undo => "撤销",
                Redo => "重做",
                LearnSpelling => "添加到词典",
                NoGuesses => "没有拼写建议",
                Spellcheck => "检查拼写",
                SpellcheckLanguages => "拼写检查语言",
                Menu("Edit") => "编辑",
                Menu("Window") => "窗口",
                Minimize => "最小化",
                Maximize => "最大化",
                Restore => "还原",
                Zoom => "缩放",
                Close => "关闭",
                BringAllToFront => "全部置于顶层",
                StartDictation => "开始听写",
                EmojiAndSymbols => "表情与符号",
                SpellingAndGrammar => "拼写与语法",
                CheckSpellingWhileTyping => "键入时检查拼写",
                Substitutions => "替换",
                SmartQuotes => "智能引号",
                SmartDashes => "智能破折号",
                TextReplacement => "文本替换",
                About(name) => return Some(format!("关于 {name}")),
                Services => "服务",
                Hide(name) => return Some(format!("隐藏 {name}")),
                HideOthers => "隐藏其他",
                ShowAll => "全部显示",
                Quit(name) => return Some(format!("退出 {name}")),
                OpenLink => "打开链接",
                CopyLink => "复制链接",
                SaveImageAs => "存储图像为…",
                CopyImage => "复制图像",
                CopyImageAddress => "复制图像地址",
                Clear => "清空",
                CloseTab => "关闭标签页",
                Working => "处理中",
                NeedsAttention => "需要注意",
                Unread => "未读",
                Failed => "失败",
                Saved => "已保存",
                Loading => "正在加载",
                Search(None) => "搜索",
                Search(Some(name)) => return Some(format!("搜索 {name}")),
                ZoomIn => "放大",
                ZoomOut => "缩小",
                ZoomToFit => "适应窗口",
                ContextMenu => "上下文菜单",
                MoveUp => "上移",
                MoveDown => "下移",
                PreviousMatch => "上一处",
                NextMatch => "下一处",
                NoMatches => "没有匹配项",
                MatchCount(current, total) => {
                    return Some(format!("第 {current} 项，共 {total} 项"));
                }
                ExpandFold(line) => return Some(format!("展开第 {line} 行的折叠")),
                CollapseFold(line) => return Some(format!("收起第 {line} 行的折叠")),
                TextInput => "文本输入框",
                PasswordInput => "密码输入框",
                ResizeColumn(column) => return Some(format!("调整「{column}」列宽")),
                ResizeColumnHint => "拖动，或按左右方向键调整；回车自动适应",
                Cancel => "取消",
                MoreNestedLines(n) => return Some(format!("另有 {n} 行")),
                // 语言名与按键名由系统按 `set_locale` 给中文，不要硬编码。
                _ => return None,
            }
            .to_owned(),
        )
    });
}

/// Linux 的 Wayland `app_id` / X11 `WM_CLASS`。
///
/// 必须和 `[rune-dist.linux].id`（缺省取 `[bundle] id` 去掉最后一段）及 deb 里的
/// `.desktop` 文件名一致。WSLg 1.0.71–1.0.79
/// 把 `.desktop` 文件名按 `.` 截断成最后一段（microsoft/wslg#1401），所以 WSLg 下要用
/// 最后一段，否则窗口匹配不到图标。
#[cfg(any(target_os = "linux", test))]
const LINUX_APP_ID: &str = "dev.ander";

#[cfg(any(target_os = "linux", test))]
fn linux_app_id(wslg: bool) -> &'static str {
    if wslg {
        LINUX_APP_ID.rsplit('.').next().unwrap_or(LINUX_APP_ID)
    } else {
        LINUX_APP_ID
    }
}

/// WSLg 的 Wayland 会话：WSL 环境变量和 `WAYLAND_DISPLAY` 同时存在。
#[cfg(target_os = "linux")]
fn is_wslg() -> bool {
    std::env::var_os("WSL_DISTRO_NAME").is_some() && std::env::var_os("WAYLAND_DISPLAY").is_some()
}

/// 构造应用（桌面 `run` 与 iOS `view_app` 共用同一份配置）。
pub fn app() -> App<AppState> {
    // 成功分享的临时 PNG 留给系统服务读，启动时再清掉过期残留；浏览器里没有临时目录。
    #[cfg(not(target_arch = "wasm32"))]
    crate::screenshot::sweep_old();
    localize_labels();
    // Linux 桌面按 Wayland app_id / X11 WM_CLASS 找 .desktop 与图标；不设时窗口没有类名，
    // GNOME 等桌面匹配不到应用图标。WSLg 还会给图标叠一层企鹅 overlay，见 README 的 Linux 节。
    #[cfg(target_os = "linux")]
    rune::set_app_id(linux_app_id(is_wslg()));
    // 运行时图标：Dock / 任务栏 / 窗口。打包成 .app 后以 Info.plist 的 icns 为准；
    // 无头运行也照设，只是没有窗口可显示；浏览器里不设置。
    if let Err(err) = rune::set_app_icon(include_bytes!("../assets/icon-256.png").to_vec()) {
        eprintln!("rune: 应用图标加载失败: {err}");
    }
    let app = App::new(spec(init)).on_back_gesture(back).on_quit_request(
        |s: &mut AppState, _tx: &mut Tx| {
            s.flush();
            QuitResponse::Quit
        },
    );
    // UI 线程卡顿看门狗：卡住超过 500ms 时采样 UI 线程调用栈并打到 stderr，
    // 用来定位"界面整个点不动"卡在哪一步。
    let app = app
        .stall_watchdog(std::time::Duration::from_millis(500))
        .on_stall(|report| eprintln!("rune: {}", report.details()));
    #[cfg(target_os = "macos")]
    let app = app.chrome(rune::Chrome {
        full_size_content: true,
        traffic_lights: Some((16.0, 25.0)),
        drag_regions: true,
    });
    app
}

/// 启动桌面/移动端事件循环。
pub fn run() {
    app().run();
}

#[cfg(test)]
mod tests;
