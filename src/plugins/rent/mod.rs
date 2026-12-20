//! 珠海房租分摊：A/B 两间按固定 150 元差价分摊房租与水电。

mod calc;

use rune::prefs::Prefs;
use rune::{Color, El, InputMode, TextEdit, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, Callout, ControlSize, Field, Kit, TextInput};

use crate::state::AppState;
use crate::ui;

use super::{Group, Tool};

/// 房租分摊工具的注册元数据。
pub static TOOL: Tool = Tool {
    id: "rent",
    title: "房租分摊",
    blurb: "珠海合租：A、B 两间按 150 元差价分摊房租与水电，填入月总费用即可。",
    group: Group::Life,
    icon: &crate::icons::RENT,
    keywords: &["珠海", "房租", "水电", "合租", "分账", "rent", "zhuhai"],
    render,
};

/// 工具自身的状态：只有两个输入框，结果由文本即时算出，不存在不同步的派生字段。
#[derive(Clone)]
pub struct State {
    /// 基础房租输入。
    pub base: TextEdit,
    /// 月总费用输入。
    pub total: TextEdit,
}

impl Default for State {
    fn default() -> Self {
        State {
            base: TextEdit::new("2500"),
            total: TextEdit::new("3000"),
        }
    }
}

impl State {
    /// 从偏好恢复两个输入框；缺失时用默认值。
    #[must_use]
    pub fn load(prefs: &Prefs) -> Self {
        let mut st = State::default();
        if let Some(v) = prefs.get::<String>("rent.base") {
            st.base = TextEdit::new(v);
        }
        if let Some(v) = prefs.get::<String>("rent.total") {
            st.total = TextEdit::new(v);
        }
        st
    }

    /// 把两个输入框写进偏好。
    pub fn save(&self, prefs: &mut Prefs) {
        let _ = prefs.set("rent.base", self.base.text.as_str());
        let _ = prefs.set("rent.total", self.total.text.as_str());
    }

    /// 恢复默认输入。
    pub fn reset(&mut self) {
        *self = State::default();
    }
}

