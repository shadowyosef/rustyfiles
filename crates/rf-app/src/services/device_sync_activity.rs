//! Unified Activity Log panel for Device Sync.
//! Tracks recent transfers, clipboard pushes, rings, notifications, and connections.

use std::sync::{Mutex, OnceLock};

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::{self, Palette};

use super::device_sync_page::card;
use super::view::ServicesView;
use super::widgets;

#[derive(Clone, Debug)]
pub struct ActivityEntry {
    pub kind: String,
    pub title: String,
    pub detail: String,
}

fn store() -> &'static Mutex<Vec<ActivityEntry>> {
    static STORE: OnceLock<Mutex<Vec<ActivityEntry>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(Vec::new()))
}

/// Appends one entry to the top of the in-memory activity log (capped at 200).
pub fn record(kind: &str, title: &str, detail: &str) {
    let Ok(mut list) = store().lock() else { return };
    list.insert(
        0,
        ActivityEntry {
            kind: kind.to_string(),
            title: title.to_string(),
            detail: detail.to_string(),
        },
    );
    list.truncate(200);
}

fn icon_for(kind: &str) -> L {
    match kind {
        "ring" => L::Volume2,
        "notification" => L::Bell,
        "clipboard" => L::ClipboardCopy,
        "storage" => L::FolderOpen,
        "photos" => L::Image,
        "deck" => L::Command,
        _ => L::Activity,
    }
}

pub fn render(_view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let items = store().lock().map(|l| l.clone()).unwrap_or_default();

    let body: AnyElement = if items.is_empty() {
        v_flex()
            .flex_1()
            .min_h_0()
            .p_4()
            .gap_2()
            .items_center()
            .justify_center()
            .rounded(theme::RADIUS_SM)
            .border_1()
            .border_color(p.border)
            .bg(p.content_bg)
            .child(Icon::new(L::Clock).size(px(28.)).text_color(p.text_tertiary))
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("No activity yet"))
            .child(div().text_xs().text_color(p.text_secondary).child("Rings, notifications, photos, and deck actions appear here."))
            .into_any_element()
    } else {
        let mut list = v_flex()
            .id("ds-activity-scroll")
            .flex_1()
            .min_h_0()
            .p_2()
            .gap_1()
            .overflow_y_scroll()
            .rounded(theme::RADIUS_SM)
            .border_1()
            .border_color(p.border)
            .bg(p.content_bg);

        for (idx, a) in items.iter().enumerate() {
            list = list.child(
                h_flex()
                    .id(("ds-act", idx))
                    .h(px(30.))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .rounded(theme::RADIUS_SM)
                    .hover(|s| s.bg(p.hover))
                    .child(Icon::new(icon_for(&a.kind)).size(px(13.)).flex_shrink_0().text_color(p.accent))
                    .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(a.title.clone()))
                    .child(div().flex_1().min_w_0().text_xs().text_color(p.text_secondary).truncate().child(a.detail.clone())),
            );
        }
        list.into_any_element()
    };

    let end = h_flex()
        .gap_1()
        .items_center()
        .when(!items.is_empty(), |r| {
            r.child(widgets::icon_button("ds-act-clear", L::Trash, "Clear", p).on_click(cx.listener(|_, _, _, cx| {
                if let Ok(mut list) = store().lock() {
                    list.clear();
                }
                cx.notify();
            })))
        })
        .child(widgets::icon_button("ds-act-close", L::X, "Close", p).on_click(cx.listener(|v, _, _, cx| v.device_sync_close(cx))))
        .into_any_element();

    card(L::Clock, "Activity".to_string(), Some(end), body, p)
        .flex_1()
        .min_h_0()
        .into_any_element()
}
