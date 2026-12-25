//! One device's control screen: a compact bar (who the device is, what it
//! announced, and its actions), the row of its functions, and the open
//! function's panel under them. The page itself does not scroll: the bar and
//! the functions stay, the panel takes the rest of the height.

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rf_device_sync::DeviceInfo;

use crate::t;
use crate::theme::{self, Palette};

use super::device_sync_clipboard;
use super::device_sync_info::{battery_text, network_text, permission_text, storage_text, uptime_of};
use super::device_sync_page::ControlPanel;
use super::device_sync_storage;
use super::view::ServicesView;
use super::widgets;

pub fn render(view: &mut ServicesView, target: &str, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let panel = view.device_sync_ui.panel;
    // Any open function panel can take the whole page: the compact bar hides.
    if view.device_sync_ui.storage_full && panel != ControlPanel::Cards {
        let content = render_panel(view, panel, p, cx);
        if panel == ControlPanel::Storage || panel == ControlPanel::Photos {
            return content;
        }
        return v_flex()
            .flex_1()
            .min_h_0()
            .gap_2()
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(panel_title(panel)))
                    .child(
                        widgets::icon_button("ds-panel-exit-full", L::Minimize2, "Exit fullscreen", p)
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.device_sync_ui.storage_full = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(content)
            .into_any_element();
    }
    let info = view.device_sync.client_info(target);
    let name = info
        .as_ref()
        .map(|i| i.model.clone())
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| view.device_sync_ui.target_name(target));
    let connected = view.device_sync.is_connected(target);
    let pending = view.device_sync_ui.pending.as_deref() == Some(target);
    let paired = view.device_sync_ui.peers.iter().any(|device| device.address == target);
    let nearby = view.device_sync_ui.nearby.iter().any(|peer| peer.device == target);
    let pairing = view.device_sync_ui.pairing.clone();

    let mut body = v_flex().flex_1().min_h_0().gap_3();

    // ---- the device bar: who it is, what it is, and what can be done ----
    let mut actions = h_flex().gap_1().items_center();
    if paired && connected {
        actions = actions.child(
            widgets::button("ds-device-disconnect", t!("Disconnect"), false, p)
                .on_click(cx.listener(|v, _, _, cx| v.device_sync_disconnect_selected(cx))),
        );
    } else if paired {
        actions = actions.child(
            widgets::button("ds-device-connect", t!("Connect"), false, p).on_click(cx.listener(|v, _, _, cx| v.device_sync_connect_selected(cx))),
        );
    } else if !connected && nearby {
        let device = target.to_string();
        actions = actions.child(
            widgets::button("ds-device-pair", t!("Pair"), false, p)
                .on_click(cx.listener(move |v, _, window, cx| v.device_sync_pair_nearby(device.clone(), window, cx))),
        );
    }
    let identity = h_flex()
        .gap_2()
        .items_center()
        .child(widgets::icon_button("ds-back", L::ArrowLeft, "Back", p).on_click(cx.listener(|v, _, _, cx| v.device_sync_back(cx))))
        .child(
            div()
                .size(px(30.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(8.))
                .bg(p.accent.opacity(0.14))
                .child(Icon::new(L::Monitor).size(px(16.)).text_color(p.accent)),
        )
        .child(
            v_flex()
                .min_w_0()
                .gap_0p5()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().min_w_0().truncate().text_lg().font_weight(FontWeight::SEMIBOLD).child(name.clone()))
                        .child(connection_pill(connected, p)),
                )
                .child(div().text_xs().text_color(p.text_tertiary).truncate().child(target.to_string())),
        )
        .child(div().flex_1())
        .child(actions);
    let device_card = v_flex()
        .flex_shrink_0()
        .max_w(px(340.))
        .min_w(px(230.))
        .p_2()
        .gap_1()
        .rounded(theme::RADIUS)
        .border_1()
        .border_color(p.border)
        .bg(p.tile_bg)
        .child(identity)
        .when_some(info.as_ref(), |column, info| column.child(info_strip(info, p)))
        .when(pending, |column| {
            column.child(div().text_xs().text_color(p.text_secondary).child(t!("Waiting for the device to connect...")))
        });
    let fn_card = v_flex()
        .flex_1()
        .min_w_0()
        .justify_center()
        .rounded(theme::RADIUS)
        .border_1()
        .border_color(p.border)
        .bg(p.tile_bg)
        .child(functions(panel, connected, p, cx));
    let bar = h_flex()
        .flex_shrink_0()
        .gap_2()
        .items_stretch()
        .child(device_card)
        .child(fn_card);
    body = body.child(bar);

    // A pairing waiting for an answer is the one thing that stops everything.
    if let Some(pair) = pairing {
        let name = pair.name.clone();
        body = body.child(
            h_flex()
                .id("ds-approval")
                .flex_shrink_0()
                .gap_2()
                .items_center()
                .p_3()
                .rounded(theme::RADIUS)
                .border_1()
                .border_color(p.accent)
                .bg(p.accent.opacity(0.08))
                .child(Icon::new(L::ShieldAlert).size(px(16.)).flex_shrink_0().text_color(p.accent))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_sm().child(format!("{} {name}", t!("Pairing request from"))))
                        .child(div().text_xs().text_color(p.text_secondary).child(pair.code.clone())),
                )
                .child(
                    widgets::button("ds-approval-yes", t!("Approve"), true, p)
                        .on_click(cx.listener(|v, _, _, cx| v.device_sync_pair_answer(true, cx))),
                )
                .child(
                    widgets::button("ds-approval-no", t!("Reject"), false, p)
                        .on_click(cx.listener(|v, _, _, cx| v.device_sync_pair_answer(false, cx))),
                ),
        );
    }

    // ---- the open function's work, in the rest of the page ----
    if panel == ControlPanel::Cards {
        body = body.child(
            v_flex()
                .id("ds-cards")
                .flex_1()
                .min_h_0()
                .items_center()
                .justify_center()
                .child(widgets::empty_state(t!("Select a function above to open it."), p)),
        );
    } else {
        body = body.child(render_panel(view, panel, p, cx));
    }
    if let Some(bar) = super::device_sync_transfers::render(view, p, cx) {
        body = body.child(bar);
    }
    body.into_any_element()
}