fn render(s: &AppState, k: &Kit, wide: bool) -> El {
    let st = &s.tools.rent;
    let base_in = calc::parse_amount(&st.base.text);
    let total_in = calc::parse_amount(&st.total.text);
    let split = match (base_in, total_in) {
        (Some(b), Some(t)) => calc::compute(b, t),
        _ => calc::Split::default(),
    };
    let base_bad = base_in.is_none();
    let total_bad = total_in.is_none();
    // `compute` 先四舍五入到分再比较；这里复用它的结论，否则 3 位小数输入会出现
    // “结果算得出来、总费用却标红”的矛盾。
    let below = !split.valid && !base_bad && !total_bad;

    // ---- 输入 ----
    let reset = Button::new("重置")
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            s.tools.rent.reset();
            s.touch(tx);
        })
        .build(k)
        .key("rent-reset");

    // `clear_button()` 只画按钮，清空要自己做；清空后隐藏按钮，别留一个按不出东西的 ×。
    let mut base_input = TextInput::new(&st.base)
        .width(None)
        .label("基础房租")
        .input_mode(InputMode::Decimal)
        .invalid(base_bad)
        .on_edit(|s: &mut AppState| &mut s.tools.rent.base)
        .on_action(|s: &mut AppState, tx: &mut Tx| {
            if s.tools.rent.base.text.is_empty() {
                return;
            }
            s.tools.rent.base.replace_text("");
            s.touch(tx);
        })
        .on_blur(|s: &mut AppState, tx: &mut Tx| s.touch(tx));
    if !st.base.text.is_empty() {
        base_input = base_input.clear_button();
    }
    let base_field = Field::new()
        .label("基础房租")
        .suffix("元 / 月")
        .error_opt(base_bad.then_some("请输入金额"))
        .control(base_input.build(k).key("rent-base"))
        .build(k);

    let total_msg = if total_bad {
        Some("请输入金额")
    } else if below {
        Some("不能低于基础房租")
    } else {
        None
    };
    let mut total_input = TextInput::new(&st.total)
        .width(None)
        .label("月总费用")
        .input_mode(InputMode::Decimal)
        .invalid(total_bad || below)
        .on_edit(|s: &mut AppState| &mut s.tools.rent.total)
        .on_action(|s: &mut AppState, tx: &mut Tx| {
            if s.tools.rent.total.text.is_empty() {
                return;
            }
            s.tools.rent.total.replace_text("");
            s.touch(tx);
        })
        .on_blur(|s: &mut AppState, tx: &mut Tx| s.touch(tx));
    if !st.total.text.is_empty() {
        total_input = total_input.clear_button();
    }
    let total_field = Field::new()
        .label("月总费用")
        .suffix("房租 + 水电等")
        .error_opt(total_msg)
        .control(total_input.build(k).key("rent-total"))
        .build(k);

    let fields = if wide {
        row()
            .w_full()
            .gap(ui::GAP_SECTION)
            .items_start()
            .child(base_field.grow(1.0).min_w(0.0))
            .child(total_field.grow(1.0).min_w(0.0))
    } else {
        col()
            .w_full()
            .gap(14.0)
            .child(base_field)
            .child(total_field)
    };

    let mut input_card = ui::card(k);
    input_card = input_card
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(
                    text("输入")
                        .font(k.ty.text_small_medium)
                        .color(k.c.text_muted),
                )
                .child(reset),
        )
        .child(fields)
        .child(
            text("改动基础房租只重算水电等费用，不会改写你填写的月总费用。")
                .font(k.ty.text_xsmall)
                .color(k.c.text_faint)
                .wrap(),
        );

    // ---- 结果 ----
    // 无效输入不显示 0.00：金额用「—」，明细整块隐藏，避免把占位值当成结果。
    let (room_a, room_b) = if split.valid {
        (Some(split.room_a), Some(split.room_b))
    } else {
        (None, None)
    };
    let a = amount_panel(
        k,
        "rent-a",
        "A 间",
        room_a,
        &format!("比 B 多 {}", ui::money(calc::DIFF)),
        true,
    );
    let b = amount_panel(
        k,
        "rent-b",
        "B 间",
        room_b,
        &format!("比 A 少 {}", ui::money(calc::DIFF)),
        false,
    );
    let panels = if wide {
        row().w_full().gap(12.0).child(a).child(b)
    } else {
        col().w_full().gap(12.0).child(a).child(b)
    };

    let mut results = col().w_full().gap(12.0).child(ui::label(k, "分摊结果"));
    if !split.valid {
        let why = if base_bad || total_bad {
            "先填写有效的金额。"
        } else {
            "月总费用不能低于基础房租。"
        };
        results = results.child(
            Callout::danger()
                .title("还不能计算")
                .description(why)
                .build(k),
        );
    }
    results = results.child(panels);

    let mut page = col()
        .w_full()
        .max_w(860.0)
        .gap(ui::GAP_SECTION)
        .child(input_card)
        .child(results);
    if split.valid {
        let details = ui::card(k)
            .gap(10.0)
            .child(ui::fact(k, "月总费用", ui::money(split.total), false))
            .child(ui::fact(k, "基础房租", ui::money(split.base), false))
            .child(ui::divider(k))
            .child(ui::fact(k, "水电等费用", ui::money(split.other), true))
            .child(ui::fact(
                k,
                "水电平摊（每人）",
                ui::money(split.other_share),
                false,
            ))
            .child(ui::divider(k))
            .child(ui::fact(
                k,
                "A + B 合计",
                ui::money(split.combined()),
                false,
            ));
        page = page.child(details);
    }
    let note = Callout::info()
        .title("分摊公式")
        .description(
            "A = 月总费用 ÷ 2 + 75；B = 月总费用 ÷ 2 − 75。\n\
             水电等费用 = 月总费用 − 基础房租，两人平摊。\n\
             先取整再加减 75，所以 A − B 为 150（奇数分时可能差 0.01）；\
             同理 A + B 也可能比总费用多 0.01。",
        )
        .build(k);
    page.child(note)
}

/// 两栏的外观：同一张卡片底、同一条边框，只有金额的墨色不同（A 间用强调色）。
///
/// 之前 A 栏铺了 `bg_accent` 底色而 B 栏没有，两栏在同一个页面里看着不像一组；
/// 现在背景统一，强调只留在金额上。
pub(crate) fn panel_look(k: &Kit, accent: bool) -> (Color, Color, Color) {
    let ink = if accent {
        k.c.text_accent
    } else {
        k.c.text_base
    };
    (k.c.layer_01, k.c.border_weak, ink)
}

fn amount_panel(
    k: &Kit,
    key: &'static str,
    tag: &str,
    amount: Option<f64>,
    note: &str,
    accent: bool,
) -> El {
    let (fill, border, ink) = panel_look(k, accent);
    rune::el()
        .key(key)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .padding(ui::CARD_PAD)
        .radius(k.radius.lg)
        .fill(fill)
        .border(1.0, border)
        .child(
            col()
                .w_full()
                .min_w(0.0)
                .gap(4.0)
                .child(text(tag).font(k.ty.text_small_medium).color(k.c.text_muted))
                .child(
                    text(amount.map_or_else(|| "—".to_owned(), ui::money))
                        .font(ui::numeric(ui::display(k, 30.0)))
                        .color(ink),
                )
                .child(text(note).font(k.ty.text_xsmall).color(k.c.text_faint)),
        )
}
