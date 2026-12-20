//! 轻提示（toast）：右下角浮出的小卡片，默认三秒后自动消失，可在设置里改为更久或手动关闭。
//!
//! 与 `Callout` 不同，提示不占页面布局：它挂载在窗口根节点的覆盖层里（[`rune_kit::root`]），
//! 页面滚动、切页都不会动它。四个等级用图标、底色与边框区分，文字保持正文墨色，
//! 观感接近 Web 端的 Sonner。
//!
//! 状态在 [`Toasts`] 里：`show` 记下到期时间并让 `poll` 在到点时醒来，`poll` 调
//! [`Toasts::expire`] 清掉过期卡片。视图只是状态的纯函数。

use rune::{Cx, El, Icon, Tx, WakeKey, col, el, icon as icon_el, row, text};
use rune_kit::{Kit, StateColors, Toast, ToastRegion, glyphs};

use crate::state::{AppState, MOBILE_WIDTH};

/// 默认停留的秒数；到点由 `poll` 清掉。
pub const AUTO_DISMISS_SECS: f64 = 3.0;

/// 同时最多显示几条；再来的挤掉最旧的一条，提示永远占不满屏幕。
pub const MAX_VISIBLE: usize = 3;

/// 提示停留时间。默认 3 秒；需要细读时调到 10/30 秒，或手动关闭。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToastTimeout {
    /// 3 秒（默认）。
    #[default]
    Secs3,
    /// 10 秒。
    Secs10,
    /// 30 秒。
    Secs30,
    /// 不自动消失，必须手动关闭。
    Manual,
}

impl ToastTimeout {
    /// 设置页的显示顺序。
    pub const ALL: [ToastTimeout; 4] = [
        ToastTimeout::Secs3,
        ToastTimeout::Secs10,
        ToastTimeout::Secs30,
        ToastTimeout::Manual,
    ];

    /// `None` 表示不自动消失，必须点关闭按钮。
    #[must_use]
    pub const fn secs(self) -> Option<f64> {
        match self {
            ToastTimeout::Secs3 => Some(AUTO_DISMISS_SECS),
            ToastTimeout::Secs10 => Some(10.0),
            ToastTimeout::Secs30 => Some(30.0),
            ToastTimeout::Manual => None,
        }
    }

    /// 持久化键。
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            ToastTimeout::Secs3 => "3s",
            ToastTimeout::Secs10 => "10s",
            ToastTimeout::Secs30 => "30s",
            ToastTimeout::Manual => "manual",
        }
    }

    /// 从持久化键恢复；未知值回到默认 3 秒。
    #[must_use]
    pub fn from_key(key: Option<&str>) -> Self {
        match key {
            Some("10s") => ToastTimeout::Secs10,
            Some("30s") => ToastTimeout::Secs30,
            Some("manual") => ToastTimeout::Manual,
            _ => ToastTimeout::Secs3,
        }
    }

    /// 在 [`ALL`](Self::ALL) 中的位置。
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            ToastTimeout::Secs3 => 0,
            ToastTimeout::Secs10 => 1,
            ToastTimeout::Secs30 => 2,
            ToastTimeout::Manual => 3,
        }
    }

    /// 从 [`ALL`](Self::ALL) 的位置恢复；越界回到默认值。
    #[must_use]
    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or_default()
    }

    /// 设置页标签。
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            ToastTimeout::Secs3 => "3 秒",
            ToastTimeout::Secs10 => "10 秒",
            ToastTimeout::Secs30 => "30 秒",
            ToastTimeout::Manual => "手动",
        }
    }
}

/// 桌面端的卡片宽度与贴边距离。
const WIDE_WIDTH: f32 = 320.0;
const WIDE_MARGIN: f32 = 32.0;

/// 手机端的贴边距离；卡片宽度跟着窗口收窄，再宽不超过 360。
const NARROW_MARGIN: f32 = 16.0;
const NARROW_MAX_WIDTH: f32 = 360.0;

