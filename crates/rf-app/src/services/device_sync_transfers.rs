//! Persistent Transfer Bar for Device Sync (covers Storage & Photos).
//! Rendered at the bottom of `device_sync_control.rs` across all panels.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::prompt::{self, Button, Kind};
use crate::theme::{self, Palette};

use super::view::ServicesView;
use super::widgets;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferStatus {
    Active,
    Paused,
    Done,
    Cancelled,
    Error,
}

#[derive(Clone, Debug)]
pub struct TransferItem {
    pub id: u64,
    pub name: String,
    pub total_bytes: u64,
    pub done_bytes: u64,
    pub speed_bps: u64,
    pub status: TransferStatus,
    pub dest_path: Option<PathBuf>,
}

impl TransferItem {
    pub fn percent(&self) -> u8 {
        if self.total_bytes == 0 {
            return if self.status == TransferStatus::Done { 100 } else { 0 };
        }
        ((self.done_bytes.saturating_mul(100)) / self.total_bytes).min(100) as u8
    }

    pub fn eta_text(&self) -> String {
        if self.status != TransferStatus::Active || self.speed_bps == 0 || self.done_bytes >= self.total_bytes {
            return match self.status {
                TransferStatus::Paused => "Paused".into(),
                TransferStatus::Done => "Done".into(),
                TransferStatus::Cancelled => "Cancelled".into(),
                TransferStatus::Error => "Error".into(),
                TransferStatus::Active => "--".into(),
            };
        }
        let rem = self.total_bytes.saturating_sub(self.done_bytes) / self.speed_bps.max(1);
        if rem < 60 {
            format!("{rem}s")
        } else {
            format!("{}m {}s", rem / 60, rem % 60)
        }
    }
}

#[derive(Default)]
struct TransferState {
    items: Vec<TransferItem>,
    expanded: bool,
    next_id: u64,
}

fn state() -> &'static Mutex<TransferState> {
    static STATE: OnceLock<Mutex<TransferState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(TransferState { next_id: 1, ..Default::default() }))
}

pub fn start_transfer(name: String, total_bytes: u64, dest_path: Option<PathBuf>) -> u64 {
    let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
    let id = s.next_id;
    s.next_id += 1;
    s.items.insert(0, TransferItem {
        id,
        name,
        total_bytes,
        done_bytes: 0,
        speed_bps: 0,
        status: TransferStatus::Active,
        dest_path,
    });
    id
}

pub fn update_transfer(id: u64, done_bytes: u64, speed_bps: u64, status: TransferStatus) {
    let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(it) = s.items.iter_mut().find(|i| i.id == id) {
        it.done_bytes = done_bytes;
        it.speed_bps = speed_bps;
        it.status = status;
    }
}

