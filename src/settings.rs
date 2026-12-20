//! 设置页：外观（跟随系统 / 浅色 / 深色）与关于信息。

use rune::{El, Tx, col, text};
use rune_kit::{Callout, Kit, SegmentedControl};

use crate::icons;
use crate::plugins;
use crate::state::{AppState, VERSION};
use crate::theme::ThemeMode;
use crate::toast::ToastTimeout;
use crate::ui;

/// 设置页：外观、提示停留时间与关于信息。
pub fn page(s: &AppState, k: &Kit, compact: bool) -> El {
    col()
        .w_full()
        .max_w(720.0)
        .gap(ui::GAP_SECTION)
        .child(if compact {
            ui::page_caption(k, "外观与偏好")
        } else {
            ui::page_header(k, &icons::GEAR, "设置", "外观与偏好")
        })
        .child(appearance(s, k))
        .child(toast_timeout(s, k))
        .child(about(s, k))
}

fn appearance(s: &AppState, k: &Kit) -> El {
    let labels = ThemeMode::ALL.map(ThemeMode::label);
    let control = SegmentedControl::new(&labels, Some(s.theme.index()))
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

/// 提示停留时间：默认 3 秒；错误原因需要细读时选更长，或手动关闭。
fn toast_timeout(s: &AppState, k: &Kit) -> El {
    let labels = ToastTimeout::ALL.map(ToastTimeout::label);
    let mut control = SegmentedControl::new(&labels, Some(s.toasts.timeout().index()))
        .width(None)
        .on_pick(|s: &mut AppState, i, tx: &mut Tx| {
            s.set_toast_timeout(ToastTimeout::from_index(i), tx);
        });
    for (i, _) in ToastTimeout::ALL.iter().enumerate() {
        control = control.segment_key(i, format!("toast-timeout-{i}"));
    }
    let control = control.build(k).key("settings-toast-timeout");
    let caption = match s.toasts.timeout() {
        ToastTimeout::Secs3 => "3 秒后自动消失；鼠标悬停或键盘聚焦时暂停。",
        ToastTimeout::Secs10 => "10 秒后自动消失；适合需要细看的错误原因。",
        ToastTimeout::Secs30 => "30 秒后自动消失。",
        ToastTimeout::Manual => "不会自动消失，需要点提示右上角的 × 关闭。",
    };
    ui::card(k)
        .gap(12.0)
        .child(text("提示").font(k.ty.ui_medium).color(k.c.text_base))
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
    if !s.prefs_ok() {
        card = card.child(
            Callout::danger()
                .title("偏好没有写入")
                .description(
                    "界面改动可以正常使用，但退出后不会保留。请检查偏好文件所在目录的权限，或系统是否提供了可写的配置目录。",
                )
                .build(k),
        );
    }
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
