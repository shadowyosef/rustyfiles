//! The body of the Services page: the address and its QR code, the shared
//! folders, and the devices running Web Share on this network.

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::t;
use crate::theme::{self, Palette};

use super::view::ServicesView;
use super::{mount, widgets};

pub fn render(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    v_flex()
        .id("svc-share")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px_4()
        .pb_6()
        .gap_2()
        .child(address_card(view, p, cx))
        .child(folders_card(view, p, cx))
        .child(devices_card(view, p, cx))
        .child(sync_card(view, p, cx))
        .when(view.runtime.is_running() && view.prefs.approval, |d| d.child(approvals_card(view, p, cx)))
        .when(view.runtime.is_running(), |d| d.child(sessions_card(view, p, cx)).child(audit_card(view, p, cx)))
        .into_any_element()
}

/// A section as the app's cards: a title row and its content.
fn card(id: &'static str, icon: L, title: String, end: Option<AnyElement>, body: AnyElement, p: &Palette) -> AnyElement {
    v_flex()
        .id(id)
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
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().flex_1())
                .children(end),
        )
        .child(body)
        .into_any_element()
}

fn address_card(view: &ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let running = view.runtime.is_running();
    let url = view.runtime.url();
    let access = if view.prefs.password.is_empty() { t!("Open on the network").to_string() } else { t!("Password protected").to_string() };
    let mode = if view.prefs.read_only { t!("Read-only").to_string() } else { t!("Read and write").to_string() };
    let body = if running {
        h_flex()
            .gap_4()
            .items_start()
            .children(view.qr.clone().map(|qr| {
                div().p_2().rounded(theme::RADIUS_SM).bg(gpui_kit::rgb(0xff_ff_ff)).flex_shrink_0().child(img(qr).size(px(148.)))
            }))
            .child(
                v_flex()
                    .gap_2()
                    .min_w_0()
                    .child(div().text_sm().child(url.clone().unwrap_or_default()))
                    .child(div().text_xs().text_color(p.text_secondary).child(format!("{access} · {mode}")))
                    .child(
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                widgets::button("svc-address-open", t!("Open in browser"), false, p)
                                    .on_click(cx.listener(|v, _, _, _| {
                                        if let Some(url) = v.runtime.url() {
                                            super::header::open_url(&url);
                                        }
                                    })),
                            )
                            .child({
                                let mounted = mount::current();
                                widgets::button(
                                    "svc-mount",
                                    if mounted.drive.is_some() { t!("Unmount drive") } else { t!("Mount as drive") },
                                    false,
                                    p,
                                )
                                .on_click(
                                    cx.listener(|v, _, _, cx| {
                                        if mount::current().drive.is_some() {
                                            v.unmount_drive(cx);
                                        } else {
                                            v.mount_drive(cx);
                                        }
                                    }),
                                )
                            })
                            .children(mount::current().drive.map(|d| div().text_xs().text_color(p.text_secondary).child(d)))
                            .child(
                                widgets::button("svc-firewall", t!("Allow on the network"), false, p)
                                    .on_click(cx.listener(|v, _, _, cx| v.request_firewall(cx))),
                            ),
                    )
                    .children(
                        mount::current()
                            .drive
                            .and_then(|_| mount::size_limit_note())
                            .map(|note| div().text_xs().text_color(p.text_tertiary).child(note)),
                    ),
            )
            .into_any_element()
    } else {
        v_flex()
            .gap_2()
            .child(div().text_sm().text_color(p.text_secondary).child(t!("Start the server and open its address (or scan the QR code) on the phone.")))
            .child(
                h_flex()
                    .gap_2()
                    .child(widgets::button("svc-firewall", t!("Allow on the network"), false, p).on_click(cx.listener(|v, _, _, cx| v.request_firewall(cx)))),
            )
            .into_any_element()
    };
    card("svc-address", L::Server, t!("Web Share").to_string(), Some(widgets::status(running, p).into_any_element()), body, p)
}

