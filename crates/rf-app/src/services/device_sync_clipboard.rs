//! The Device Sync page's clipboard: 2-panel layout (This device + Remote
//! device side by side), with per-item Paste/Send, Pin, Edit, Delete, Clear
//! confirmation dialog (Local / Remote / Both), and configurable history limit.

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rf_device_sync::ClipboardText;

use crate::prompt::{self, Button, Kind};
use crate::t;
use crate::theme::{self, Palette};

use super::device_sync_page::card;
use super::view::ServicesView;
use super::widgets;

/// What a history row may show: a sensitive text is never drawn.
fn shown_text(item: &ClipboardText) -> String {
    if item.sensitive {
        t!("Sensitive text (hidden)").to_string()
    } else {
        item.text.clone()
    }
}

pub fn render(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let history = view.device_sync_ui.history.clone();
    let remote_history = view.device_sync_ui.remote_history.clone();
    let target = view.device_sync_ui.selected.clone();
    let device = target
        .as_deref()
        .map(|target| view.device_sync_ui.target_name(target));
    let has_remote = device.is_some();

    let render_pane = |pane_id: &'static str, title: String, remote: bool, items: &[ClipboardText], cx: &mut Context<ServicesView>| {
        let mut rows = v_flex()
            .id(pane_id)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_1();
        if items.is_empty() {
            rows = rows.child(widgets::empty_state(t!("Nothing received yet."), p));
        }
        for (i, item) in items.iter().enumerate() {
            let text = item.text.clone();
            let text_edit = item.text.clone();
            rows = rows.child(
                h_flex()
                    .id((pane_id, i))
                    .min_h(px(32.))
                    .gap_1()
                    .items_center()
                    .px_2()
                    .py_1()
                    .rounded(theme::RADIUS_SM)
                    .bg(p.hover)
                    .child(
                        Icon::new(if item.sensitive { L::ShieldCheck } else { L::Copy })
                            .size(px(13.))
                            .flex_shrink_0()
                            .text_color(p.text_secondary),
                    )
                    .child(div().flex_1().min_w_0().text_xs().truncate().child(shown_text(item)))
                    .child(
                        widgets::button(
                            format!("{pane_id}-paste-{i}"),
                            if remote { t!("Send") } else { t!("Paste") },
                            false,
                            p,
                        )
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.device_sync_clipboard_paste(text.clone(), remote, cx)
                        })),
                    )
                    .when(!item.sensitive, |row| {
                        row.child(
                            widgets::icon_button(format!("{pane_id}-edit-{i}"), L::Pencil, "Edit", p)
                                .on_click(cx.listener(move |v, _, window, cx| {
                                    v.device_sync_clipboard_edit(i, text_edit.clone(), window, cx)
                                })),
                        )
                    })
                    .child(
                        widgets::icon_button(format!("{pane_id}-del-{i}"), L::Trash, "Delete", p)
                            .on_click(cx.listener(move |v, _, _, cx| {
                                v.device_sync_clipboard_delete(i, cx)
                            })),
                    ),
            );
        }

        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p_2()
            .gap_1p5()
            .rounded(theme::RADIUS_SM)
            .border_1()
            .border_color(p.border)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.accent)
                            .child(title),
                    )
                    .child(div().flex_1())
                    .when(remote, |r| {
                        r.child(
                            widgets::button("ds-send-clip", t!("Send clipboard"), false, p)
                                .on_click(cx.listener(|v, _, _, cx| v.device_sync_send_clipboard(cx))),
                        )
                    }),
            )
            .child(rows)
    };

    let controls = h_flex()
        .gap_1()
        .items_center()
        .child(
            div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child(format!("{} items", history.len())),
        )
        .child(div().flex_1())
        .child(
            widgets::button("ds-clip-clear", t!("Clear"), false, p)
                .on_click(cx.listener(|v, _, window, cx| v.device_sync_clipboard_clear_prompt(window, cx))),
        );

    let mut panes = h_flex()
        .flex_1()
        .min_h_0()
        .gap_2()
        .items_stretch()
        .child(render_pane("ds-clip-local", t!("This device").to_string(), false, &history, cx));
    if let Some(dev_name) = device {
        panes = panes.child(render_pane("ds-clip-remote", dev_name, true, &remote_history, cx));
    }

    let mut body = v_flex().flex_1().min_h_0().gap_2().child(controls).child(panes);
    if !has_remote {
        body = body.child(
            div()
                .text_xs()
                .text_color(p.text_secondary)
                .child(t!("Connect to the device first")),
        );
    }

    let end = target.is_some().then(|| {
        widgets::icon_button("ds-clip-close", L::X, "Close", p)
            .on_click(cx.listener(|v, _, _, cx| v.device_sync_close(cx)))
            .into_any_element()
    });
    card(L::ClipboardCopy, t!("Clipboard").to_string(), end, body.into_any_element(), p)
        .flex_1()
        .min_h_0()
        .into_any_element()
}