fn render_panel(view: &mut ServicesView, panel: ControlPanel, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    match panel {
        ControlPanel::Cards => div().into_any_element(),
        ControlPanel::Storage => device_sync_storage::render(view, p, cx),
        ControlPanel::Clipboard => device_sync_clipboard::render(view, p, cx),
        ControlPanel::Photos => super::device_sync_photos::render(view, p, cx),
        ControlPanel::Notifications => super::device_sync_notifications::render(view, p, cx),
        ControlPanel::Activity => super::device_sync_activity::render(view, p, cx),
        ControlPanel::Apps => super::device_sync_apps::render(view, p, cx),
        ControlPanel::Messages => super::device_sync_messages::render(view, p, cx),
        ControlPanel::Screen => super::device_sync_screen::render(view, p, cx),
    }
}

fn panel_title(panel: ControlPanel) -> String {
    match panel {
        ControlPanel::Cards => String::new(),
        ControlPanel::Storage => t!("Storage").to_string(),
        ControlPanel::Clipboard => t!("Clipboard").to_string(),
        ControlPanel::Photos => "Photos".to_string(),
        ControlPanel::Notifications => t!("Notifications").to_string(),
        ControlPanel::Activity => "Activity".to_string(),
        ControlPanel::Apps => t!("Apps").to_string(),
        ControlPanel::Messages => "Messages".to_string(),
        ControlPanel::Screen => t!("Screen").to_string(),
    }
}

/// The green (or grey) dot and whether the device is on the other end now.
fn connection_pill(connected: bool, p: &Palette) -> impl IntoElement {
    h_flex()
        .gap_1p5()
        .items_center()
        .flex_shrink_0()
        .child(div().size(px(8.)).rounded_full().bg(if connected { widgets::running_green() } else { rgb(0xef4444).into() }))
        .child(div().text_xs().text_color(p.text_secondary).child(if connected { t!("Connected") } else { t!("Not connected") }))
}

/// Compact inline telemetry pills: Battery, Storage, Network, Uptime.
fn info_strip(info: &DeviceInfo, p: &Palette) -> AnyElement {
    let battery_icon = if info.charging { L::BatteryCharging } else { L::BatteryMedium };
    let pills = [
        (battery_icon, battery_text(info)),
        (L::HardDrive, storage_text(info)),
        (L::Wifi, network_text(info)),
        (L::Clock, uptime_of(info)),
    ];
    let mut row = h_flex().gap_1p5().flex_wrap().items_center();
    for (icon, value) in pills {
        row = row.child(
            h_flex()
                .gap_1()
                .items_center()
                .px_1p5()
                .py_0p5()
                .rounded(theme::RADIUS_SM)
                .border_1()
                .border_color(p.border)
                .bg(p.content_bg)
                .child(Icon::new(icon).size(px(11.)).flex_shrink_0().text_color(p.accent))
                .child(div().text_xs().text_color(p.text_secondary).truncate().child(value)),
        );
    }
    let perms = div()
        .text_xs()
        .text_color(p.text_tertiary)
        .truncate()
        .child(permission_text(info));
    v_flex().gap_1().child(row).child(perms).into_any_element()
}