fn folders_card(view: &ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let whole = view.prefs.roots.is_empty();
    let roots = view.prefs.share_roots();
    let running = view.runtime.is_running();
    let mut rows = v_flex().gap_1();
    for (i, root) in roots.iter().enumerate() {
        let drive = root.path.parent().is_none();
        let remove = (!whole).then(|| {
            widgets::icon_button(("svc-root-remove", i), L::X, "Remove", p).on_click(cx.listener(move |v, _, _, cx| v.remove_root(i, cx)))
        });
        rows = rows.child(
            h_flex()
                .id(("svc-root", i))
                .h(px(34.))
                .gap_2()
                .items_center()
                .px_2()
                .rounded(theme::RADIUS_SM)
                .hover(|s| s.bg(p.hover))
                .child(Icon::new(if drive { L::HardDrive } else { L::Folder }).size(px(15.)).text_color(p.text_secondary))
                .child(div().text_sm().child(root.label.clone()))
                .child(div().flex_1().min_w_0().text_xs().text_color(p.text_tertiary).truncate().child(root.path.display().to_string()))
                .children(remove),
        );
    }
    let note = whole.then(|| div().text_xs().text_color(p.text_secondary).child(t!("Whole computer: every drive.")).into_any_element());
    let end = h_flex()
        .gap_2()
        .child(widgets::button("svc-root-add", t!("Add folder"), false, p).on_click(cx.listener(|v, _, _, cx| v.add_root(cx))))
        .children((!whole).then(|| widgets::button("svc-root-reset", t!("Reset"), false, p).on_click(cx.listener(|v, _, _, cx| v.reset_roots(cx)))))
        .into_any_element();
    let body = v_flex()
        .gap_2()
        .children(note)
        .child(rows)
        .when(running, |d| d.child(div().text_xs().text_color(p.text_tertiary).child(t!("Restart the server to apply a change."))))
        .into_any_element();
    card("svc-folders", L::Folder, t!("Shared folders").to_string(), Some(end), body, p)
}

fn devices_card(view: &ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let devices = view.devices.clone();
    let mut list = v_flex().gap_1();
    if devices.is_empty() {
        list = list.child(widgets::empty_state(
            if view.scanning {
                t!("Looking for devices...")
            } else {
                t!("No devices found yet. Start the server on another device on this network, or refresh.")
            },
            p,
        ));
    }
    for (i, device) in devices.into_iter().enumerate() {
        let url = device.url();
        let target = device.clone();
        let end = widgets::icon_button(("svc-device-open", i), L::Monitor, t!("Open in browser"), p)
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                super::header::open_url(&url);
            }))
            .into_any_element();
        list = list.child(
            widgets::list_row(("svc-device", i), L::Monitor, device.name.clone(), Some(format!("{}:{}", device.host, device.port)), Some(end), p)
                .on_click(cx.listener(move |v, _, _, cx| v.open_device(target.clone(), cx))),
        );
    }
    let count = view.devices.len();
    let end = h_flex()
        .gap_2()
        .child(div().text_xs().text_color(p.text_tertiary).child(format!("({count})")))
        .child(widgets::button("svc-device-add", t!("Add device"), false, p).on_click(cx.listener(|v, _, window, cx| v.add_device_by_address(window, cx))))
        .children(view.running_address().map(|a| widgets::button("svc-device-self", t!("Open on your phone"), false, p).on_click(cx.listener(move |_, _, _, _| super::header::open_url(&a)))))
        .into_any_element();
    card("svc-devices", L::Wifi, t!("Available Devices").to_string(), Some(end), list.into_any_element(), p)
}

/// The devices the approval mode is asking about, and the ones it trusts.
fn approvals_card(view: &ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let pending = view.runtime.pending_devices();
    let trusted = view.runtime.trusted_devices();
    let mut rows = v_flex().gap_1();
    if pending.is_empty() {
        rows = rows.child(widgets::empty_state(t!("No device is waiting."), p));
    }
    for (i, device) in pending.into_iter().enumerate() {
        let id = device.id.clone();
        let id2 = id.clone();
        rows = rows.child(widgets::list_row(
            ("svc-pending", i),
            L::Monitor,
            device.peer.clone(),
            Some(device.agent.clone()),
            Some(
                h_flex()
                    .gap_2()
                    .child(widgets::button(("svc-pending-ok", i), t!("Approve"), true, p).on_click(cx.listener(move |v, _, _, cx| v.approve_device(id.clone(), cx))))
                    .child(widgets::button(("svc-pending-no", i), t!("Deny"), false, p).on_click(cx.listener(move |v, _, _, cx| v.deny_device(id2.clone(), cx))))
                    .into_any_element(),
            ),
            p,
        ));
    }
    rows = rows.child(div().pt_2().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(p.text_tertiary).child(t!("Trusted devices")));
    for (i, device) in trusted.into_iter().enumerate() {
        let id = device.id.clone();
        rows = rows.child(widgets::list_row(
            ("svc-trusted", i),
            L::ShieldCheck,
            device.peer.clone(),
            Some(device.agent.clone()),
            Some(
                widgets::icon_button(("svc-trusted-x", i), L::X, "Revoke", p)
                    .on_click(cx.listener(move |v, _, _, cx| v.revoke_device(id.clone(), cx)))
                    .into_any_element(),
            ),
            p,
        ));
    }
    card("svc-approvals", L::ShieldCheck, t!("Waiting for approval").to_string(), None, rows.into_any_element(), p)
}

