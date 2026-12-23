//! One device's control screen: its card and info, the services it offers
//! (storage, clipboard, and the ones still to come), a waiting approval, and
//! this device's own settings under it. Everything is view state over the
//! runtime's connections.

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::t;
use crate::theme::{self, Palette};

use super::device_sync_clipboard;
use super::device_sync_info;
use super::device_sync_page::{card, ControlPanel};
use super::device_sync_storage;
use super::view::ServicesView;
use super::widgets;

pub fn render(view: &mut ServicesView, target: &str, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let name = view.device_sync_ui.target_name(target);
    let connected = view.device_sync.is_connected(target);
    let pending = view.device_sync_ui.pending.as_deref() == Some(target);
    let info = view.device_sync.client_info(target);
    let paired = view.device_sync_ui.peers.iter().any(|device| device.address == target);
    let nearby = view.device_sync_ui.nearby.iter().any(|peer| peer.device == target);
    let panel = view.device_sync_ui.panel;
    let pairing = view.device_sync_ui.pairing.clone();

    let mut body = v_flex().gap_3();
    body = body.child(
        h_flex()
            .gap_2()
            .items_center()
            .child(widgets::icon_button("ds-back", L::ArrowLeft, "Back", p).on_click(cx.listener(|v, _, _, cx| v.device_sync_back(cx))))
            .child(Icon::new(L::Monitor).size(px(18.)).flex_shrink_0().text_color(p.accent))
            .child(div().min_w_0().text_lg().font_weight(FontWeight::SEMIBOLD).truncate().child(name.clone()))
            .child(div().flex_1())
            .child(if connected {
                widgets::connected_status(&name, p).into_any_element()
            } else {
                widgets::status(false, p).into_any_element()
            })
            .when(paired && connected, |row| {
                row.child(
                    widgets::button("ds-device-disconnect", t!("Disconnect"), false, p)
                        .on_click(cx.listener(|v, _, _, cx| v.device_sync_disconnect_selected(cx))),
                )
            })
            .when(paired && !connected, |row| {
                row.child(
                    widgets::button("ds-device-connect", t!("Connect"), false, p)
                        .on_click(cx.listener(|v, _, _, cx| v.device_sync_connect_selected(cx))),
                )
            })
            .when(!paired && !connected && nearby, |row| {
                let device = target.to_string();
                row.child(
                    widgets::button("ds-device-pair", t!("Pair"), false, p)
                        .on_click(cx.listener(move |v, _, window, cx| v.device_sync_pair_nearby(device.clone(), window, cx))),
                )
            })
            .when(!paired && !connected, |row| {
                row.child(
                    widgets::button("ds-device-add", t!("Connect a device"), false, p)
                        .on_click(cx.listener(|v, _, window, cx| v.device_sync_add(window, cx))),
                )
            }),
    );

    // A pairing waiting for an answer is the one thing that stops everything.
    if let Some(pair) = pairing {
        let name = pair.name.clone();
        body = body.child(
            h_flex()
                .id("ds-approval")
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

    let mut device_card = v_flex()
        .gap_2()
        .child(div().text_xs().text_color(p.text_tertiary).truncate().child(target.to_string()))
        .child(div().text_xs().text_color(p.text_secondary).child(if connected { t!("Connected") } else { t!("Not connected") }));
    if let Some(info) = info {
        device_card = device_card.child(device_sync_info::block(&info, p));
    }
    if pending {
        device_card = device_card.child(div().text_xs().text_color(p.text_secondary).child(t!("Waiting for the device to connect...")));
    }
    body = body.child(card(L::Monitor, name, None, device_card.into_any_element(), p));

    let mut grid = h_flex().gap_2().flex_wrap();
    grid = grid
        .child(
            service_card("ds-svc-storage", L::FolderOpen, t!("Storage").to_string(), t!("Files between this PC and the device").to_string(), connected, false, p)
                .when(connected, |card| card.on_click(cx.listener(|v, _, _, cx| v.device_sync_storage_panel(cx)))),
        )
        .child(
            service_card("ds-svc-clipboard", L::ClipboardCopy, t!("Clipboard").to_string(), t!("One history, both sides").to_string(), connected, false, p)
                .when(connected, |card| card.on_click(cx.listener(|v, _, _, cx| v.device_sync_clipboard_panel(cx)))),
        )
        .child(service_card(
            "ds-svc-notifications",
            L::Bell,
            t!("Notifications").to_string(),
            t!("The device's notices here").to_string(),
            false,
            true,
            p,
        ))
        .child(
            service_card("ds-svc-ring", L::Volume2, t!("Ring").to_string(), t!("Make the device ring").to_string(), connected, false, p)
                .when(connected, |card| card.on_click(cx.listener(|v, _, _, cx| v.device_sync_ring(cx)))),
        )
        .child(service_card("ds-svc-screen", L::Projector, t!("Screen").to_string(), t!("The device's screen here").to_string(), false, true, p))
        .child(service_card("ds-svc-apps", L::Grid2x2, t!("Apps").to_string(), t!("Its apps, managed here").to_string(), false, true, p));
    body = body.child(grid);

    if panel != ControlPanel::Cards {
        body = body.child(
            h_flex().child(
                widgets::button("ds-panel-back", t!("Back"), false, p).on_click(cx.listener(|v, _, _, cx| {
                    v.device_sync_ui.panel = ControlPanel::Cards;
                    cx.notify();
                })),
            ),
        );
    }
    match panel {
        ControlPanel::Cards => {}
        ControlPanel::Storage => body = body.child(device_sync_storage::render(view, p, cx)),
        ControlPanel::Clipboard => body = body.child(device_sync_clipboard::render(view, p, cx)),
    }

    // The settings under the device: what it may do here, and what is shared.
    body = body.child(super::device_sync_page::this_device(view, p, cx));
    body.into_any_element()
}

/// One service: its icon, what it is, and whether it can be opened yet.
fn service_card(id: &'static str, icon: L, title: String, note: String, ready: bool, soon: bool, p: &Palette) -> Stateful<Div> {
    v_flex()
        .id(id)
        .w(px(190.))
        .gap_1()
        .p_3()
        .rounded(theme::RADIUS)
        .border_1()
        .border_color(p.border)
        .bg(p.tile_bg)
        .when(ready, |card| card.cursor_pointer().hover(|style| style.bg(p.hover)))
        .when(!ready, |card| card.opacity(0.55))
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(Icon::new(icon).size(px(15.)).flex_shrink_0().text_color(p.accent))
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title)),
        )
        .child(div().text_xs().text_color(p.text_secondary).child(note))
        .when(soon, |card| card.child(div().text_xs().text_color(p.text_tertiary).child(t!("Soon"))))
}
