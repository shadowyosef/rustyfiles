//! The Device Sync page's paired devices (`peers.toml`), the address text a
//! user types and the device picked last: kept out of `device_sync_runtime`
//! so each file has one job.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::t;

/// The paired devices' file, beside `device-sync.toml`.
pub const PEERS_FILE: &str = "peers.toml";

/// One device that paired with this one: where it listens, the token it gave
/// us, and the name it showed. The token is a secret: `peers.toml` is as
/// private as the other config files.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairedDevice {
    #[serde(default)]
    pub name: String,
    pub address: String,
    pub token: String,
}

/// `peers.toml` itself (a struct: TOML has no top-level array).
#[derive(Default, Serialize, Deserialize)]
struct PeersFile {
    #[serde(default)]
    peers: Vec<PairedDevice>,
}

/// Reads `peers.toml`; a missing or broken file is an empty list (a device you
/// cannot use is worse than one you pair again).
pub fn load_peers(dir: &Path) -> Vec<PairedDevice> {
    let Ok(text) = std::fs::read_to_string(dir.join(PEERS_FILE)) else {
        return Vec::new();
    };
    toml::from_str::<PeersFile>(text.trim_start_matches('\u{feff}'))
        .map(|file| file.peers)
        .unwrap_or_else(|error| {
            log::warn!("peers.toml: {error}");
            Vec::new()
        })
}

/// Writes `peers.toml` as UTF-8 (no BOM), creating `dir`.
pub fn save_peers(dir: &Path, peers: &[PairedDevice]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
    let text = toml::to_string_pretty(&PeersFile { peers: peers.to_vec() }).map_err(|error| error.to_string())?;
    std::fs::write(dir.join(PEERS_FILE), text)
        .map_err(|error| format!("cannot write {}: {error}", dir.join(PEERS_FILE).display()))
}

/// The address a client wants from what the user typed or pasted: a bare
/// `host:port` (the scheme the server shows is not typed into a TCP client).
pub fn normalize_address(text: &str) -> Result<String, String> {
    let text = text.trim();
    let text = ["http://", "https://", "device-sync://"]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .unwrap_or(text)
        .trim_end_matches('/');
    let bad = || t!("Use the address as ip:port, for example 192.168.1.10:45800").to_string();
    let (host, port) = text.rsplit_once(':').ok_or_else(bad)?;
    let host = host.trim().trim_start_matches('[').trim_end_matches(']');
    let port: u16 = port.trim().parse().map_err(|_| bad())?;
    if host.is_empty() || port == 0 {
        return Err(bad());
    }
    // An IPv6 host keeps its brackets: that is how a socket address reads it.
    let host = if host.contains(':') { format!("[{host}]") } else { host.to_string() };
    Ok(format!("{host}:{port}"))
}

/// The device picked last, so the next run starts on the same screen.
pub const SELECTED_FILE: &str = "device-sync-selected.txt";

/// The remembered device, if the file has one.
pub fn load_selected(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(SELECTED_FILE)).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Keeps the picked device for the next run (UTF-8, no BOM).
pub fn save_selected(dir: &Path, target: &str) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
    std::fs::write(dir.join(SELECTED_FILE), target.trim()).map_err(|error| format!("cannot write {}: {error}", dir.join(SELECTED_FILE).display()))
}

/// Forgets the picked device.
pub fn clear_selected(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(SELECTED_FILE));
}

/// One folder of a virtual path and one name, for an upload or a download.
pub fn join_path(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_string()
    } else {
        format!("{}/{}", folder.trim_end_matches('/'), name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("rf-device-sync-{tag}-{}", std::process::id()))
    }

    #[test]
    fn an_address_is_what_a_tcp_client_takes() {
        assert_eq!(normalize_address(" 192.168.1.5:45800 ").unwrap(), "192.168.1.5:45800");
        assert_eq!(normalize_address("device-sync://10.0.0.2:45800").unwrap(), "10.0.0.2:45800");
        assert_eq!(normalize_address("http://host:1234/").unwrap(), "host:1234");
        assert_eq!(normalize_address("[::1]:45800").unwrap(), "[::1]:45800");
        for bad in ["", "host", "host:", "host:x", ":123", "host:0"] {
            assert!(normalize_address(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn peers_roundtrip_through_their_file() {
        let dir = temp_dir("peers");
        let peers = vec![PairedDevice {
            name: "phone".into(),
            address: "10.0.0.2:45800".into(),
            token: "abc".into(),
        }];
        save_peers(&dir, &peers).unwrap();
        assert_eq!(load_peers(&dir), peers);
        let text = std::fs::read_to_string(dir.join(PEERS_FILE)).unwrap();
        assert!(!text.starts_with('\u{feff}'));
        std::fs::write(dir.join(PEERS_FILE), "not toml [").unwrap();
        assert!(load_peers(&dir).is_empty(), "a broken file is no device");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn folders_and_names_join() {
        assert_eq!(join_path("", "a.txt"), "a.txt");
        assert_eq!(join_path("Docs/sub/", "a.txt"), "Docs/sub/a.txt");
    }
}