/// 提示等级：决定图标、语义色与读屏播报的紧急程度。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToastLevel {
    /// 普通说明。
    #[default]
    Info,
    /// 操作成功。
    Success,
    /// 需要留意的告警。
    Warning,
    /// 操作失败。
    Error,
}

impl ToastLevel {
    /// 等级的语义色（成功绿、告警黄、失败红、信息蓝）。
    fn tone(self, k: &Kit) -> StateColors {
        match self {
            ToastLevel::Info => k.c.info,
            ToastLevel::Success => k.c.success,
            ToastLevel::Warning => k.c.warning,
            ToastLevel::Error => k.c.danger,
        }
    }

    /// 等级图标：对勾 / 三角叹号 / 圆叉 / 圆圈 i。
    fn glyph(self) -> &'static Icon {
        match self {
            ToastLevel::Info => &glyphs::INFO,
            ToastLevel::Success => &glyphs::CIRCLE_CHECK,
            ToastLevel::Warning => &glyphs::WARNING,
            ToastLevel::Error => &glyphs::CIRCLE_X,
        }
    }

    /// 读屏播报：失败用 `alert` 立刻打断，其余用 `status` 礼貌播报。
    fn role(self) -> &'static str {
        match self {
            ToastLevel::Error => "alert",
            _ => "status",
        }
    }
}

/// 一条提示。`due` 是逻辑时钟（秒）上的到期时间，由 [`Toasts`] 维护。
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub id: u64,
    pub level: ToastLevel,
    pub title: String,
    pub description: Option<String>,
    due: f64,
    /// 暂停时剩下的秒数；恢复后从这一刻重新计时。
    left: f64,
    /// 指针悬停 / 键盘焦点：任一存在就暂停，避免用户还没读完就消失。
    paused: u8,
}

/// [`Notice::paused`] 的位：指针悬停与键盘焦点可以同时存在。
const HOVER: u8 = 1;
const FOCUS: u8 = 2;

impl Notice {
    /// 一条提示的卡片：左边等级图标，右边标题与说明；等级只染图标、底色与边框。
    ///
    /// 标题保持正文墨色而不是语义色：语义色在浅色主题的淡底上只有 4.3:1 左右，
    /// 低于正文 4.5:1 的下限；颜色交给图标，文字照常易读。
    fn view(&self, k: &Kit, width: f32) -> El {
        let tone = self.level.tone(k);
        let mut copy = col().grow(1.0).shrink().min_w(0.0).gap(3.0).child(
            text(self.title.clone())
                .font(k.ty.ui_medium)
                .color(k.c.text_base)
                .wrap()
                .w_full(),
        );
        if let Some(description) = &self.description {
            copy = copy.child(
                text(description.clone())
                    .font(k.ty.ui)
                    .color(k.c.text_base)
                    .wrap()
                    .w_full(),
            );
        }
        let icon_size = k.text_size(16.0);
        let body = row()
            .w_full()
            .gap(10.0)
            .items_start()
            .child(
                el().size(icon_size, k.text_size(20.0))
                    .center()
                    .child(icon_el(self.level.glyph(), icon_size).color(tone.icon))
                    .a11y_hidden(),
            )
            .child(copy);
        let id = self.id;
        Toast::custom(format!("toast-{id}"), body)
            .role(self.level.role())
            .on_hover_change(move |s: &mut AppState, over, tx| {
                s.toasts.set_paused(id, HOVER, over, tx);
            })
            .on_focus_within_change(move |s: &mut AppState, inside, tx| {
                s.toasts.set_paused(id, FOCUS, inside, tx);
            })
            .on_close(move |s: &mut AppState| s.toasts.dismiss(id))
            .width(width)
            .build(k)
            .fill(tone.bg)
            .border(1.0, tone.border)
    }
}

/// 覆盖层几何：桌面固定右下角；手机按窗口与安全区收窄，并抬到软键盘上方。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Layout {
    width: f32,
    right: f32,
    bottom: f32,
}

