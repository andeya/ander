//! 设置页：外观（跟随系统 / 浅色 / 深色）与关于信息。

use rune::{col, text, El, Tx};
use rune_kit::{Kit, SegmentedControl};

use crate::app::{AppState, ThemeMode, VERSION};
use crate::icons;
use crate::plugins;
use crate::ui;

pub fn page(s: &AppState, k: &Kit) -> El {
    col()
        .w_full()
        .max_w(720.0)
        .gap(16.0)
        .child(ui::heading(k, &icons::GEAR, "设置", "外观与偏好"))
        .child(appearance(s, k))
        .child(about(s, k))
}

fn appearance(s: &AppState, k: &Kit) -> El {
    let control = SegmentedControl::new(&["跟随系统", "浅色", "深色"][..], Some(s.theme.index()))
        .width(None)
        .on_pick(|s: &mut AppState, i, tx: &mut Tx| s.set_theme(ThemeMode::from_index(i), tx))
        .build(k)
        .key("settings-theme");
    let caption = match s.theme {
        ThemeMode::System => "跟随系统：随操作系统的浅色 / 深色外观自动切换。",
        ThemeMode::Light => "始终使用浅色外观。",
        ThemeMode::Dark => "始终使用深色外观。",
    };
    ui::card(k)
        .gap(12.0)
        .child(text("外观").font(k.ty.ui_medium).color(k.c.text_base))
        .child(control)
        .child(
            text(caption)
                .font(k.ty.text_small)
                .color(k.c.text_muted)
                .wrap(),
        )
}

fn about(s: &AppState, k: &Kit) -> El {
    let mut card = ui::card(k).gap(10.0);
    card = card
        .child(text("关于").font(k.ty.ui_medium).color(k.c.text_base))
        .child(ui::fact(k, "版本", format!("v{VERSION}"), false))
        .child(ui::fact(k, "界面框架", "Rune".to_owned(), false))
        .child(ui::fact(
            k,
            "已启用工具",
            format!("{} 个", plugins::TOOLS.len()),
            false,
        ));
    if let Some(path) = s.prefs_path() {
        card = card
            .child(ui::divider(k))
            .child(ui::label(k, "偏好文件"))
            .child(
                text(path)
                    .font(k.ty.text_xsmall)
                    .color(k.c.text_faint)
                    .wrap(),
            );
    }
    card
}
