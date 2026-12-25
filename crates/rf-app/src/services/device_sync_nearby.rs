//! The Device Sync page's network cards and the pairing dialog: the devices
//! discovery hears, the trusted ones, and the code both screens compare.
//! Split from `device_sync_page` so each file keeps one job.

use std::collections::HashSet;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::prompt::{self, Button, Kind};
use crate::t;
use crate::theme::Palette;

use super::device_sync_info;
use super::device_sync_lan::PairingCode;
use super::device_sync_page::card;
use super::view::ServicesView;
use super::widgets;

/// The devices discovery hears right now, with a Pair button for the ones
/// trust does not know yet.
pub fn nearby(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let peers = view.device_sync_ui.nearby.clone();
    let trusted: HashSet<String> = view.device_sync_ui.trusted.iter().map(|peer| peer.device.clone()).collect();
    let pairing = view.device_sync_ui.pairing.is_some();
    let mut rows = v_flex().gap_1();
    if peers.is_empty() {
        rows = rows.child(widgets::empty_state(t!("No devices found on this network yet."), p));
    }
    for (i, peer) in peers.into_iter().enumerate() {
        let known = trusted.contains(&peer.device);
        let pair_device = peer.device.clone();
        let open_device = peer.device.clone();
        let end = if known {
            div().px_2().text_xs().text_color(p.text_secondary).child(t!("Trusted")).into_any_element()
        } else {
            widgets::button(("ds-near-pair", i), t!("Pair"), false, p)
                // One code at a time: the runtime also refuses a second.
                .when(pairing, |button| button.opacity(0.5))
                .on_click(cx.listener(move |v, _, window, cx| v.device_sync_pair_nearby(pair_device.clone(), window, cx)))
                .into_any_element()
        };
        let note = format!("{} · {}:{} · {}", peer.platform, peer.addr, peer.port, peer.fingerprint);
        rows = rows.child(
            widgets::list_row(("ds-near", i), L::Monitor, peer.name, Some(note), Some(end), p)
                .on_click(cx.listener(move |v, _, _, cx| v.device_sync_open_screen(open_device.clone(), cx))),
        );
    }
    card(L::Monitor, t!("Nearby devices").to_string(), None, rows.into_any_element(), p).into_any_element()
}

/// The devices mutual pairing saved, with Forget (it tells the device too).
pub fn trusted(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let peers = view.device_sync_ui.trusted.clone();
    let connected: HashSet<String> = view.device_sync_ui.auto_connected.iter().cloned().collect();
    let mut rows = v_flex().gap_1();
    if peers.is_empty() {
        rows = rows.child(widgets::empty_state(t!("No trusted devices yet. Pair one from the list above."), p));
    }
    for (i, peer) in peers.into_iter().enumerate() {
        let forget_device = peer.device.clone();
        let open_device = peer.device.clone();
        let name = if peer.name.trim().is_empty() { short_device(&peer.device) } else { peer.name.clone() };
        let is_connected = connected.contains(&peer.device);
        let note = format!(
            "{} · {}",
            peer.fingerprint,
            if is_connected { t!("Connected") } else { t!("Not connected") }
        );
        let mut end_row = gpui_kit::component::h_flex().gap_1().items_center();
        if !is_connected {
            let connect_device = peer.device.clone();
            end_row = end_row.child(
                widgets::button(("ds-trust-connect", i), t!("Connect"), true, p)
                    .on_click(cx.listener(move |v, _, _, cx| v.device_sync_open_screen(connect_device.clone(), cx))),
            );
        }
        let end = end_row.child(
            widgets::button(("ds-trust-forget", i), t!("Forget"), false, p)
                .on_click(cx.listener(move |v, _, _, cx| v.device_sync_forget_trusted(forget_device.clone(), cx))),
        );
        let info = view.device_sync.peer_info(&peer.device);
        let mut row = v_flex().gap_1().child(
            widgets::list_row(("ds-trust", i), L::ShieldCheck, name, Some(note), Some(end.into_any_element()), p)
                .on_click(cx.listener(move |v, _, _, cx| v.device_sync_open_screen(open_device.clone(), cx))),
        );
        if let Some(info) = info {
            row = row.child(device_sync_info::block(&info, p));
        }
        rows = rows.child(row);
    }
    card(L::ShieldCheck, t!("Trusted devices").to_string(), None, rows.into_any_element(), p).into_any_element()
}

/// Opens the prompt of a waiting code: Approve / Reject answer the pairing
/// thread (or the server's ask) that is waiting on it.
pub fn open_pairing_code(pair: PairingCode, window: &mut Window, cx: &mut Context<ServicesView>) {
    log::info!(
        "device sync: showing pairing code {} for {} (we_asked={}, approval_off={})",
        pair.code,
        pair.device,
        pair.we_asked,
        pair.approval_off
    );
    let title = if pair.we_asked {
        format!("{} {}", t!("Pair with"), pair.name)
    } else {
        format!("{} {}", t!("Pairing request from"), pair.name)
    };
    let message = if pair.approval_off {
        format!(
            "{} {}",
            t!("Mutual approval is off; approving turns it on. The code:"),
            pair.code
        )
    } else {
        format!("{} {}", t!("Compare this code on both devices:"), pair.code)
    };
    let yes = cx.entity().downgrade();
    let no = cx.entity().downgrade();
    prompt::show(
        title,
        Some(message),
        None,
        vec![
            Button::new(t!("Approve"), Kind::Primary, move |_, _, cx| {
                let _ = yes.update(cx, |v, cx| v.device_sync_pair_answer(true, cx));
                Ok(())
            }),
            Button::new(t!("Reject"), Kind::Normal, move |_, _, cx| {
                let _ = no.update(cx, |v, cx| v.device_sync_pair_answer(false, cx));
                Ok(())
            }),
        ],
        window,
        cx,
    );
}

/// A device with no saved name still reads as something: its id's first
/// characters (the full fingerprint is in the note).
fn short_device(device: &str) -> String {
    device.chars().take(8).collect()
}

#[cfg(test)]
mod tests {
    use super::short_device;

    #[test]
    fn a_nameless_device_shows_the_start_of_its_id() {
        assert_eq!(short_device("0123456789abcdef0123456789abcdef"), "01234567");
        assert_eq!(short_device("abc"), "abc");
        assert_eq!(short_device(""), "");
    }
}