fn layout(cx: &Cx<AppState>) -> Layout {
    let [_, safe_right, safe_bottom, safe_left] = cx.safe_area();
    if cx.window_width() < MOBILE_WIDTH {
        Layout {
            width: (cx.window_width() - safe_left - safe_right - 2.0 * NARROW_MARGIN)
                .clamp(0.0, NARROW_MAX_WIDTH),
            right: safe_right + NARROW_MARGIN,
            bottom: safe_bottom.max(cx.keyboard_inset()).max(NARROW_MARGIN) + NARROW_MARGIN,
        }
    } else {
        Layout {
            width: WIDE_WIDTH,
            right: safe_right + WIDE_MARGIN,
            bottom: safe_bottom + 48.0,
        }
    }
}

/// 提示队列：唯一可变状态，视图与自动消失都从它派生。
#[derive(Debug, Default)]
pub struct Toasts {
    issued: u64,
    notices: Vec<Notice>,
    timeout: ToastTimeout,
}

impl Toasts {
    /// 用指定停留时间创建空队列。
    #[must_use]
    pub fn with_timeout(timeout: ToastTimeout) -> Self {
        Toasts {
            timeout,
            ..Toasts::default()
        }
    }

    /// 当前停留时间。
    #[must_use]
    pub fn timeout(&self) -> ToastTimeout {
        self.timeout
    }

    /// 改停留时间：已经显示的提示也按新时长重新计时（手动档不再安排唤醒）。
    pub fn set_timeout(&mut self, timeout: ToastTimeout, tx: &mut Tx) {
        if self.timeout == timeout {
            return;
        }
        self.timeout = timeout;
        let now = tx.clock();
        if !now.is_finite() {
            return;
        }
        for notice in &mut self.notices {
            let was_paused = notice.paused != 0;
            if let Some(secs) = timeout.secs() {
                notice.left = secs;
                notice.due = if was_paused {
                    f64::INFINITY // 离开指针/焦点时由 set_paused 重新排唤醒
                } else {
                    now + secs
                };
                if !was_paused {
                    tx.wake_at_key(WakeKey::new(notice.id), notice.due);
                }
            } else {
                notice.left = 0.0;
                notice.due = f64::INFINITY;
            }
        }
    }

    /// 弹出一条提示，按当前停留时间自动消失。
    pub fn show(&mut self, level: ToastLevel, title: impl Into<String>, tx: &mut Tx) -> u64 {
        self.push(level, title.into(), None, tx)
    }

    /// 弹出一条带说明的提示。
    pub fn show_with(
        &mut self,
        level: ToastLevel,
        title: impl Into<String>,
        description: impl Into<String>,
        tx: &mut Tx,
    ) -> u64 {
        self.push(level, title.into(), Some(description.into()), tx)
    }

    fn push(
        &mut self,
        level: ToastLevel,
        title: String,
        description: Option<String>,
        tx: &mut Tx,
    ) -> u64 {
        self.issued += 1;
        let id = self.issued;
        let now = tx.clock();
        let due = match self.timeout.secs() {
            Some(secs) => now + secs,
            None => f64::INFINITY,
        };
        // 每个 id 一条可替换的唤醒：到点只跑一次 poll，提示过期不靠额外线程或逐帧轮询。
        // 手动档不排唤醒，等关闭按钮收掉。
        if due.is_finite() {
            tx.wake_at_key(WakeKey::new(id), due);
        }
        self.notices.push(Notice {
            id,
            level,
            title,
            description,
            due,
            left: self.timeout.secs().unwrap_or(0.0),
            paused: 0,
        });
        if self.notices.len() > MAX_VISIBLE {
            self.notices.remove(0);
        }
        id
    }