pub fn render(_view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> Option<AnyElement> {
    let (items, expanded) = {
        let s = state().lock().unwrap_or_else(|e| e.into_inner());
        (s.items.clone(), s.expanded)
    };

    let active_count = items.iter().filter(|i| i.status == TransferStatus::Active).count();
    let head_item = items.first().cloned();

    let mut header = h_flex()
        .gap_2()
        .items_center()
        .child(Icon::new(L::ArrowDownUp).size(px(14.)).text_color(p.accent));

    if let Some(ref head) = head_item {
        header = header
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .truncate()
                    .child(if active_count > 1 {
                        format!("{} ({active_count} active)", head.name)
                    } else {
                        head.name.clone()
                    }),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(format!("{}% · {}", head.percent(), head.eta_text())),
            )
            .when(head.status == TransferStatus::Active || head.status == TransferStatus::Paused, |r| {
                let id = head.id;
                let paused = head.status == TransferStatus::Paused;
                r.child(
                    widgets::icon_button(
                        "ds-tr-pause",
                        if paused { L::Play } else { L::Pause },
                        if paused { "Resume" } else { "Pause" },
                        p,
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        if let Ok(mut s) = state().lock() {
                            if let Some(it) = s.items.iter_mut().find(|i| i.id == id) {
                                it.status = if paused { TransferStatus::Active } else { TransferStatus::Paused };
                            }
                        }
                        cx.notify();
                    })),
                )
                .child(
                    widgets::icon_button("ds-tr-cancel", L::X, "Cancel", p).on_click(cx.listener(move |_, _, _, cx| {
                        if let Ok(mut s) = state().lock() {
                            if let Some(it) = s.items.iter_mut().find(|i| i.id == id) {
                                it.status = TransferStatus::Cancelled;
                            }
                        }
                        cx.notify();
                    })),
                )
            });
    } else {
        header = header
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child("No active transfers"),
            );
    }

    header = header
        .child(
            widgets::icon_button(
                "ds-tr-expand",
                if expanded { L::ChevronDown } else { L::ChevronUp },
                if expanded { "Collapse" } else { "Expand" },
                p,
            )
            .on_click(cx.listener(|_, _, _, cx| {
                if let Ok(mut s) = state().lock() {
                    s.expanded = !s.expanded;
                }
                cx.notify();
            })),
        )
        .when(!items.is_empty(), |r| {
            r.child(
                widgets::icon_button("ds-tr-clear", L::Trash, "Clear history", p).on_click(cx.listener(|_, _, window, cx| {
                    let rx = prompt::ask(
                        "Clear transfer history?",
                        "Delete downloaded files from disk too? (Cancel to keep files, or close)".to_string(),
                        window,
                        cx,
                    );
                    cx.spawn(async move |_this, _cx| {
                        if let Ok(delete_files) = rx.await {
                            if let Ok(mut s) = state().lock() {
                                if delete_files {
                                    for it in s.items.iter().filter(|i| i.status != TransferStatus::Active) {
                                        if let Some(path) = &it.dest_path {
                                            let _ = std::fs::remove_file(path);
                                        }
                                    }
                                }
                                s.items.retain(|i| i.status == TransferStatus::Active);
                            }
                        }
                    })
                    .detach();
                })),
            )
        });

    let mut bar = v_flex()
        .flex_shrink_0()
        .p_2()
        .gap_1p5()
        .rounded(theme::RADIUS_SM)
        .border_1()
        .border_color(p.border)
        .bg(p.card_bg)
        .child(header);

    if expanded {
        let mut list = v_flex().id("ds-tr-list").max_h(px(160.)).overflow_y_scroll().gap_1();
        if items.is_empty() {
            list = list.child(
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child("No transfers yet"),
            );
        }
        for (idx, it) in items.iter().enumerate() {
            let id = it.id;
            let paused = it.status == TransferStatus::Paused;
            list = list.child(
                h_flex()
                    .id(("ds-tr-row", idx))
                    .px_2()
                    .py_1()
                    .gap_2()
                    .items_center()
                    .rounded(theme::RADIUS_SM)
                    .bg(p.content_bg)
                    .child(div().flex_1().min_w_0().text_xs().truncate().child(it.name.clone()))
                    .child(div().text_xs().text_color(p.text_secondary).child(format!("{}% · {}", it.percent(), it.eta_text())))
                    .when(it.status == TransferStatus::Active || it.status == TransferStatus::Paused, |r| {
                        r.child(
                            widgets::icon_button(("ds-tr-row-p", idx), if paused { L::Play } else { L::Pause }, "Toggle", p)
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    if let Ok(mut s) = state().lock() {
                                        if let Some(item) = s.items.iter_mut().find(|i| i.id == id) {
                                            item.status = if paused { TransferStatus::Active } else { TransferStatus::Paused };
                                        }
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        widgets::icon_button(("ds-tr-row-rm", idx), L::Trash, "Remove", p).on_click(cx.listener(move |_, _, _, cx| {
                            if let Ok(mut s) = state().lock() {
                                s.items.retain(|i| i.id != id);
                            }
                            cx.notify();
                        })),
                    ),
            );
        }
        bar = bar.child(list);
    }

    Some(bar.into_any_element())
}
