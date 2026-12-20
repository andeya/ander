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
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 低于此宽度切换为移动端单栏布局。
pub(crate) const MOBILE_WIDTH: f32 = 760.0;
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

pub struct AppState {
    pub screen: Screen,
    pub search: TextEdit,
    pub theme: ThemeMode,
    pub tools: Tools,
    pub sidebar: PaneState,
    /// 右下角的轻提示队列，按设置的停留时间自动消失（默认三秒）。
    pub toasts: Toasts,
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

pub(crate) fn init() -> AppState {
    // 快照 / 元素树等工具化运行不读用户偏好，否则上一次的界面会污染快照。
    if is_tooling_run() {
        init_with(Prefs::memory())
    } else {
        init_with(Prefs::open(APP_ID))
    }
}

/// 命令行里出现无头工具参数时，本次运行必须可复现。
///
/// wasm 上没有命令行（`std::env::args` 会 panic）；浏览器里也不存在无头工具运行。
fn is_tooling_run() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        return false;
    }
    #[cfg(not(target_arch = "wasm32"))]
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

pub(crate) fn init_with(prefs: Prefs) -> AppState {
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
        dirty: false,
    }
}

pub(crate) fn poll(s: &mut AppState, now: f64, _tx: &mut Tx) -> bool {
    if s.dirty {
        s.flush();
    }
    s.toasts.expire(now)
}
