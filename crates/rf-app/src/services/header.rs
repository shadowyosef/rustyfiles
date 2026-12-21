//! The Services page's header: what this is, the server's state, its address
//! (with copy), Start / Stop, Settings and Refresh.

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::*;

use crate::t;
use crate::theme::Palette;

use super::view::ServicesView;
use super::widgets;

pub fn render(view: &ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let running = view.runtime.is_running();
    let address = view.runtime.shown_address();
    let subtitle = format!("{} · {}", ServicesView::display_name(&view.service), t!("Files over the local network"));
    let toggle_label = if view.stopping {
        t!("Stopping...").to_string()
    } else if running {
        t!("Stop Server").to_string()
    } else {
        t!("Start Server").to_string()
    };
    let toggle = widgets::button("svc-toggle", toggle_label, !running, p)
        .on_click(cx.listener(|v, _, window, cx| v.toggle_server(window, cx)));
    let settings = widgets::icon_button("svc-settings", L::Settings, "Settings", p)
        .on_click(cx.listener(|v, _, window, cx| v.open_settings(window, cx)));
    let refresh = view.remote.is_none().then(|| {
        widgets::icon_button("svc-refresh", L::RefreshCw, "Refresh", p).on_click(cx.listener(|v, _, _, cx| {
            v.runtime.refresh_devices();
            v.devices = v.runtime.devices();
            cx.notify();
        }))
    });
    let copy = address.clone().map(|a| {
        widgets::icon_button("svc-copy", L::Copy, "Copy address", p).on_click(cx.listener(move |v, _, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(a.clone()));
            v.notice = Some(t!("Address copied").to_string());
            cx.notify();
        }))
    });
    let open = address.clone().map(|a| {
        widgets::icon_button("svc-open", L::Monitor, t!("Open in browser"), p).on_click(cx.listener(move |_, _, _, _| open_url(&a)))
    });
    let error = view.error.clone();
    let notice = view.notice.clone();
    v_flex()
        .gap_2()
        .px_5()
        .pt_4()
        .pb_3()
        .child(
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
                        .child(Icon::new(L::Server).size(px(16.)).text_color(p.accent)),
                )
                .child(v_flex().min_w_0().child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(t!("Services"))).child(div().text_xs().text_color(p.text_secondary).truncate().child(subtitle)))
                .child(div().flex_1())
                .child(widgets::status(running, p))
                .child(toggle)
                .child(settings)
                .children(refresh),
        )
        .children(address.map(|a| {
            h_flex()
                .gap_1()
                .items_center()
                .pl(px(40.))
                .child(div().text_sm().text_color(p.text_secondary).child(a))
                .children(copy)
                .children(open)
        }))
        .children(error.map(|e| div().pl(px(40.)).text_xs().text_color(p.danger).child(e)))
        .children(notice.map(|n| div().pl(px(40.)).text_xs().text_color(p.text_secondary).child(n)))
        .into_any_element()
}

/// Opens the share address in the user's browser (the page the phone sees, from this PC).
fn open_url(url: &str) {
    #[cfg(windows)]
    let _ = rf_win::shell::open(std::path::Path::new(url));
    #[cfg(not(windows))]
    let _ = url;
}