    /// 悬停或聚焦时暂停倒计时；两者都离开后从剩余时间继续，而不是从头计时。
    fn set_paused(&mut self, id: u64, flag: u8, on: bool, tx: &mut Tx) {
        // 手动档本来就不会到点，不需要暂停。
        if self.timeout.secs().is_none() {
            return;
        }
        let Some(notice) = self.notices.iter_mut().find(|n| n.id == id) else {
            return;
        };
        let was_paused = notice.paused != 0;
        if on {
            notice.paused |= flag;
        } else {
            notice.paused &= !flag;
        }
        if was_paused == (notice.paused != 0) {
            return;
        }
        let now = tx.clock();
        if !now.is_finite() {
            return;
        }
        if notice.paused != 0 {
            notice.left = (notice.due - now).max(0.0);
            notice.due = f64::INFINITY;
        } else {
            notice.due = now + notice.left;
            tx.wake_at_key(WakeKey::new(id), notice.due);
        }
    }

    /// 手动关掉一条（关闭按钮）。
    pub fn dismiss(&mut self, id: u64) {
        self.notices.retain(|n| n.id != id);
    }

    /// 扔掉到期的提示；返回是否有变化（`poll` 用它决定要不要重画）。
    pub fn expire(&mut self, now: f64) -> bool {
        if !now.is_finite() {
            return false;
        }
        let before = self.notices.len();
        self.notices.retain(|n| n.due > now);
        before != self.notices.len()
    }

    /// 当前没有提示。
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.notices.is_empty()
    }

    /// 当前提示，按出现顺序。
    #[must_use]
    pub fn notices(&self) -> &[Notice] {
        &self.notices
    }

    /// 覆盖层：挂到窗口根节点上（[`rune_kit::root`]），不参与页面布局。
    pub fn region(&self, k: &Kit, cx: &Cx<AppState>) -> El {
        let layout = layout(cx);
        // 关闭按钮的视觉仍是 20 pt，命中区至少 44 pt：鼠标和触屏都能随时点到，排版不变。
        let hit = k.with_touch_controls(true);
        let mut region = ToastRegion::new();
        for notice in &self.notices {
            region = region.toast(notice.view(&hit, layout.width));
        }
        region
            .pin(None, None, Some(layout.right), Some(layout.bottom))
            .build(k)
            .label("通知")
    }
}

#[cfg(test)]
mod tests {
    use super::{AUTO_DISMISS_SECS, MAX_VISIBLE, ToastLevel, ToastTimeout};
    use crate::theme::kit;
    use rune::prefs::Prefs;
    use rune::{App, AppSpec, Env, Runtime};

    use crate::app::view;
    use crate::state::{AppState, init_with, poll};

    /// 带 `poll` 的运行时：自动消失靠它清理过期提示。
    fn runtime_at(width: f32, height: f32) -> Runtime<AppState> {
        let app = App::new(AppSpec {
            poll: Some(poll),
            ..AppSpec::new(
                "Ander",
                (width, height),
                || init_with(Prefs::memory()),
                view,
            )
        });
        let mut rt = app.headless_runtime((width, height), Env::new(false, 1.0));
        rt.frame(0.0);
        rt
    }

    fn runtime() -> Runtime<AppState> {
        runtime_at(1120.0, 736.0)
    }