/// The functions of the device, as one row of chips at the bar's bottom.
fn functions(panel: ControlPanel, connected: bool, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    h_flex()
        .px_3()
        .py_2()
        .gap_1()
        .items_center()
        .flex_wrap()
        .child(
            function_chip("ds-fn-storage", L::FolderOpen, t!("Storage").to_string(), panel == ControlPanel::Storage, connected, false, p)
                .when(connected, |chip| chip.on_click(cx.listener(|v, _, _, cx| v.device_sync_storage_panel(cx)))),
        )
        .child(
            function_chip("ds-fn-clipboard", L::ClipboardCopy, t!("Clipboard").to_string(), panel == ControlPanel::Clipboard, connected, false, p)
                .when(connected, |chip| chip.on_click(cx.listener(|v, _, _, cx| v.device_sync_clipboard_panel(cx)))),
        )
        .child(
            function_chip("ds-fn-photos", L::Image, "Photos".to_string(), panel == ControlPanel::Photos, connected, false, p)
                .when(connected, |chip| chip.on_click(cx.listener(|v, _, _, cx| v.device_sync_photos_panel(cx)))),
        )
        .child(
            function_chip("ds-fn-notifications", L::Bell, t!("Notifications").to_string(), panel == ControlPanel::Notifications, connected, false, p)
                .when(connected, |chip| chip.on_click(cx.listener(|v, _, _, cx| v.device_sync_notifications_panel(cx)))),
        )
        .child(
            function_chip("ds-fn-activity", L::Clock, "Activity".to_string(), panel == ControlPanel::Activity, true, false, p)
                .on_click(cx.listener(|v, _, _, cx| v.device_sync_activity_panel(cx))),
        )
        .child(
            function_chip("ds-fn-ring", L::Volume2, t!("Ring").to_string(), false, connected, false, p)
                .when(connected, |chip| chip.on_click(cx.listener(|v, _, _, cx| v.device_sync_ring(cx)))),
        )
        .child(
            function_chip("ds-fn-screen", L::Projector, t!("Screen").to_string(), panel == ControlPanel::Screen, connected, false, p)
                .when(connected, |chip| chip.on_click(cx.listener(|v, _, _, cx| v.device_sync_screen_panel(cx)))),
        )
        .child(
            function_chip("ds-fn-messages", L::MessageSquare, "Messages".to_string(), panel == ControlPanel::Messages, connected, false, p)
                .when(connected, |chip| chip.on_click(cx.listener(|v, _, _, cx| v.device_sync_messages_panel(cx)))),
        )
        .child(
            function_chip("ds-fn-apps", L::Grid2x2, t!("Apps").to_string(), panel == ControlPanel::Apps, connected, false, p)
                .when(connected, |chip| chip.on_click(cx.listener(|v, _, _, cx| v.device_sync_apps_panel(cx)))),
        )
        .when(panel != ControlPanel::Cards, |row| {
            row.child(div().flex_1()).child(
                widgets::icon_button("ds-panel-full", L::Maximize2, "Fullscreen", p)
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.device_sync_ui.storage_full = !v.device_sync_ui.storage_full;
                        cx.notify();
                    })),
            )
        })
        .into_any_element()
}

/// One function: its icon, its name, and whether it opens, is open, or is
/// still to come.
pub(super) fn function_chip(id: &'static str, icon: L, title: String, active: bool, ready: bool, soon: bool, p: &Palette) -> Stateful<Div> {
    let (bg, fg, icon_color) = if active {
        (p.accent, p.accent_text, p.accent_text)
    } else {
        (p.tile_bg, p.text, p.accent)
    };
    div()
        .id(id)
        .h(px(30.))
        .flex_shrink_0()
        .px_3()
        .gap_1p5()
        .flex()
        .items_center()
        .rounded(theme::RADIUS_SM)
        .border_1()
        .border_color(if active { p.accent } else { p.border })
        .bg(bg)
        .text_color(fg)
        .when(ready, |chip| chip.cursor_pointer().hover(move |style| style.bg(if active { p.accent } else { p.hover })))
        .when(!ready, |chip| chip.opacity(0.55))
        .child(Icon::new(icon).size(px(14.)).flex_shrink_0().text_color(icon_color))
        .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(title))
        .when(soon, |chip| chip.child(div().text_xs().text_color(p.text_tertiary).child(t!("Soon"))))
}
