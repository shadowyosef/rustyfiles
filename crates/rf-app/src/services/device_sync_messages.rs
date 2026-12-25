//! TwinDesk-style Messages & Calls panel for Device Sync.
//! Displays SMS and call log entries received via `ModuleSync("messages"|"calls", "list", ...)`.

use std::sync::{Mutex, OnceLock};

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::*;

use crate::theme::{self, Palette};

use super::device_sync_page::card;
use super::view::ServicesView;
use super::widgets;

#[derive(Clone, Debug, serde::Deserialize)]
pub struct MessageEntry {
    #[serde(default)]
    pub sender: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub time: String,
}

#[derive(Clone, Debug, serde::Deserialize)]
pub struct CallEntry {
    #[serde(default)]
    pub number: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub time: String,
}

#[derive(Default)]
struct State {
    messages: Vec<MessageEntry>,
    calls: Vec<CallEntry>,
}

fn store() -> &'static Mutex<State> {
    static STORE: OnceLock<Mutex<State>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(State::default()))
}

pub fn handle_module_sync(module: &str, kind: &str, payload: serde_json::Value) {
    if kind != "list" {
        return;
    }
    let Ok(mut s) = store().lock() else { return };
    if module == "messages" {
        if let Ok(list) = serde_json::from_value::<Vec<MessageEntry>>(payload) {
            s.messages = list;
        }
    } else if module == "calls" {
        if let Ok(list) = serde_json::from_value::<Vec<CallEntry>>(payload) {
            s.calls = list;
        }
    }
}

pub fn render(_view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let (messages, calls) = store()
        .lock()
        .map(|s| (s.messages.clone(), s.calls.clone()))
        .unwrap_or_default();

    let body: AnyElement = if messages.is_empty() && calls.is_empty() {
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
            .child(Icon::new(L::MessageSquare).size(px(28.)).text_color(p.text_tertiary))
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("Messages & Calls"))
            .child(div().text_xs().text_color(p.text_secondary).child("Requires READ_SMS / READ_CALL_LOG permission on Android."))
            .into_any_element()
    } else {
        let mut list = v_flex()
            .id("ds-msg-scroll")
            .flex_1()
            .min_h_0()
            .p_2()
            .gap_1()
            .overflow_y_scroll()
            .rounded(theme::RADIUS_SM)
            .border_1()
            .border_color(p.border)
            .bg(p.content_bg);
        for (i, m) in messages.iter().enumerate() {
            list = list.child(
                h_flex()
                    .id(("ds-sms", i))
                    .h(px(30.))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .rounded(theme::RADIUS_SM)
                    .child(Icon::new(L::MessageSquare).size(px(13.)).flex_shrink_0().text_color(p.accent))
                    .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).child(m.sender.clone()))
                    .child(div().flex_1().min_w_0().text_xs().text_color(p.text_secondary).truncate().child(m.body.clone()))
                    .child(div().text_xs().text_color(p.text_tertiary).child(m.time.clone())),
            );
        }
        for (i, c) in calls.iter().enumerate() {
            list = list.child(
                h_flex()
                    .id(("ds-call", i))
                    .h(px(30.))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .rounded(theme::RADIUS_SM)
                    .child(Icon::new(L::Phone).size(px(13.)).flex_shrink_0().text_color(p.text_tertiary))
                    .child(div().flex_1().min_w_0().text_xs().truncate().child(c.number.clone()))
                    .child(div().text_xs().text_color(p.text_secondary).child(c.kind.clone()))
                    .child(div().text_xs().text_color(p.text_tertiary).child(c.time.clone())),
            );
        }
        list.into_any_element()
    };

    let end = widgets::icon_button("ds-msg-close", L::X, "Close", p)
        .on_click(cx.listener(|v, _, _, cx| v.device_sync_close(cx)))
        .into_any_element();

    card(L::MessageSquare, "Messages & Calls".to_string(), Some(end), body, p)
        .flex_1()
        .min_h_0()
        .into_any_element()
}
