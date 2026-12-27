//! What this machine is, as Device Sync announces it to another device: the
//! model and OS, the disks' free and total space (rf-sysmon), the network, the
//! uptime, the battery (rf-win's power reading) and what the current switches
//! allow.
//!
//! The page, the pairing and the server all need the same answer, so it is
//! built in one place. It reads the machine, so callers run it off the
//! interface thread.

use rf_device_sync::{DeviceInfo, Peer, Settings};

/// The OS as the other device's card shows it: "Windows 11 (26200)",
/// "Windows 10 (19045)", or the plain platform name where there is no Windows.
#[cfg_attr(not(windows), allow(dead_code))]
fn os_text(build: u32) -> String {
    if build == 0 {
        return "Windows".to_string();
    }
    if build >= 22000 {
        format!("Windows 11 ({build})")
    } else {
        format!("Windows 10 ({build})")
    }
}

#[cfg(windows)]
fn os() -> String {
    os_text(rf_win::osver::build())
}

#[cfg(not(windows))]
fn os() -> String {
    std::env::consts::OS.to_string()
}

/// The battery charge (0 when there is none or it does not say) and whether
/// it is charging.
#[cfg(windows)]
fn battery() -> (u8, bool) {
    let snapshot = rf_win::sysstatus::power::read();
    if snapshot.present {
        (snapshot.percent.unwrap_or(0), snapshot.charging)
    } else {
        (0, false)
    }
}

#[cfg(not(windows))]
fn battery() -> (u8, bool) {
    (0, false)
}

/// The connection in use ("Wi-Fi · Home", "Ethernet"), empty when none.
#[cfg(windows)]
fn network() -> String {
    use rf_win::sysstatus::network::{Link, read_once};
    match read_once().link {
        Link::Disconnected => String::new(),
        Link::Ethernet => "Ethernet".to_string(),
        Link::WiFi { name, .. } if name.is_empty() => "Wi-Fi".to_string(),
        Link::WiFi { name, .. } => format!("Wi-Fi · {name}"),
        Link::Cellular => "Cellular".to_string(),
        Link::Other => "Other".to_string(),
    }
}

#[cfg(not(windows))]
fn network() -> String {
    String::new()
}

/// The info a reading makes: pure, so the fields are testable without a
/// machine. The permissions always come from `settings`, the switches the
/// server enforces.
fn info_of(
    settings: &Settings,
    os: String,
    storage: (u64, u64),
    battery: (u8, bool),
    network: String,
    uptime_secs: u64,
) -> DeviceInfo {
    let (battery, charging) = battery;
    let (storage_free, storage_total) = storage;
    let mut info = DeviceInfo::basic(settings.name.clone(), os);
    info.storage_free = storage_free;
    info.storage_total = storage_total;
    info.set_battery(battery);
    info.charging = charging;
    info.network = network;
    info.uptime_secs = uptime_secs;
    info.permissions = settings.permissions();
    info
}

/// What this machine announces now: the name and permissions from `settings`,
/// the rest read from the machine. Blocking (disks, the network).
pub fn info(settings: &Settings) -> DeviceInfo {
    info_of(
        settings,
        os(),
        rf_sysmon::snapshot::storage(),
        battery(),
        network(),
        rf_sysmon::snapshot::uptime_secs(),
    )
}

/// This device as a connection introduces it (pairing, connecting, the
/// server's greeting through the settings).
pub fn peer(settings: &Settings) -> Peer {
    Peer::local(settings.name.clone()).with_info(info(settings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_os_reads_as_windows_or_not() {
        assert_eq!(os_text(0), "Windows");
        assert_eq!(os_text(19045), "Windows 10 (19045)");
        assert_eq!(os_text(26100), "Windows 11 (26100)");
    }

    #[test]
    fn the_info_carries_the_name_permissions_and_readings() {
        let mut settings = Settings { name: "laptop".into(), ..Settings::default() };
        settings.allow_clipboard = true;
        let info = info_of(&settings, "Windows 11 (26100)".into(), (300, 500), (80, true), "Wi-Fi · Home".into(), 3600);

        assert_eq!(info.model, "laptop");
        assert_eq!(info.os, "Windows 11 (26100)");
        assert_eq!(info.storage_free, 300);
        assert_eq!(info.storage_total, 500);
        assert_eq!(info.battery, 80);
        assert!(info.charging);
        assert_eq!(info.network, "Wi-Fi · Home");
        assert_eq!(info.uptime_secs, 3600);
        assert!(info.allows(DeviceInfo::READ));
        assert!(info.allows(DeviceInfo::CLIPBOARD));
        assert!(!info.allows(DeviceInfo::WRITE), "its switch is off");
    }
}
