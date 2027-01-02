//! 应用状态：当前页面、搜索框、主题偏好与持久化。
//!
//! 这里是唯一的可变状态（[`AppState`]）：视图从它派生，事件只改它并调用
//! [`AppState::touch`]，偏好写入去抖到 `poll` 里，空闲时零开销。

use std::time::Duration;

use rune::prefs::Prefs;
use rune::{TextEdit, Tx};
use rune_kit::shell::PaneState;

use crate::plugins::{self, Tools};
use crate::theme::ThemeMode;
use crate::toast::{ToastTimeout, Toasts};

/// 偏好文件命名空间。
pub const APP_ID: &str = "dev.ander.app";
/// 展示在设置页的 crate 版本。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 低于此宽度切换为移动端单栏布局。
pub(crate) const MOBILE_WIDTH: f32 = 760.0;
/// 侧边栏默认/可选宽度。
const SIDEBAR_WIDTH: f32 = 248.0;

/// 当前页面：工作台、某个工具，或设置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    /// 工作台。
    Home,
    /// 某个工具页，参数是 [`crate::plugins::Tool::id`]。
    Tool(&'static str),
    /// 设置页。
    Settings,
}

impl Screen {
    /// 持久化用的键：首页为空串。
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Screen::Home => "",
            Screen::Tool(id) => id,
            Screen::Settings => "settings",
        }
    }
}

pub(crate) fn screen_from_key(key: Option<&str>) -> Screen {
    match key {
        Some("settings") => Screen::Settings,
        Some(id) => plugins::find(id).map_or(Screen::Home, |t| Screen::Tool(t.id)),
        None => Screen::Home,
    }
}

/// 应用唯一的可变状态；视图只读它，事件只改它并通过 [`AppState::touch`] 安排持久化。
pub struct AppState {
    /// 当前页面。
    pub screen: Screen,
    /// 侧边栏搜索框。
    pub search: TextEdit,
    /// 外观偏好。
    pub theme: ThemeMode,
    /// 各工具的输入状态。
    pub tools: Tools,
    /// 桌面端侧边栏宽度与折叠状态。
    pub sidebar: PaneState,
    /// 右下角的轻提示队列，按设置的停留时间自动消失（默认三秒）。
    pub toasts: Toasts,
    prefs: Prefs,
    /// 启动时解析出的偏好文件路径；离屏快照也保留它。
    prefs_path: Option<String>,
    /// 偏好是否真的能写入；离屏快照复制这个结论，设置页截图才和屏幕一致。
    prefs_ok: bool,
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

    /// 切换外观；相同值不重复提交。
    pub fn set_theme(&mut self, mode: ThemeMode, tx: &mut Tx) {
        if self.theme == mode {
            return;
        }
        self.theme = mode;
        self.touch(tx);
    }

    /// 按固定顺序切到下一个外观。
    pub fn cycle_theme(&mut self, tx: &mut Tx) {
        self.theme = self.theme.next();
        self.touch(tx);
    }

    /// 改提示停留时间：写入偏好，并让已显示的提示按新时长重新计时。
    pub fn set_toast_timeout(&mut self, timeout: ToastTimeout, tx: &mut Tx) {
        if self.toasts.timeout() == timeout {
            return;
        }
        self.toasts.set_timeout(timeout, tx);
        self.touch(tx);
    }

    /// 离屏截图用的状态副本：只保留决定画面的状态，偏好写回与提示队列不参与。
    ///
    /// 页面新增影响画面的字段时在这里补一行；工具状态靠 `Clone` 整体复制，外壳不需要
    /// 知道每个工具内部有哪些输入框。
    pub(crate) fn page_snapshot(&self) -> AppState {
        let mut copy = init_with(Prefs::memory());
        copy.screen = self.screen;
        copy.search = self.search.clone();
        copy.theme = self.theme;
        copy.tools = self.tools.clone();
        copy.sidebar = self.sidebar;
        copy.prefs_path = self.prefs_path.clone();
        copy.prefs_ok = self.prefs_ok;
        copy
    }

    /// 标记偏好已变更，并安排一次去抖写入。
    pub fn touch(&mut self, tx: &mut Tx) {
        self.dirty = true;
        tx.wake_after(Duration::from_millis(350));
    }

    pub(crate) fn flush(&mut self) {
        self.dirty = false;
        let _ = self.prefs.set("theme", self.theme.key());
        let _ = self.prefs.set("screen", self.screen.key());
        let _ = self
            .prefs
            .set("toasts.timeout", self.toasts.timeout().key());
        self.tools.save(&mut self.prefs);
        self.prefs_ok = self.prefs.last_save_ok();
    }

