//! TwinDesk-style Apps panel for Device Sync.
//! Displays installed Android apps received via `ModuleSync("apps", "list", ...)`.

use std::sync::{Mutex, OnceLock};

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::*;

use crate::t;
use crate::theme::{self, Palette};

use super::device_sync_page::card;
use super::view::ServicesView;
use super::widgets;

#[derive(Clone, Debug, serde::Deserialize)]
pub struct PhoneApp {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub package: String,
}

fn store() -> &'static Mutex<Vec<PhoneApp>> {
    static STORE: OnceLock<Mutex<Vec<PhoneApp>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(Vec::new()))
}

/// Handles an incoming `ModuleSync` message for the `"apps"` module.
pub fn handle_module_sync(kind: &str, payload: serde_json::Value) {
    if kind != "list" {
        return;
    }
    if let Ok(apps) = serde_json::from_value::<Vec<PhoneApp>>(payload) {
        if let Ok(mut list) = store().lock() {
            *list = apps;
        }
    }
}

pub fn render(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let target = view.device_sync_ui.selected.clone().unwrap_or_default();
    let connected = view.device_sync.is_connected(&target);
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
            .child(Icon::new(L::Grid2x2).size(px(28.)).text_color(p.text_tertiary))
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("No apps loaded"))
            .child(div().text_xs().text_color(p.text_secondary).child(if connected {
                "Waiting for installed apps list from phone.".to_string()
            } else {
                t!("Connect to the device first").to_string()
            }))
            .into_any_element()
    } else {
        let mut list = v_flex()
            .id("ds-apps-scroll")
            .flex_1()
            .min_h_0()
            .p_2()
            .gap_1()
            .overflow_y_scroll()
            .rounded(theme::RADIUS_SM)
            .border_1()
            .border_color(p.border)
            .bg(p.content_bg);

        for (idx, app) in items.iter().enumerate() {
            list = list.child(
                h_flex()
                    .id(("ds-app", idx))
                    .h(px(30.))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .rounded(theme::RADIUS_SM)
                    .hover(|s| s.bg(p.hover))
                    .child(Icon::new(L::Grid2x2).size(px(13.)).flex_shrink_0().text_color(p.accent))
                    .child(div().flex_1().min_w_0().text_xs().font_weight(FontWeight::MEDIUM).truncate().child(app.label.clone()))
                    .child(div().text_xs().text_color(p.text_tertiary).truncate().child(app.package.clone())),
            );
        }
        list.into_any_element()
    };

    let end = widgets::icon_button("ds-apps-close", L::X, "Close", p)
        .on_click(cx.listener(|v, _, _, cx| v.device_sync_close(cx)))
        .into_any_element();

    card(L::Grid2x2, format!("Apps ({})", items.len()), Some(end), body, p)
        .flex_1()
        .min_h_0()
        .into_any_element()
}
