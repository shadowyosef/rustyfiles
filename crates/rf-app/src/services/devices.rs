//! The devices running Web Share on this network, as the Services page lists
//! them. A click opens one (the sign-in first when it asks for it).

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::*;

use crate::t;
use crate::theme::Palette;

use super::view::ServicesView;
use super::widgets;

pub fn render(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let devices = view.devices.clone();
    let address = view.runtime.shown_address();
    let mut list = v_flex().id("svc-devices").flex_1().min_h_0().overflow_y_scroll().px_4().pb_6().gap_1();
    list = list.child(
        h_flex()
            .px_1()
            .pt_3()
            .pb_2()
            .gap_2()
            .items_center()
            .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(p.text_tertiary).child(t!("Available Devices")))
            .child(div().text_xs().text_color(p.text_tertiary).child(format!("({})", devices.len()))),
    );
    if devices.is_empty() {
        list = list.child(widgets::empty_state(
            t!("No devices found yet. Start the server on another device on this network, or refresh."),
            p,
        ));
    }
    for (i, device) in devices.into_iter().enumerate() {
        let note = match device.http_base() {
            Some(base) => format!("{} · {}", base.trim_start_matches("http://"), if device.read_only { t!("Read-only") } else { t!("Read and write") }),
            None => t!("No address yet").to_string(),
        };
        let end = device
            .auth
            .then(|| Icon::new(L::ShieldCheck).size(px(14.)).text_color(p.text_secondary).into_any_element());
        let target = device.clone();
        list = list.child(
            widgets::list_row(("svc-device", i), L::Monitor, device.name.clone(), Some(note), end, p)
                .on_click(cx.listener(move |v, _, window, cx| v.connect(target.clone(), window, cx))),
        );
    }
    if let Some(address) = address {
        list = list.child(div().px_1().pt_4().text_xs().text_color(p.text_secondary).child(format!("{} {address}", t!("Open on your phone:"))));
    }
    list.into_any_element()
}