    /// 偏好文件位置（内存后端返回 `None`），设置页展示用。
    #[must_use]
    pub fn prefs_path(&self) -> Option<String> {
        self.prefs_path.clone()
    }

    /// 最近一次写入是否成功；`false` 时设置页提示「改动不会保存」。
    #[must_use]
    pub fn prefs_ok(&self) -> bool {
        self.prefs_ok
    }
}

pub(crate) fn init() -> AppState {
    // 快照 / 元素树等工具化运行不读用户偏好，否则上一次的界面会污染快照。
    let tooling = is_tooling_run();
    let prefs = if tooling {
        Prefs::memory()
    } else {
        Prefs::open(APP_ID)
    };
    let persistent = prefs.is_persistent();
    let mut state = init_with(prefs);
    // 真实启动却落到内存后端（找不到配置目录 / 存储被禁用）：改动退出即丢，必须提示。
    if !tooling && !persistent {
        state.prefs_ok = false;
    }
    state
}

/// 所有无头/自动化工具参数：出现任意一个，本次运行就必须可复现（内存偏好）。
///
/// 漏一个的后果是工具运行读写真实用户设置：`cargo rune-dist headless` 或
/// `verify` 传下来的 `--theme`/`--settle`/`--inspect-socket` 都必须在这里。
const TOOLING_FLAGS: &[&str] = &[
    "--snap",
    "--snap-on-patch",
    "--tree",
    "--tree-at",
    "--html",
    "--html-widths",
    "--html-template",
    "--script",
    "--window-script",
    "--video",
    "--video-fps",
    "--codec",
    "--prores",
    "--crf",
    "--bitrate",
    "--duration",
    "--frames",
    "--start",
    "--fps",
    "--shutter",
    "--strip",
    "--crop",
    "--every",
    "--cols",
    "--trace",
    "--trace-all",
    "--native",
    "--realtime",
    "--first-pixels",
    "--list-scenes",
    "--list-stories",
    "--list-windows",
    "--plan",
    "--stage-only",
    "--seekable",
    "--settle",
    "--until-idle",
    "--max-duration",
    "--at",
    "--stage",
    "--size",
    "--scale",
    "--theme",
    "--prefer",
    "--text-scale",
    "--scroll-bars",
    "--font-smoothing",
    "--keys",
    "--keys-theme",
    "--pointer",
    "--desktop",
    "--chrome",
    "--window",
    "--variant",
    "--whole-window",
    "--playground",
    "--cpu-boot",
    "--cpu-boot-threads",
    "--inspect-socket",
    "--inspect-background",
    "--json",
];

/// 命令行里出现无头工具参数时，本次运行必须可复现。
///
/// wasm 上没有命令行（`std::env::args` 会 panic）；浏览器里也不存在无头工具运行。
fn is_tooling_run() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        return false;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let args: Vec<String> = std::env::args().skip(1).collect();
        tooling_args(&args)
    }
}

/// `--flag` 与 `--flag=value` 都算；值本身不会被误当作参数名。
pub(crate) fn tooling_args(args: &[String]) -> bool {
    args.iter().any(|arg| {
        let name = arg.split_once('=').map_or(arg.as_str(), |(name, _)| name);
        TOOLING_FLAGS.contains(&name)
    })
}

pub(crate) fn init_with(prefs: Prefs) -> AppState {
    let prefs_path = prefs.path().map(|p| p.display().to_string());
    let prefs_ok = prefs.last_save_ok();
    let theme = ThemeMode::from_key(prefs.get::<String>("theme").as_deref());
    let screen = screen_from_key(prefs.get::<String>("screen").as_deref());
    let tools = Tools::load(&prefs);
    let toasts = Toasts::with_timeout(ToastTimeout::from_key(
        prefs.get::<String>("toasts.timeout").as_deref(),
    ));
    AppState {
        screen,
        search: TextEdit::new(""),
        theme,
        tools,
        sidebar: PaneState::new(SIDEBAR_WIDTH).range(208.0, 320.0),
        toasts,
        prefs,
        prefs_path,
        prefs_ok,
        dirty: false,
    }
}

pub(crate) fn poll(s: &mut AppState, now: f64, _tx: &mut Tx) -> bool {
    if s.dirty {
        s.flush();
    }
    s.toasts.expire(now)
}

#[cfg(test)]
mod tests;
