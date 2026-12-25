//! TwinDesk-style Notifications panel for Device Sync.
//! Receives phone notifications via `ModuleSync("notifications", "new", ...)`
//! with dismiss and clear-all controls.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::{self, Palette};

use super::device_sync_page::card;
use super::view::ServicesView;
use super::widgets;

#[derive(Clone, Debug, serde::Deserialize)]
pub struct PhoneNotification {
    pub id: String,
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub time: String,
}

fn store() -> &'static Mutex<Vec<PhoneNotification>> {
    static STORE: OnceLock<Mutex<Vec<PhoneNotification>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(Vec::new()))
}

static TOAST_ENABLED: AtomicBool = AtomicBool::new(true);

fn show_windows_toast(app: &str, title: &str, body: &str) {
    let heading = if title.is_empty() { app } else { title };
    let msg = if body.is_empty() { app } else { body };
    let h = heading.replace('\'', "''").replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let m = msg.replace('\'', "''").replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    std::thread::spawn(move || {
        let script = format!(
            "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null; \
             $t = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02); \
             $n = $t.GetElementsByTagName('text'); \
             $n.Item(0).AppendChild($t.CreateTextNode('{h}')) > $null; \
             $n.Item(1).AppendChild($t.CreateTextNode('{m}')) > $null; \
             [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('RustyFiles').Show([Windows.UI.Notifications.ToastNotification]::new($t));"
        );
        let _ = std::process::Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
            .output();
    });
}

/// Handles an incoming `ModuleSync` message for the `"notifications"` module.
pub fn handle_module_sync(kind: &str, payload: serde_json::Value) {
    let Ok(mut list) = store().lock() else { return };
    match kind {
        "new" => {
            if let Ok(item) = serde_json::from_value::<PhoneNotification>(payload) {
                if TOAST_ENABLED.load(Ordering::Relaxed) {
                    show_windows_toast(&item.app, &item.title, &item.text);
                }
                list.retain(|n| n.id != item.id);
                list.insert(0, item);
                list.truncate(100);
            }
        }
        "remove" => {
            if let Some(id) = payload["id"].as_str() {
                list.retain(|n| n.id != id);
            }
        }
        "clear" => list.clear(),
        _ => {}
    }
}

pub fn render(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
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
            .child(Icon::new(L::Bell).size(px(28.)).text_color(p.text_tertiary))
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("No notifications"))
            .child(div().text_xs().text_color(p.text_secondary).child("New phone notifications will appear here live."))
            .into_any_element()
    } else {
        let mut list = v_flex()
            .id("ds-notif-scroll")
            .flex_1()
            .min_h_0()
            .p_2()
            .gap_1()
            .overflow_y_scroll()
            .rounded(theme::RADIUS_SM)
            .border_1()
            .border_color(p.border)
            .bg(p.content_bg);

        for (idx, n) in items.iter().enumerate() {
            let id_remove = n.id.clone();
            list = list.child(
                h_flex()
                    .id(("ds-notif", idx))
                    .p_2()
                    .gap_2()
                    .items_start()
                    .rounded(theme::RADIUS_SM)
                    .border_1()
                    .border_color(p.border)
                    .bg(p.window_bg)
                    .child(Icon::new(L::Bell).size(px(14.)).flex_shrink_0().text_color(p.accent))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).truncate().child(if n.title.is_empty() { n.app.clone() } else { n.title.clone() }))
                                    .when(!n.app.is_empty() && !n.title.is_empty(), |r| {
                                        r.child(div().text_xs().text_color(p.text_tertiary).child(n.app.clone()))
                                    })
                                    .when(!n.time.is_empty(), |r| {
                                        r.child(div().text_xs().text_color(p.text_tertiary).child(n.time.clone()))
                                    }),
                            )
                            .when(!n.text.is_empty(), |r| {
                                r.child(div().text_xs().text_color(p.text_secondary).truncate().child(n.text.clone()))
                            }),
                    )
                    .child({
                        let id_reply = n.id.clone();
                        widgets::icon_button(("ds-notif-reply", idx), L::Reply, "Reply", p).on_click(cx.listener(
                            move |v, _, _, cx| {
                                let id_r = id_reply.clone();
                                if let Some(t) = v.device_sync_ui.selected.clone() {
                                    let rt = v.device_sync.clone();
                                    v.run_ds(
                                        cx,
                                        move || {
                                            rt.send_module_sync(
                                                &t,
                                                "notifications",
                                                "reply",
                                                serde_json::json!({ "id": id_r, "text": "👍" }),
                                            )
                                        },
                                        |_, _, _| {},
                                    );
                                }
                            },
                        ))
                    })
                    .child(
                        widgets::icon_button(("ds-notif-x", idx), L::X, "Dismiss", p).on_click(cx.listener(
                            move |v, _, _, cx| {
                                if let Ok(mut list) = store().lock() {
                                    list.retain(|item| item.id != id_remove);
                                }
                                if let Some(t) = v.device_sync_ui.selected.clone() {
                                    let rt = v.device_sync.clone();
                                    let id_d = id_remove.clone();
                                    v.run_ds(
                                        cx,
                                        move || rt.send_module_sync(&t, "notifications", "dismiss", serde_json::json!({ "id": id_d })),
                                        |_, _, _| {},
                                    );
                                }
                                cx.notify();
                            },
                        )),
                    ),
            );
        }
        list.into_any_element()
    };

    let toast_on = TOAST_ENABLED.load(Ordering::Relaxed);
    let end = h_flex()
        .gap_1()
        .items_center()
        .child(
            widgets::button(
                "ds-notif-toast",
                if toast_on { "Toast: On" } else { "Toast: Off" },
                toast_on,
                p,
            )
            .on_click(cx.listener(|_, _, _, cx| {
                let cur = TOAST_ENABLED.load(Ordering::Relaxed);
                TOAST_ENABLED.store(!cur, Ordering::Relaxed);
                cx.notify();
            })),
        )
        .when(!items.is_empty(), |r| {
            r.child(widgets::icon_button("ds-notif-clear", L::Trash, "Clear all", p).on_click(cx.listener(|_, _, _, cx| {
                if let Ok(mut list) = store().lock() {
                    list.clear();
                }
                cx.notify();
            })))
        })
        .child(widgets::icon_button("ds-notif-close", L::X, "Close", p).on_click(cx.listener(|v, _, _, cx| v.device_sync_close(cx))))
        .into_any_element();

    let _ = view;
    card(L::Bell, "Notifications".to_string(), Some(end), body, p)
        .flex_1()
        .min_h_0()
        .into_any_element()
}
