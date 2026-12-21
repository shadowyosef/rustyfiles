//! The Link service page: start/stop, the six-digit pairing code with its QR,
//! the device waiting for approval, and the trusted devices kept after pairing.
//! The protocol lives in `link_runtime` (Shadow Notch's `notch_link`).

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::*;

use crate::t;
use crate::theme::{self, Palette};

use super::view::ServicesView;
use super::widgets;

pub fn render(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let running = view.link.is_running();
    let mut body = v_flex().id("svc-link").flex_1().min_h_0().overflow_y_scroll().px_5().py_4().gap_2();
    body = body.child(
        h_flex()
            .gap_3()
            .items_center()
            .child(
                div()
                    .size(px(28.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.))
                    .bg(p.accent.opacity(0.14))
                    .child(Icon::new(L::Wifi).size(px(16.)).text_color(p.accent)),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(t!("Link")))
                    .child(div().text_xs().text_color(p.text_secondary).truncate().child(t!("Pair devices with rustyfiles"))),
            )
            .child(div().flex_1())
            .child(widgets::status(running, p))
            .child(
                widgets::button("link-toggle", if running { t!("Stop Link") } else { t!("Start Link") }, !running, p)
                    .on_click(cx.listener(|v, _, _, cx| v.toggle_link(cx))),
            ),
    );
    if let Some(error) = view.link.error() {
        body = body.child(div().text_xs().text_color(p.danger).child(error));
    }
    if !running {
        body = body.child(widgets::empty_state(t!("Link is stopped. Start it to pair a device."), p));
        return body.into_any_element();
    }
    if let Some(pending) = view.link.pending() {
        body = body.child(card(
            L::ShieldCheck,
            t!("A device wants to pair").to_string(),
            h_flex()
                .gap_3()
                .items_center()
                .child(Icon::new(L::Monitor).size(px(22.)).text_color(p.accent))
                .child(v_flex().min_w_0().child(div().text_sm().font_weight(FontWeight::MEDIUM).child(pending.name.clone())).child(div().text_xs().text_color(p.text_secondary).child(pending.platform.clone())))
                .child(div().flex_1())
                .child(widgets::button("link-approve", t!("Approve"), true, p).on_click(cx.listener(|v, _, _, cx| v.approve_link(true, cx))))
                .child(widgets::button("link-reject", t!("Reject"), false, p).on_click(cx.listener(|v, _, _, cx| v.approve_link(false, cx))))
                .into_any_element(),
            p,
        ));
    }
    let code = view.link.code();
    let qr = view.link_qr.clone();
    body = body.child(card(
        L::Wifi,
        t!("Pairing code").to_string(),
        h_flex()
            .gap_5()
            .items_start()
            .children(qr.map(|qr| div().p_2().rounded(theme::RADIUS_SM).bg(gpui_kit::rgb(0xff_ff_ff)).flex_shrink_0().child(img(qr).size(px(148.)))))
            .child(
                v_flex()
                    .gap_2()
                    .min_w_0()
                    .child(div().text_3xl().font_weight(FontWeight::SEMIBOLD).child(code))
                    .child(div().text_xs().text_color(p.text_secondary).child(t!("Scan this code with the Shadow Notch app on your phone.")))
                    .child(
                        h_flex().gap_2().child(
                            widgets::button("link-new-code", t!("New code"), false, p).on_click(cx.listener(|v, _, _, cx| v.new_link_code(cx))),
                        ),
                    ),
            )
            .into_any_element(),
        p,
    ));
    let nearby = view.link.nearby();
    let mut near = v_flex().gap_1();
    if nearby.is_empty() {
        near = near.child(widgets::empty_state(t!("No devices nearby yet. The other device announces itself while Link runs."), p));
    }
    for (i, device) in nearby.into_iter().enumerate() {
        let (host, port, name) = (device.host.clone(), device.port, device.name.clone());
        near = near.child(widgets::list_row(
            ("link-nearby", i),
            L::Wifi,
            device.name.clone(),
            Some(format!("{}:{} · {}", device.host, device.port, device.platform)),
            Some(
                widgets::button(("link-nearby-pair", i), t!("Pair"), false, p)
                    .on_click(cx.listener(move |v, _, window, cx| v.pair_nearby(host.clone(), port, name.clone(), window, cx)))
                    .into_any_element(),
            ),
            p,
        ));
    }
    body = body.child(card(L::Wifi, t!("Nearby devices").to_string(), near.into_any_element(), p));
    let relay = view.link.relay();
    body = body.child(card(
        L::Wifi,
        t!("Relay").to_string(),
        h_flex()
            .gap_2()
            .items_center()
            .child(div().flex_1().min_w_0().text_sm().truncate().child(if relay.is_empty() { t!("Not set (the local network only)").to_string() } else { relay.clone() }))
            .child(widgets::button("link-relay-set", t!("Change"), false, p).on_click(cx.listener(|v, _, window, cx| v.ask_relay(window, cx))))
            .into_any_element(),
        p,
    ));
    if let Some(frame) = view.last_frame.clone() {
        body = body.child(card(
            L::Monitor,
            t!("Screen from the device").to_string(),
            v_flex()
                .gap_2()
                .child(div().rounded(theme::RADIUS_SM).overflow_hidden().max_h(px(300.)).child(img(frame).w_full().object_fit(ObjectFit::Contain)))
                .child(widgets::button("link-frame-clear", t!("Hide"), false, p).on_click(cx.listener(|v, _, _, cx| v.clear_frame(cx))))
                .into_any_element(),
            p,
        ));
    }
    let peers = view.link.peers();
    let mut connected = v_flex().gap_1();
    if peers.is_empty() {
        connected = connected.child(widgets::empty_state(t!("No connected devices yet."), p));
    }
    for (i, peer) in peers.into_iter().enumerate() {
        let name = peer.name.clone();
        connected = connected.child(widgets::list_row(
            ("link-peer", i),
            L::Monitor,
            peer.name.clone(),
            Some(peer.platform.clone()),
            Some(
                widgets::icon_button(("link-peer-x", i), L::X, "Disconnect", p)
                    .on_click(cx.listener(move |v, _, _, cx| v.disconnect_link(name.clone(), cx)))
                    .into_any_element(),
            ),
            p,
        ));
    }
    body = body.child(card(L::Wifi, t!("Connected devices").to_string(), connected.into_any_element(), p));

    let share_clipboard = view.share_clipboard;
    body = body.child(card(
        L::Copy,
        t!("Clipboard").to_string(),
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(widgets::button("link-send-clip", t!("Send clipboard"), false, p).on_click(cx.listener(|v, _, _, cx| v.send_clipboard(cx))))
                    .child(widgets::button("link-send-file", t!("Send file"), false, p).on_click(cx.listener(|v, _, _, cx| v.send_file(cx)))),
            )
            .child(
                widgets::switch_row("link-recv-clip", share_clipboard, t!("Put received texts in the clipboard").to_string(), p)
                    .on_click(cx.listener(|v, _, _, cx| v.toggle_share_clipboard(cx))),
            )
            .into_any_element(),
        p,
    ));
    body = body.child(card(
        L::Monitor,
        t!("Media").to_string(),
        h_flex()
            .gap_2()
            .child(widgets::button("link-media-prev", t!("Previous"), false, p).on_click(cx.listener(|v, _, _, cx| v.send_media("prev", cx))))
            .child(widgets::button("link-media-play", t!("Play / Pause"), false, p).on_click(cx.listener(|v, _, _, cx| v.send_media("playpause", cx))))
            .child(widgets::button("link-media-next", t!("Next"), false, p).on_click(cx.listener(|v, _, _, cx| v.send_media("next", cx))))
            .into_any_element(),
        p,
    ));
    body = body.child(card(
        L::Monitor,
        t!("Phone").to_string(),
        h_flex()
            .gap_2()
            .child(widgets::button("link-call", t!("Call"), false, p).on_click(cx.listener(|v, _, window, cx| v.ask_call(window, cx))))
            .child(widgets::button("link-sms", t!("Send SMS"), false, p).on_click(cx.listener(|v, _, window, cx| v.ask_sms(window, cx))))
            .into_any_element(),
        p,
    ));
    let allow_input = view.allow_input;
    body = body.child(card(
        L::Monitor,
        t!("Remote control").to_string(),
        v_flex()
            .gap_2()
            .child(
                widgets::switch_row("link-input", allow_input, t!("Allow the connected device to move the pointer and type").to_string(), p)
                    .on_click(cx.listener(|v, _, _, cx| v.toggle_input(cx))),
            )
            .child(div().text_xs().text_color(p.danger).child(t!("Only turn this on for a device you trust: it can do anything you can.")))
            .into_any_element(),
        p,
    ));
    let modules = view.link.modules();
    if !modules.is_empty() {
        let mut rows = v_flex().gap_1();
        for (i, m) in modules.into_iter().enumerate() {
            let short: String = m.payload.to_string().chars().take(90).collect();
            rows = rows.child(
                h_flex()
                    .id(("link-module", i))
                    .h(px(28.))
                    .gap_2()
                    .items_center()
                    .px_2()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(m.module.clone()))
                    .child(div().text_xs().text_color(p.text_secondary).child(m.kind.clone()))
                    .child(div().flex_1())
                    .child(div().text_xs().text_color(p.text_tertiary).truncate().child(short)),
            );
        }
        body = body.child(card(L::Copy, t!("Modules").to_string(), rows.into_any_element(), p));
    }
    let trusted = view.link.trusted();
    let mut list = v_flex().gap_1();
    if trusted.is_empty() {
        list = list.child(widgets::empty_state(t!("No trusted devices yet."), p));
    }
    for (i, device) in trusted.into_iter().enumerate() {
        let key = device.key.clone();
        list = list.child(
            widgets::list_row(
                ("link-device", i),
                L::Monitor,
                device.name.clone(),
                Some(device.platform.clone()),
                Some(
                    widgets::icon_button(("link-device-x", i), L::X, "Remove", p)
                        .on_click(cx.listener(move |v, _, _, cx| v.remove_trusted(&key, cx)))
                        .into_any_element(),
                ),
                p,
            ),
        );
    }
    body = body.child(card(L::ShieldCheck, t!("Trusted devices").to_string(), list.into_any_element(), p));
    body.into_any_element()
}

fn card(icon: L, title: String, body: AnyElement, p: &Palette) -> AnyElement {    v_flex()
        .rounded(theme::RADIUS)
        .border_1()
        .border_color(p.border)
        .bg(p.tile_bg)
        .p_4()
        .gap_3()
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(Icon::new(icon).size(px(15.)).text_color(p.accent))
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title)),
        )
        .child(body)
        .into_any_element()
}
