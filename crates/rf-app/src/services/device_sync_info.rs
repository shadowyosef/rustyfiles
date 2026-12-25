//! The Device Sync page's peer info block: what the other device announced
//! about itself (model, OS, storage, battery, network, uptime, permissions),
//! as sections of labelled rows in the app's palette.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use rf_device_sync::DeviceInfo;

use crate::t;
use crate::theme::Palette;

/// A short uptime: "3d 4h", "5h 12m", "12m".
pub fn uptime_text(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = secs % 86_400 / 3_600;
    let minutes = secs % 3_600 / 60;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else {
        format!("{minutes}m")
    }
}

/// Bytes as a short size ("512 B", "2.0 KB", "12.3 GB").
pub fn size_text(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut size = bytes as f64 / 1024.0;
    let mut unit = 0;
    while size >= 1024.0 && unit < 3 {
        size /= 1024.0;
        unit += 1;
    }
    format!("{size:.1} {}", ["KB", "MB", "GB", "TB"][unit])
}

pub(super) fn storage_text(info: &DeviceInfo) -> String {
    if info.storage_total == 0 {
        return t!("Unknown").to_string();
    }
    format!("{} / {}", size_text(info.storage_free), size_text(info.storage_total))
}

pub(super) fn battery_text(info: &DeviceInfo) -> String {
    // 0 with no charge is "unknown" (a desktop with no battery says the same).
    if info.battery == 0 && !info.charging {
        return t!("Unknown").to_string();
    }
    if info.charging {
        format!("{}% · {}", info.battery, t!("Charging"))
    } else {
        format!("{}%", info.battery)
    }
}

pub(super) fn network_text(info: &DeviceInfo) -> String {
    if info.network.trim().is_empty() {
        return t!("Unknown").to_string();
    }
    info.network.clone()
}

pub(super) fn uptime_of(info: &DeviceInfo) -> String {
    if info.uptime_secs == 0 {
        return t!("Unknown").to_string();
    }
    uptime_text(info.uptime_secs)
}

pub(super) fn permission_text(info: &DeviceInfo) -> String {
    if info.permissions.is_empty() {
        return t!("None").to_string();
    }
    info.permissions
        .iter()
        .map(|permission| match permission.as_str() {
            DeviceInfo::READ => t!("Read").to_string(),
            DeviceInfo::WRITE => t!("Write").to_string(),
            DeviceInfo::CLIPBOARD => t!("Clipboard").to_string(),
            other => other.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// One section: its muted title and a row per field (a muted label, the value).
fn section(title: &'static str, rows: Vec<(&'static str, String)>, p: &Palette) -> Div {
    let mut column = v_flex()
        .gap_1()
        .child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(p.text_secondary).child(title));
    for (label, value) in rows {
        column = column.child(
            h_flex()
                .gap_3()
                .items_start()
                .child(div().w(px(76.)).flex_shrink_0().text_xs().text_color(p.text_tertiary).child(label))
                .child(div().flex_1().min_w_0().text_xs().text_color(p.text).child(value)),
        );
    }
    column
}

/// The info of one peer, under its row.
pub fn block(info: &DeviceInfo, p: &Palette) -> AnyElement {
    let model = if info.model.trim().is_empty() { t!("Unknown").to_string() } else { info.model.clone() };
    let os = if info.os.trim().is_empty() { t!("Unknown").to_string() } else { info.os.clone() };
    v_flex()
        .gap_2()
        .px_3()
        .pb_2()
        .child(section(t!("Device"), vec![(t!("Model"), model), (t!("OS"), os)], p))
        .child(section(
            t!("Resources"),
            vec![
                (t!("Storage"), storage_text(info)),
                (t!("Battery"), battery_text(info)),
                (t!("Network"), network_text(info)),
                (t!("Uptime"), uptime_of(info)),
            ],
            p,
        ))
        .child(section(t!("Permissions"), vec![(t!("Allowed"), permission_text(info))], p))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{battery_text, network_text, permission_text, size_text, storage_text, uptime_of, uptime_text};
    use crate::t;
    use rf_device_sync::DeviceInfo;

    #[test]
    fn an_uptime_reads_short() {
        assert_eq!(uptime_text(0), "0m");
        assert_eq!(uptime_text(59), "0m");
        assert_eq!(uptime_text(60), "1m");
        assert_eq!(uptime_text(3_600 + 12 * 60), "1h 12m");
        assert_eq!(uptime_text(2 * 86_400 + 5 * 3_600), "2d 5h");
    }

    #[test]
    fn a_size_reads_as_a_size() {
        assert_eq!(size_text(0), "0 B");
        assert_eq!(size_text(1023), "1023 B");
        assert_eq!(size_text(2048), "2.0 KB");
        assert_eq!(size_text(3 * 1024 * 1024 * 1024), "3.0 GB");
    }

    #[test]
    fn the_fields_fall_back_to_unknown() {
        let info = DeviceInfo::default();
        assert_eq!(storage_text(&info), t!("Unknown"));
        assert_eq!(battery_text(&info), t!("Unknown"));
        assert_eq!(network_text(&info), t!("Unknown"));
        assert_eq!(uptime_of(&info), t!("Unknown"));
        assert_eq!(permission_text(&info), t!("None"));
        let mut info = DeviceInfo::basic("phone", "Android 15");
        info.set_battery(80);
        info.permissions = vec![DeviceInfo::READ.into(), DeviceInfo::CLIPBOARD.into()];
        assert_eq!(battery_text(&info), "80%");
        assert_eq!(permission_text(&info), format!("{} · {}", t!("Read"), t!("Clipboard")));
    }
}
