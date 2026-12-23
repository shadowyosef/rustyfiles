//! The Device Sync page's clipboard: one shared history with two tabs (this
//! device / the other device), and the last text pastable on either side.

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rf_device_sync::ClipboardText;

use crate::t;
use crate::theme::{self, Palette};

use super::device_sync_page::card;
use super::view::ServicesView;
use super::widgets;

/// What a history row may show: a sensitive text is never drawn.
fn shown_text(item: &ClipboardText) -> String {
    if item.sensitive { t!("Sensitive text (hidden)").to_string() } else { item.text.clone() }
}

pub fn render(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let history = view.device_sync_ui.history.clone();
    let target = view.device_sync_ui.selected.clone();
    let device = target.as_deref().map(|target| view.device_sync_ui.target_name(target));
    // The other device's tab needs a device: on the list the card is this device's.
    let remote = view.device_sync_ui.clipboard_remote && device.is_some();
    let last = history.first().cloned();

    let tab = |id: &'static str, label: String, on: bool, remote_tab: bool, cx: &mut Context<ServicesView>| {
        div()
            .id(id)
            .h(px(26.))
            .px_3()
            .flex()
            .items_center()
            .rounded(theme::RADIUS_SM)
            .text_xs()
            .cursor_pointer()
            .when(on, |tab| tab.bg(p.accent).text_color(p.accent_text))
            .when(!on, |tab| tab.text_color(p.text_secondary).hover(|style| style.bg(p.hover)))
            .child(label)
            .on_click(cx.listener(move |v, _, _, cx| v.device_sync_clipboard_tab(remote_tab, cx)))
    };

    let mut rows = v_flex().gap_1();
    if history.is_empty() {
        rows = rows.child(widgets::empty_state(t!("Nothing received yet."), p));
    }
    for (i, item) in history.into_iter().enumerate() {
        let text = item.text.clone();
        let action = widgets::button(("ds-clip-paste", i), if remote { t!("Send") } else { t!("Paste") }, false, p).on_click(
            cx.listener(move |v, _, _, cx| v.device_sync_clipboard_paste(text.clone(), remote, cx)),
        );
        rows = rows.child(
            h_flex()
                .id(("ds-clip", i))
                .min_h(px(32.))
                .gap_2()
                .items_center()
                .px_3()
                .py_1()
                .rounded(theme::RADIUS_SM)
                .bg(p.hover)
                .child(Icon::new(if item.sensitive { L::ShieldCheck } else { L::Copy }).size(px(13.)).flex_shrink_0().text_color(p.text_secondary))
                .child(div().flex_1().min_w_0().text_xs().truncate().child(shown_text(&item)))
                .child(action),
        );
    }

    let mut body = v_flex()
        .gap_2()
        .child(
            h_flex()
                .gap_1()
                .items_center()
                .child(tab("ds-clip-here", t!("This device").to_string(), !remote, false, cx))
                .when_some(device.clone(), |row, device| {
                    row.child(tab("ds-clip-remote", device, remote, true, cx))
                })
                .child(div().flex_1())
                .when(remote, |row| {
                    row.child(
                        widgets::button("ds-send-clip", t!("Send clipboard"), false, p)
                            .on_click(cx.listener(|v, _, _, cx| v.device_sync_send_clipboard(cx))),
                    )
                }),
        )
        .when_some(last, |body, item| {
            let text = item.text.clone();
            body.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .px_3()
                    .py_2()
                    .rounded(theme::RADIUS_SM)
                    .border_1()
                    .border_color(p.border)
                    .child(div().text_xs().text_color(p.text_tertiary).child(t!("Last")))
                    .child(div().flex_1().min_w_0().text_xs().truncate().child(shown_text(&item)))
                    .child(
                        widgets::button("ds-clip-last", t!("Paste"), true, p)
                            .on_click(cx.listener(move |v, _, _, cx| v.device_sync_clipboard_paste(text.clone(), remote, cx))),
                    ),
            )
        })
        .child(rows);
    if remote && device.is_none() {
        body = body.child(div().text_xs().text_color(p.text_secondary).child(t!("Connect to the device first")));
    }
    card(L::ClipboardCopy, t!("Clipboard").to_string(), None, body.into_any_element(), p)
}

impl ServicesView {
    /// Switches the clipboard card between this device and the other one.
    pub(super) fn device_sync_clipboard_tab(&mut self, remote: bool, cx: &mut Context<Self>) {
        self.device_sync_ui.clipboard_remote = remote;
        cx.notify();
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
        // Sent now: the once-a-second poll must not send the same text again.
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
