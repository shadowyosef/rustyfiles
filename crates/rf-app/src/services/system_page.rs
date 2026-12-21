//! The System service page: CPU, memory, disks, network, quota (in the user's
//! order and choice) with a settings dialog. Live while the tab is open.

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rf_sysmon::{Snapshot, quota};

use crate::t;
use crate::theme::{self, Palette};

use super::view::ServicesView;
use super::widgets;

pub fn render(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let prefs = view.system.prefs();
    let snapshot = view.system_snap.clone();
    let usage = view.system.usage();
    let mut col = v_flex().id("svc-system").flex_1().min_h_0().overflow_y_scroll().px_5().py_4().gap_3();
    col = col.child(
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
                    .child(Icon::new(L::ChartPie).size(px(16.)).text_color(p.accent)),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(t!("System")))
                    .child(div().text_xs().text_color(p.text_secondary).child(format!("{} {}s", t!("Every"), prefs.update_secs))),
            )
            .child(div().flex_1())
            .child(widgets::button("sys-settings", t!("Settings"), false, p).on_click(cx.listener(|v, _, window, cx| v.open_system_settings(window, cx))))
            .child(widgets::button("sys-widget", if prefs.widget { t!("Hide from the taskbar") } else { t!("Show on the taskbar") }, false, p).on_click(cx.listener(|v, _, _, cx| v.toggle_system_widget(cx))))
            .when(!prefs.tray, |d| d.child(widgets::button("sys-tray", t!("Show in the notification area"), false, p).on_click(cx.listener(|v, _, _, cx| v.show_system_tray(cx))))),
    );
    let mut grid = h_flex().gap_2().flex_wrap();
    for id in prefs.visible() {
        let Some(card) = metric_card(&id, &snapshot, &usage, &prefs, p) else { continue };
        grid = grid.child(card);
    }
    col = col.child(grid);
    if prefs.quota_bytes > 0 {
        let used = usage.used(prefs.quota_down_only);
        let fraction = quota::fraction(prefs.quota_bytes, used).unwrap_or(0.);
        col = col.child(
            v_flex()
                .gap_1()
                .p_3()
                .rounded(theme::RADIUS)
                .border_1()
                .border_color(p.border)
                .bg(p.tile_bg)
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().text_xs().text_color(p.text_secondary).child(format!(
                            "{} {} / {} ({:.0}%)",
                            t!("This month"),
                            rf_core::format::size(used),
                            rf_core::format::size(prefs.quota_bytes),
                            fraction * 100.
                        )))
                        .child(div().flex_1())
                        .child(widgets::button("sys-quota-reset", t!("Reset"), false, p).on_click(cx.listener(|v, _, _, cx| v.reset_system_usage(cx)))),
                )
                .child(div().h(px(6.)).w_full().rounded_full().bg(p.divider).child(div().h_full().rounded_full().bg(if fraction > 0.9 { p.danger } else { p.accent }).w(relative(fraction)))),
        );
    }
    col = col.child(
        v_flex()
            .gap_2()
            .p_3()
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(p.border)
            .bg(p.tile_bg)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(Icon::new(L::Wifi).size(px(14.)).text_color(p.accent))
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(t!("Network limit per program")))
                    .child(div().flex_1())
                    .child(widgets::button("sys-limit", t!("Limit a program"), false, p).on_click(cx.listener(|v, _, window, cx| v.limit_program(window, cx)))),
            )
            .child(div().text_xs().text_color(p.text_secondary).child(t!("Windows QoS throttles what a program sends. An administrator is asked for it."))),
    );
    let apps = view.system_apps.clone();
    let mut app_rows = v_flex().gap_1();
    if view.apps_scanning {
        app_rows = app_rows.child(div().text_xs().text_color(p.text_secondary).child(t!("Scanning...")));
    } else if apps.is_empty() {
        app_rows = app_rows.child(widgets::empty_state(t!("Press Scan to list the programs with open connections."), p));
    }
    for (i, app) in apps.iter().take(15).enumerate() {
        app_rows = app_rows.child(
            h_flex()
                .id(("sys-app", i))
                .h(px(26.))
                .gap_2()
                .items_center()
                .px_2()
                .rounded(theme::RADIUS_SM)
                .hover(|s| s.bg(p.hover))
                .child(div().flex_1().min_w_0().text_sm().truncate().child(app.name.clone()))
                .child(div().text_xs().text_color(p.text_secondary).child(format!("TCP {} · UDP {}", app.tcp, app.udp))),
        );
    }
    col = col.child(
        v_flex()
            .gap_2()
            .p_3()
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(p.border)
            .bg(p.tile_bg)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(Icon::new(L::Wifi).size(px(14.)).text_color(p.accent))
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(t!("Programs on the network")))
                    .child(div().flex_1())
                    .child(widgets::button("sys-apps-scan", t!("Scan"), false, p).on_click(cx.listener(|v, _, _, cx| v.scan_apps(cx)))),
            )
            .child(div().text_xs().text_color(p.text_secondary).child(t!("Connections only, not traffic: bytes per program need administrator rights.")))
            .child(app_rows),
    );
    col.into_any_element()
}

/// One metric's card, or None when the machine has nothing for it (temperature).
fn metric_card(id: &str, s: &Snapshot, usage: &rf_sysmon::Usage, prefs: &rf_sysmon::Prefs, p: &Palette) -> Option<AnyElement> {
    let (value, bar) = match id {
        "cpu" => (format!("{:.0}%", s.cpu), Some(s.cpu / 100.)),
        "ram" => (format!("{} / {}", rf_core::format::size(s.ram_used), rf_core::format::size(s.ram_total)), Some(s.ram_percent() / 100.)),
        "disk" => (format!("{} / {}", rf_core::format::size(s.disk_used), rf_core::format::size(s.disk_total)), Some(s.disk_percent() / 100.)),
        "net" => (format!("↓ {}  ↑ {}", s.down_text(), s.up_text()), None),
        "temp" => (format!("{:.0} °C", s.temperature?), Some(0.)),
        "gpu" => {
            let v = s.gpu?;
            (format!("{v:.0}%"), Some(v / 100.))
        }
        "quota" => {
            let left = quota::remaining(prefs.quota_bytes, usage.used(prefs.quota_down_only))?;
            (format!("{} {}", t!("left"), rf_core::format::size(left)), quota::fraction(prefs.quota_bytes, usage.used(prefs.quota_down_only)))
        }
        _ => return None,
    };
    let icon = match id {
        "cpu" => L::ChartPie,
        "ram" => L::HardDrive,
        "disk" => L::Server,
        "net" => L::Wifi,
        "quota" => L::ArrowDownToLine,
        _ => L::ChartPie,
    };
    Some(
        v_flex()
            .w(px(220.))
            .gap_1()
            .p_3()
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(p.border)
            .bg(p.tile_bg)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(Icon::new(icon).size(px(14.)).text_color(p.accent))
                    .child(div().text_xs().text_color(p.text_secondary).child(crate::i18n::t(rf_sysmon::metric_label(id)))),
            )
            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(value))
            .children(bar.map(|v| div().h(px(4.)).w_full().rounded_full().bg(p.divider).child(div().h_full().rounded_full().bg(p.accent).w(relative(v.clamp(0., 1.))))))
            .into_any_element(),
    )
}
