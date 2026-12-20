//! 应用内嵌图标：16 pt 网格、1 pt 描边、`currentColor`，由 Rune 直接光栅化。

use rune::Icon;

const fn glyph(name: &'static str, body: &'static str) -> Icon {
    Icon {
        name,
        view: 16.0,
        body,
    }
}

/// 工作台首页。
pub static HOME: Icon = glyph(
    "ander-home",
    r#"<path d="M3 7.6 8 3.2l5 4.4V13a.6.6 0 0 1-.6.6H3.6A.6.6 0 0 1 3 13z" stroke="currentColor" stroke-width="1.2" fill="none" stroke-linejoin="round"/><path d="M6.5 13.4V9.6h3v3.8" stroke="currentColor" stroke-width="1.2" fill="none"/>"#,
);

/// 房租分摊（计算器 + 房门）。
pub static RENT: Icon = glyph(
    "ander-rent",
    r#"<rect x="2.2" y="3.2" width="11.6" height="9.6" rx="2" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M4.4 6.2h3.4M4.4 8.2h2.2M4.4 10.2h3.4" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/><path d="M10.4 6.4h1.8v3.6h-1.8z" stroke="currentColor" stroke-width="1.1" fill="none"/>"#,
);

/// 浅色图标。
pub static SUN: Icon = glyph(
    "ander-sun",
    r#"<circle cx="8" cy="8" r="3" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M8 1.4v1.6M8 13v1.6M1.4 8h1.6M13 8h1.6M3.3 3.3l1.1 1.1M11.6 11.6l1.1 1.1M12.7 3.3l-1.1 1.1M4.4 11.6l-1.1 1.1" stroke="currentColor" stroke-width="1.1" stroke-linecap="round"/>"#,
);

/// 深色图标。
pub static MOON: Icon = glyph(
    "ander-moon",
    r#"<path d="M13.2 9.6A5.6 5.6 0 0 1 6.4 2.8 5.6 5.6 0 1 0 13.2 9.6z" stroke="currentColor" stroke-width="1.2" fill="none" stroke-linejoin="round"/>"#,
);

/// 跟随系统图标。
pub static AUTO: Icon = glyph(
    "ander-auto",
    r#"<circle cx="8" cy="8" r="5.6" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M8 2.4a5.6 5.6 0 0 1 0 11.2z" fill="currentColor"/>"#,
);

/// 搜索图标。
pub static SEARCH: Icon = glyph(
    "ander-search",
    r#"<circle cx="7.2" cy="7.2" r="4.2" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M10.4 10.4 13.6 13.6" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>"#,
);

/// 返回图标。
pub static BACK: Icon = glyph(
    "ander-back",
    r#"<path d="M9.8 3.6 5.4 8l4.4 4.4" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
);

/// 设置图标。
pub static GEAR: Icon = glyph(
    "ander-gear",
    r#"<circle cx="8" cy="8" r="2.1" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M6.7 2.3h2.6l.35 1.5 1.25.72 1.5-.4 1.3 2.25-1.1 1.06v1.44l1.1 1.06-1.3 2.25-1.5-.4-1.25.72-.35 1.5H6.7l-.35-1.5-1.25-.72-1.5.4L2.3 10.9l1.1-1.06V8.4L2.3 7.34 3.6 5.09l1.5.4 1.25-.72z" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linejoin="round"/>"#,
);

/// 截图分享：从盒子里向上的箭头。
pub static SHARE: Icon = glyph(
    "ander-share",
    r#"<path d="M8 10.4V2.6" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/><path d="M5.3 5.3 8 2.6l2.7 2.7" stroke="currentColor" stroke-width="1.2" fill="none" stroke-linecap="round" stroke-linejoin="round"/><path d="M3.2 8.8v3.6a.9.9 0 0 0 .9.9h7.8a.9.9 0 0 0 .9-.9V8.8" stroke="currentColor" stroke-width="1.2" fill="none" stroke-linecap="round"/>"#,
);

/// 展开箭头图标。
pub static CHEVRON: Icon = glyph(
    "ander-chevron",
    r#"<path d="M6.2 3.6 10.6 8l-4.4 4.4" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
);