    /// 停留时间跟着设置走：10 秒档在 4 秒时还在，11 秒时消失；手动档一直留到用户点关闭。
    #[test]
    fn toasts_follow_the_configured_timeout() {
        let mut rt = runtime();
        rt.update(|s, tx| s.set_toast_timeout(ToastTimeout::Secs10, tx));
        rt.update(|s, tx| {
            s.toasts.show(ToastLevel::Info, "准备中", tx);
        });
        for _ in 0..4 * 60 {
            rt.frame(1.0 / 60.0);
        }
        assert!(says(&rt, "准备中"), "10 秒档不该在 4 秒时消失");
        for _ in 0..7 * 60 {
            rt.frame(1.0 / 60.0);
        }
        assert!(!says(&rt, "准备中"), "10 秒后要消失");

        rt.update(|s, tx| s.set_toast_timeout(ToastTimeout::Manual, tx));
        rt.update(|s, tx| {
            s.toasts.show(ToastLevel::Info, "准备中", tx);
        });
        for _ in 0..20 * 60 {
            rt.frame(1.0 / 60.0);
        }
        assert!(says(&rt, "准备中"), "手动档不能自己消失");
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("close"))
            .expect("提示带关闭按钮")
            .target;
        rt.pointer_down(x + w * 0.5, y + h * 0.5);
        rt.pointer_up(x + w * 0.5, y + h * 0.5);
        rt.frame(1.0 / 60.0);
        assert!(!says(&rt, "准备中"), "关闭按钮要能收掉手动提示");
    }

    /// 已经显示的提示改成手动档后，旧的自动关闭唤醒不能把它收掉。
    #[test]
    fn switching_to_manual_keeps_visible_toasts() {
        let mut rt = runtime();
        rt.update(|s, tx| {
            s.toasts.show(ToastLevel::Info, "准备中", tx);
        });
        rt.frame(0.0);
        rt.update(|s, tx| s.set_toast_timeout(ToastTimeout::Manual, tx));
        rt.schedule_pending_wakes();
        for _ in 0..(AUTO_DISMISS_SECS * 60.0) as usize + 30 {
            rt.frame(1.0 / 60.0);
        }
        assert!(says(&rt, "准备中"), "手动档下旧唤醒必须失效");
    }

    /// 用户还在读（悬停、键盘焦点）时不能到点消失；离开后按剩余时间继续。
    #[test]
    fn hovering_a_toast_pauses_the_timer() {
        let mut rt = runtime();
        rt.update(|s, tx| {
            s.toasts.show(ToastLevel::Error, "分享失败", tx);
        });
        let [x, y, w, h] = settled_toast(&mut rt);
        rt.pointer_move(x + w / 2.0, y + h / 2.0);
        rt.frame(1.0 / 60.0);
        for _ in 0..4 * 60 {
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.find("toast-1").is_some(), "指针停在提示上时不该消失");

        rt.pointer_move(1.0, 1.0);
        rt.frame(1.0 / 60.0);
        for _ in 0..3 * 60 {
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.find("toast-1").is_none(), "移开后要继续倒计时");
    }

    /// 改停留时间不能把悬停中的提示重新计时，否则指针还停着它就会消失。
    #[test]
    fn changing_timeout_keeps_a_hovered_toast_paused() {
        let mut rt = runtime();
        rt.update(|s, tx| {
            s.toasts.show(ToastLevel::Info, "准备中", tx);
        });
        let [x, y, w, h] = settled_toast(&mut rt);
        rt.pointer_move(x + w / 2.0, y + h / 2.0);
        rt.frame(1.0 / 60.0);

        rt.update(|s, tx| s.set_toast_timeout(ToastTimeout::Secs10, tx));
        rt.schedule_pending_wakes();
        for _ in 0..11 * 60 {
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.find("toast-1").is_some(), "悬停期间改时长不能恢复倒计时");

        rt.pointer_move(1.0, 1.0);
        rt.frame(1.0 / 60.0);
        for _ in 0..11 * 60 {
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.find("toast-1").is_none(), "移开后按新时长继续倒计时");
    }

    /// 等入场动画走完，再取出第一条提示的矩形。
    fn settled_toast(rt: &mut Runtime<AppState>) -> [f32; 4] {
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("toast-1"))
            .expect("提示挂在根节点上")
            .target
    }

    fn says(rt: &Runtime<AppState>, needle: &str) -> bool {
        let json = rt.accessibility_json().to_string();
        json.contains(needle)
    }

    /// 四个等级的图标与语义色必须两两不同：等级靠图标和高亮色区分。
    #[test]
    fn levels_differ_in_icon_and_ink() {
        let k = kit(false, false);
        let levels = [
            ToastLevel::Info,
            ToastLevel::Success,
            ToastLevel::Warning,
            ToastLevel::Error,
        ];
        for (i, a) in levels.iter().enumerate() {
            assert_ne!(a.glyph().name, levels[(i + 1) % levels.len()].glyph().name);
            assert_ne!(
                a.tone(&k).icon,
                levels[(i + 1) % levels.len()].tone(&k).icon
            );
            assert_ne!(a.tone(&k).bg, levels[(i + 1) % levels.len()].tone(&k).bg);
        }
        assert_eq!(ToastLevel::Error.role(), "alert");
        assert_eq!(ToastLevel::Success.role(), "status");
    }

    /// 窄屏与软键盘：提示必须完整落在可用区域里，不能被裁掉或压在键盘下面。
    #[test]
    fn toasts_fit_the_window_and_clear_the_keyboard() {
        // 320 pt 宽的最小手机：320 的卡片 + 32 的右边距会把左边挤出屏幕。
        let mut rt = runtime_at(320.0, 640.0);
        rt.update(|s, tx| {
            s.toasts.show(ToastLevel::Info, "准备中", tx);
        });
        let [x, _, w, _] = settled_toast(&mut rt);
        assert!(x >= 0.0, "左边被挤出屏幕：x={x}");
        assert!(x + w <= 320.0 + 0.5, "右边超出屏幕：{x}+{w}");
        assert!(w <= 320.0 - 32.0, "窄屏上留不出两侧边距：宽 {w}");

        // 390 pt 手机 + 34 pt Home 指示条 + 300 pt 键盘：提示要抬到键盘上方。
        let mut rt = runtime_at(390.0, 844.0);
        rt.set_safe_area([59.0, 0.0, 34.0, 0.0]);
        rt.update(|s, tx| {
            s.toasts.show(ToastLevel::Success, "已保存", tx);
        });
        let [x, y, w, h] = settled_toast(&mut rt);
        assert!(x >= 16.0 - 0.5, "尊重左右安全区：x={x}");
        assert!(x + w <= 390.0 - 16.0 + 0.5, "右侧安全区：{x}+{w}");
        assert!(
            y + h <= 844.0 - 34.0 - 16.0 + 0.5,
            "Home 指示条上方：底边 {}",
            y + h
        );

        rt.set_keyboard_inset(300.0);
        let [_, y, _, h] = settled_toast(&mut rt);
        assert!(
            y + h <= 844.0 - 300.0 + 0.5,
            "键盘弹出时提示被挡住：底边 {}",
            y + h
        );
    }

    /// 提示的标题与说明在各自的等级底色上都要达到正文对比度；读屏也要用中文区域名。
    #[test]
    fn toast_text_is_legible_and_the_region_speaks_chinese() {
        fn contrast(a: rune::Color, b: rune::Color) -> f32 {
            let (la, lb) = (a.luminance() + 0.05, b.luminance() + 0.05);
            la.max(lb) / la.min(lb)
        }
        for dark in [false, true] {
            for increased in [false, true] {
                let k = kit(dark, increased);
                for level in [
                    ToastLevel::Info,
                    ToastLevel::Success,
                    ToastLevel::Warning,
                    ToastLevel::Error,
                ] {
                    let tone = level.tone(&k);
                    let ink = contrast(k.c.text_base, tone.bg);
                    assert!(
                        ink >= 4.5,
                        "dark={dark} increased={increased} {level:?} 文字对比度 {ink:.2} < 4.5"
                    );
                    assert_ne!(tone.bg, k.c.layer_01, "{level:?} 的等级底色看不出来");
                }
            }
        }

        let mut rt = runtime();
        rt.update(|s, tx| {
            s.toasts.show(ToastLevel::Info, "准备中", tx);
        });
        rt.frame(0.0);
        let json = rt.accessibility_json().to_string();
        assert!(!json.contains("Notifications"), "区域名还是英文：{json}");
        assert!(json.contains("通知"), "提示区域缺少中文名");
    }

    /// 提示是覆盖层：不占页面布局，但要在无障碍树里读得到。
    #[test]
    fn a_toast_floats_above_the_page() {
        let mut rt = runtime();
        let tree = rt.accessibility_json();
        assert!(
            !tree.to_string().contains("toast-region"),
            "没有提示时不该挂空的覆盖层"
        );

        rt.update(|s, tx| {
            s.toasts.show_with(
                ToastLevel::Success,
                "整页截图已复制到剪贴板",
                "粘贴即可发送",
                tx,
            );
        });
        // 入场动画走完后量位置：右下角、宽 320、距右 32 / 距下 48（`ToastRegion` 默认）。
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        assert!(says(&rt, "整页截图已复制到剪贴板"));
        assert!(says(&rt, "粘贴即可发送"));
        assert!(rt.find("page-body").is_some(), "页面照常渲染");

        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("toast-1"))
            .expect("提示挂在根节点上")
            .target;
        assert!((w - 320.0).abs() < 0.5, "默认宽度 320，实际 {w}");
        assert!((x + w - (1120.0 - 32.0)).abs() < 0.5, "距右 32：{x}+{w}");
        assert!((y + h - (736.0 - 48.0)).abs() < 0.5, "距下 48：{y}+{h}");
    }

    /// 三秒后自动消失：靠 `poll` 的到期清理，不逐帧重画。
    #[test]
    fn a_toast_expires_after_three_seconds() {
        assert_eq!(
            ToastTimeout::default().secs(),
            Some(AUTO_DISMISS_SECS),
            "默认档必须和常量一致"
        );
        let mut rt = runtime();
        rt.update(|s, tx| {
            s.toasts.show(ToastLevel::Info, "准备中", tx);
        });
        // 宿主在 update 之后把唤醒交给运行时；这里替测试宿主做同一件事。
        rt.schedule_pending_wakes();
        assert_eq!(
            rt.wake_deadline(),
            Some(AUTO_DISMISS_SECS),
            "到点必须安排一次 poll"
        );
        rt.frame(0.0);
        assert!(says(&rt, "准备中"));

        // 60 Hz 逐帧推进：逻辑时钟和动画时间一致，poll 在到期那一帧醒来。
        for _ in 0..(AUTO_DISMISS_SECS * 60.0) as usize {
            rt.frame(1.0 / 60.0);
        }
        assert!(says(&rt, "准备中"), "不到三秒不该消失");

        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        assert!(
            rt.state.toasts.is_empty(),
            "clock={} notices={:?}",
            rt.clock(),
            rt.state.toasts.notices()
        );
        assert!(!says(&rt, "准备中"), "{AUTO_DISMISS_SECS} 秒后必须消失");
    }

    /// 点关闭按钮与 `dismiss` 走到同一个状态：卡片立刻消失。
    #[test]
    fn the_close_button_dismisses_the_toast() {
        let mut rt = runtime();
        rt.update(|s, tx| {
            s.toasts.show(ToastLevel::Success, "保存成功", tx);
        });
        rt.frame(0.0);
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("close"))
            .expect("提示带关闭按钮")
            .target;
        rt.pointer_down(x + w * 0.5, y + h * 0.5);
        rt.pointer_up(x + w * 0.5, y + h * 0.5);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.toasts.is_empty(), "关闭按钮必须真的关掉提示");
        assert!(!says(&rt, "保存成功"));
    }

    /// 指针停在提示上（计时已暂停）时，关闭按钮仍然要能立即关掉。
    #[test]
    fn close_stays_clickable_while_hovered() {
        let mut rt = runtime();
        rt.update(|s, tx| {
            s.toasts.show(ToastLevel::Error, "分享失败", tx);
        });
        let [x, y, w, h] = settled_toast(&mut rt);
        rt.pointer_move(x + w / 2.0, y + h / 2.0);
        for _ in 0..2 * 60 {
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.find("toast-1").is_some());
        let [cx, cy, cw, ch] = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("close"))
            .expect("提示带关闭按钮")
            .target;
        rt.pointer_down(cx + cw / 2.0, cy + ch / 2.0);
        rt.pointer_up(cx + cw / 2.0, cy + ch / 2.0);
        rt.frame(1.0 / 60.0);
        assert!(rt.find("toast-1").is_none(), "悬停时关闭按钮必须生效");
    }

    /// 三条叠在一起时，每条都带可点的关闭按钮，且都落在窗口内。
    #[test]
    fn every_stacked_toast_can_be_closed() {
        let mut rt = runtime();
        rt.update(|s, tx| {
            for i in 0..MAX_VISIBLE {
                s.toasts.show(ToastLevel::Info, format!("提示 {i}"), tx);
            }
        });
        rt.frame(0.0);
        for left in (0..MAX_VISIBLE).rev() {
            let closes: Vec<_> = rt
                .elements()
                .into_iter()
                .filter(|e| e.key.as_deref() == Some("close"))
                .collect();
            assert_eq!(closes.len(), left + 1, "每条提示都要有独立关闭按钮");
            let [x, y, w, h] = closes[0].target;
            assert!(
                w >= 44.0 && h >= 44.0 && x >= 0.0 && y >= 0.0,
                "关闭按钮命中区太小或越界：{:?}",
                [x, y, w, h]
            );
            rt.pointer_down(x + w / 2.0, y + h / 2.0);
            rt.pointer_up(x + w / 2.0, y + h / 2.0);
            for _ in 0..30 {
                rt.frame(1.0 / 60.0);
            }
            assert_eq!(rt.state.toasts.notices().len(), left);
        }
    }

    /// 关掉中间一条后，退场残影不能挡住下一条的关闭按钮。
    #[test]
    fn a_closed_toast_does_not_block_the_next_close() {
        let mut rt = runtime();
        rt.update(|s, tx| {
            for i in 0..MAX_VISIBLE {
                s.toasts.show(ToastLevel::Info, format!("提示 {i}"), tx);
            }
        });
        rt.frame(0.0);
        let ids: Vec<u64> = rt.state.toasts.notices().iter().map(|n| n.id).collect();
        let [x, y, w, h] = close_of(&rt, ids[1]);
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        rt.frame(1.0 / 60.0);

        let [x, y, w, h] = close_of(&rt, ids[2]);
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        rt.frame(1.0 / 60.0);

        let remaining: Vec<u64> = rt.state.toasts.notices().iter().map(|n| n.id).collect();
        assert_eq!(remaining, vec![ids[0]], "中途关闭不能被残影吞掉");
    }

    /// 取指定提示卡片里的关闭按钮矩形。
    fn close_of(rt: &Runtime<AppState>, id: u64) -> [f32; 4] {
        let elements = rt.elements();
        let card_key = format!("toast-{id}");
        let card = elements
            .iter()
            .find(|e| e.key.as_deref() == Some(card_key.as_str()))
            .unwrap_or_else(|| panic!("找不到 {card_key}"))
            .target;
        let [x, y, w, h] = card;
        elements
            .iter()
            .find(|e| {
                if e.key.as_deref() != Some("close") {
                    return false;
                }
                let [cx, cy, cw, ch] = e.target;
                let cx = cx + cw / 2.0;
                let cy = cy + ch / 2.0;
                cx >= x && cx <= x + w && cy >= y && cy <= y + h
            })
            .unwrap_or_else(|| panic!("{card_key} 没有关闭按钮"))
            .target
    }

    /// 手动关闭立即生效；超过上限时挤掉最旧的一条。
    #[test]
    fn dismissing_and_the_visible_cap() {
        let mut rt = runtime();
        let mut first = 0;
        rt.update(|s, tx| {
            for i in 0..=MAX_VISIBLE {
                let id = s.toasts.show(ToastLevel::Info, format!("提示 {i}"), tx);
                if i == 0 {
                    first = id;
                }
            }
        });
        rt.frame(0.0);
        assert_eq!(rt.state.toasts.notices().len(), MAX_VISIBLE);
        assert!(!says(&rt, "提示 0"), "最旧的一条被挤掉");

        rt.update(|s, _| s.toasts.dismiss(first));
        assert_eq!(rt.state.toasts.notices().len(), MAX_VISIBLE);

        let shown = rt.state.toasts.notices()[0].id;
        rt.update(|s, _| s.toasts.dismiss(shown));
        rt.frame(0.0);
        assert_eq!(rt.state.toasts.notices().len(), MAX_VISIBLE - 1);
    }
}