/// The folder syncs set up (made from a device's open folder).
fn sync_card(view: &ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let setups = view.sync_setups.clone();
    let mut rows = v_flex().gap_1();
    if setups.is_empty() {
        rows = rows.child(widgets::empty_state(t!("No sync yet. Open a device's folder and press Sync."), p));
    }
    for (i, setup) in setups.into_iter().enumerate() {
        let run = widgets::button(("svc-sync-run", i), t!("Run"), true, p).on_click(cx.listener(move |v, _, _, cx| v.run_sync(i, cx)));
        let remove = widgets::icon_button(("svc-sync-del", i), L::X, "Remove", p).on_click(cx.listener(move |v, _, _, cx| v.remove_sync(i, cx)));
        let note = format!("{} · {}", setup.direction_label(), if setup.delete_missing { t!("deletes missing") } else { t!("keeps extras") });
        rows = rows.child(widgets::list_row(
            ("svc-sync", i),
            L::Folder,
            setup.label(),
            Some(note),
            Some(h_flex().gap_2().child(run).child(remove).into_any_element()),
            p,
        ));
    }
    let running = view.syncing.clone().map(|r| div().text_xs().text_color(p.text_secondary).child(r).into_any_element());
    card("svc-syncs", L::RefreshCw, t!("Folder sync").to_string(), running, rows.into_any_element(), p)
}

/// The devices signed in to the running server, each with a sign-out.
fn sessions_card(view: &ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let sessions = view.runtime.sessions();
    let mut rows = v_flex().gap_1();
    if sessions.is_empty() {
        rows = rows.child(widgets::empty_state(t!("No device is connected."), p));
    }
    for (i, session) in sessions.into_iter().enumerate() {
        let id = session.id.clone();
        rows = rows.child(widgets::list_row(
            ("svc-session", i),
            L::Monitor,
            session.peer.clone(),
            Some(format!("{} · {}", session.agent, session.last_seen.to_rfc3339())),
            Some(
                widgets::icon_button(("svc-session-x", i), L::X, "Sign out", p)
                    .on_click(cx.listener(move |v, _, _, cx| v.revoke_session(id.clone(), cx)))
                    .into_any_element(),
            ),
            p,
        ));
    }
    let end = widgets::button("svc-sessions-clear", t!("Sign out every other device"), false, p)
        .on_click(cx.listener(|v, _, _, cx| v.clear_sessions(cx)))
        .into_any_element();
    card("svc-sessions", L::Monitor, t!("Connected devices").to_string(), Some(end), rows.into_any_element(), p)
}

/// The running server's newest activity (a bounded in-memory log).
fn audit_card(view: &ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let audit = view.runtime.audit(12);
    let mut rows = v_flex().gap_1();
    if audit.is_empty() {
        rows = rows.child(widgets::empty_state(t!("No activity yet."), p));
    }
    for (i, entry) in audit.into_iter().enumerate() {
        let title = format!("{} {}", entry.action, entry.path);
        let note = format!("{} · {}", entry.peer, entry.at);
        rows = rows.child(widgets::list_row(("svc-audit", i), if entry.ok { L::Check } else { L::X }, title, Some(note), None, p));
    }
    let end = widgets::button("svc-audit-clear", t!("Clear"), false, p)
        .on_click(cx.listener(|v, _, _, cx| v.clear_audit(cx)))
        .into_any_element();
    card("svc-audit", L::Check, t!("Activity").to_string(), Some(end), rows.into_any_element(), p)
}
