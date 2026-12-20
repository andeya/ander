//! 与业务无关的排版、金额格式化与页面骨架小工具。

use rune::{El, Icon, ScrollSpec, TextStyle, col, el, icon as icon_el, row, text};
use rune_kit::Kit;

// 页面节奏：主要外边距与段间距落在 4 pt 的倍数上，卡片内边距保留 18 pt 的呼吸感，
// 避免 26/14 这类与栅格不成比例的随机间距。
/// 页面内容距窗口边缘的内边距。
pub const PAGE_PAD: f32 = 24.0;
/// 页面内大块内容（标题区、卡片区）之间的间距。
pub const GAP_SECTION: f32 = 16.0;
/// 卡片网格的横纵间距。
pub const GAP_GRID: f32 = 16.0;
/// 卡片内边距。
pub const CARD_PAD: f32 = 18.0;

/// 展示型标题字重更重、字距略紧，接近原生应用的页面标题。
#[must_use]
pub fn display(k: &Kit, points: f32) -> TextStyle {
    let size = k.text_size(points);
    TextStyle::new(size, 620.0).lh(size * 1.22).tracking(-0.01)
}

/// 等宽数字，避免金额变化时左右抖动。
#[must_use]
pub fn numeric(style: TextStyle) -> TextStyle {
    style.features("'tnum' 1")
}

/// `1234.5` → `1,234.50`。始终两位小数，负数带 `-`。
/// 按 1e9 以内的金额精确到分；更大的值按 `u64` 上限饱和。
#[must_use]
pub fn decimal(v: f64) -> String {
    if !v.is_finite() {
        return "0.00".to_owned();
    }
    let cents = (v.abs() * 100.0).round() as u64;
    // 四舍五入到零之后不能再带负号，否则会显示成 `-0.00`。
    let neg = cents != 0 && v < 0.0;
    let int = cents / 100;
    let frac = (cents % 100) as u32;
    let digits = int.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3 + 5);
    if neg {
        out.push('-');
    }
    for (i, b) in digits.bytes().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(b as char);
    }
    out.push('.');
    out.push((b'0' + (frac / 10) as u8) as char);
    out.push((b'0' + (frac % 10) as u8) as char);
    out
}

/// `1234.5` → `¥1,234.50`，`-42.4` → `-¥42.40`（负号在货币符号前）。
#[must_use]
pub fn money(v: f64) -> String {
    let amount = decimal(v);
    match amount.strip_prefix('-') {
        Some(rest) => format!("-¥{rest}"),
        None => format!("¥{amount}"),
    }
}

/// 图标徽标本：强调色低透明度底 + 强调色图标。
#[must_use]
pub fn icon_badge(k: &Kit, icon: &'static Icon, size: f32) -> El {
    el().size(size, size)
        .radius(k.radius.md * size / 36.0)
        .fill(k.c.bg_accent.alpha(0.12))
        .center()
        .child(icon_el(icon, size * 0.5).color(k.c.icon_accent))
}

/// 页面大标题：图标、标题、一句话说明。所有页面共用同一套尺寸与间距。
#[must_use]
pub fn page_header(k: &Kit, icon: &'static Icon, title: &str, subtitle: &str) -> El {
    row()
        .w_full()
        .gap(14.0)
        .center_y()
        .child(icon_badge(k, icon, 42.0))
        .child(
            col()
                .gap(3.0)
                .grow(1.0)
                .min_w(0.0)
                .child(text(title).font(display(k, 23.0)).color(k.c.text_base))
                .child(text(subtitle).font(k.ty.ui).color(k.c.text_muted).wrap()),
        )
}

/// 移动端页面说明：页面名已经在顶栏里，内容区不再重复标题，只留一句话说明。
#[must_use]
pub fn page_caption(k: &Kit, subtitle: &str) -> El {
    text(subtitle)
        .font(k.ty.ui)
        .color(k.c.text_muted)
        .wrap()
        .w_full()
}

/// 内容卡片：一层底色 + 弱边框，内容纵向堆叠。
#[must_use]
pub fn card(k: &Kit) -> El {
    col()
        .w_full()
        .gap(GAP_SECTION)
        .padding(CARD_PAD)
        .radius(k.radius.lg)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_weak)
}

/// 小节标签，例如「分摊结果」。
#[must_use]
pub fn label(k: &Kit, s: &str) -> El {
    let style = TextStyle {
        tracking: 0.02,
        ..k.ty.text_xsmall_medium
    };
    text(s).font(style).color(k.c.text_faint)
}

/// 1 pt 分隔线。
#[must_use]
pub fn divider(k: &Kit) -> El {
    el().w_full().h(1.0).fill(k.c.border_weak)
}

/// 「标签 — 数值」一行，用于明细列表。
#[must_use]
pub fn fact(k: &Kit, name: &str, value: String, strong: bool) -> El {
    let style = numeric(if strong { k.ty.ui_medium } else { k.ty.ui });
    row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(12.0)
        .child(text(name).font(k.ty.ui).color(k.c.text_muted))
        .child(text(value).font(style).color(if strong {
            k.c.text_base
        } else {
            k.c.text_muted
        }))
}

/// 竖向可滚动页面容器：占满剩余高度，内边距由调用方给。
#[must_use]
pub fn page_scroll(inner: El) -> El {
    col()
        .key("page-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(inner)
}

/// 空状态提示：图标 + 标题 + 一句解释，占住内容区高度，不留一块悬空的文字。
#[must_use]
pub fn empty(k: &Kit, icon: &'static Icon, title: &str, body: &str) -> El {
    col()
        .w_full()
        .min_w(0.0)
        .min_h(240.0)
        .padding(28.0)
        .gap(8.0)
        .center()
        .child(icon_badge(k, icon, 44.0))
        .child(
            text(title)
                .font(k.ty.body_medium)
                .color(k.c.text_muted)
                .wrap(),
        )
        .child(
            text(body)
                .font(k.ty.text_small)
                .color(k.c.text_faint)
                .wrap(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_groups_thousands_and_keeps_two_places() {
        assert_eq!(decimal(0.0), "0.00");
        assert_eq!(decimal(1.5), "1.50");
        assert_eq!(decimal(999.999), "1,000.00");
        assert_eq!(decimal(1234.5), "1,234.50");
        assert_eq!(decimal(1_234_567.891), "1,234,567.89");
        assert_eq!(decimal(-42.4), "-42.40");
        assert_eq!(decimal(-0.001), "0.00", "舍入到零后不该保留负号");
        assert_eq!(decimal(f64::NAN), "0.00");
        // 金额上限（calc::MAX_AMOUNT）下仍要精确，不能把「分」撑出 u64。
        assert_eq!(decimal(1e9), "1,000,000,000.00");
        assert_eq!(money(1575.0), "¥1,575.00");
        assert_eq!(money(-42.4), "-¥42.40");
        assert_eq!(money(-0.001), "¥0.00", "舍入到零后不该出现负号");
    }
}