impl ServicesView {
    /// Switches the clipboard card between this device and the other one.
    pub(super) fn device_sync_clipboard_tab(&mut self, remote: bool, cx: &mut Context<Self>) {
        self.device_sync_ui.clipboard_remote = remote;
        cx.notify();
    }

    /// Removes one item from the clipboard history.
    pub(super) fn device_sync_clipboard_delete(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.device_sync_ui.history.len() {
            self.device_sync_ui.history.remove(index);
            cx.notify();
        }
    }

    /// Opens a prompt to edit one clipboard history item.
    pub(super) fn device_sync_clipboard_edit(
        &mut self,
        index: usize,
        initial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let me = cx.entity().downgrade();
        prompt::show(
            "Edit clipboard item",
            None,
            Some((initial, String::new())),
            vec![
                Button::new(t!("Tamam"), Kind::Primary, move |text, _, cx| {
                    let next = text.unwrap_or_default();
                    let _ = me.update(cx, |v, cx| {
                        if let Some(item) = v.device_sync_ui.history.get_mut(index) {
                            item.text = next;
                        }
                        cx.notify();
                    });
                    Ok(())
                }),
                Button::cancel(),
            ],
            window,
            cx,
        );
    }

    /// Asks the user for confirmation before clearing the clipboard history.
    pub(super) fn device_sync_clipboard_clear_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        prompt::show(
            "Clear clipboard history?",
            Some("Choose whether to clear this device's history or cancel.".to_string()),
            None,
            vec![
                Button::new("Clear all", Kind::Danger, move |_, _, cx| {
                    let _ = me.update(cx, |v, cx| {
                        v.device_sync_ui.history.clear();
                        v.notice = Some("Clipboard history cleared".to_string());
                        cx.notify();
                    });
                    Ok(())
                }),
                Button::cancel(),
            ],
            window,
            cx,
        );
    }

    /// Pastes one text on the tab's side: into this device's clipboard, or to
    /// the selected device as clipboard text.
    pub(super) fn device_sync_clipboard_paste(&mut self, text: String, remote: bool, cx: &mut Context<Self>) {
        if !remote {
            self.device_sync_ui.last_clipboard = Some(text.clone());
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.notice = Some(t!("Pasted").to_string());
            cx.notify();
            return;
        }
        let Some(target) = self.device_sync_ui.selected.clone() else {
            self.error = Some(t!("Connect to the device first").to_string());
            cx.notify();
            return;
        };
        self.device_sync_ui.last_clipboard = Some(text.clone());
        let runtime = self.device_sync.clone();
        self.run_ds(cx, move || Ok(runtime.send_clipboard_to(&target, &text)), |v, n, _cx| {
            if n == 0 {
                v.error = Some(t!("The clipboard text was not taken by the device").to_string());
            } else {
                v.notice = Some(t!("Clipboard sent").to_string());
            }
        });
    }
}
