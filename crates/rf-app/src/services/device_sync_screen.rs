//! TwinDesk-style Screen Mirroring panel for Device Sync.
//! Provides a quick launcher for `scrcpy` (when installed) and status display.

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, v_flex};
use gpui_kit::*;

use crate::theme::{self, Palette};

use super::device_sync_page::card;
use super::view::ServicesView;
use super::widgets;

pub fn render(_view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let body = v_flex()
        .flex_1()
        .min_h_0()
        .p_4()
        .gap_3()
        .items_center()
        .justify_center()
        .rounded(theme::RADIUS_SM)
        .border_1()
        .border_color(p.border)
        .bg(p.content_bg)
        .child(Icon::new(L::Projector).size(px(32.)).text_color(p.accent))
        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("Screen Mirroring"))
        .child(div().text_xs().text_color(p.text_secondary).child("Launch scrcpy over ADB/Wi-Fi to mirror your Android screen."))
        .child(
            widgets::button("ds-screen-launch", "Launch scrcpy", true, p).on_click(cx.listener(|v, _, _, cx| {
                #[cfg(windows)]
                {
                    let res = std::process::Command::new("scrcpy").spawn();
                    match res {
                        Ok(_) => v.notice = Some("scrcpy launched".to_string()),
                        Err(e) => v.error = Some(format!("scrcpy not found: {e}")),
                    }
                }
                cx.notify();
            })),
        )
        .into_any_element();

    let end = widgets::icon_button("ds-screen-close", L::X, "Close", p)
        .on_click(cx.listener(|v, _, _, cx| v.device_sync_close(cx)))
        .into_any_element();

    card(L::Projector, "Screen".to_string(), Some(end), body, p)
        .flex_1()
        .min_h_0()
        .into_any_element()
}
