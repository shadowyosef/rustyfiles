//! Peers trusted after a successful pairing.

use crate::paths;
use serde::{Deserialize, Serialize};

use crate::hex::{from_hex_32, to_hex};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedPeer {
    pub name: String,
    pub platform: String,
    pub key: String,
    pub paired_at: u64,
}

#[derive(Default, Serialize, Deserialize)]
pub struct TrustedStore {
    #[serde(default)]
    peers: Vec<TrustedPeer>,
}

impl TrustedStore {
    pub fn load() -> Self {
        std::fs::read_to_string(path())
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = paths::ensure_config_dir();
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path(), json);
        }
    }

    /// Adds or updates a peer; returns true when it was new.
    pub fn add(&mut self, name: &str, platform: &str, key: [u8; 32]) -> bool {
        let hex = to_hex(&key);
        let paired_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let peer = TrustedPeer {
            name: name.to_string(),
            platform: platform.to_string(),
            key: hex.clone(),
            paired_at,
        };
        match self.peers.iter_mut().find(|p| p.key == hex) {
            Some(existing) => {
                existing.name = peer.name;
                existing.platform = peer.platform;
                false
            }
            None => {
                self.peers.push(peer);
                true
            }
        }
    }

    pub fn remove(&mut self, key: &str) -> bool {
        let before = self.peers.len();
        self.peers.retain(|p| p.key != key);
        before != self.peers.len()
    }

    pub fn contains(&self, key: &str) -> bool {
        self.peers.iter().any(|p| p.key == key)
    }

    /// Validates that a stored key is well formed.
    pub fn key_of(&self, peer: &TrustedPeer) -> Option<[u8; 32]> {
        from_hex_32(&peer.key)
    }

    pub fn peers(&self) -> &[TrustedPeer] {
        &self.peers
    }
}

fn path() -> std::path::PathBuf {
    paths::config_dir().join("link-trusted.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> TrustedStore {
        let mut store = TrustedStore::default();
        store.add("phone", "android", [1u8; 32]);
        store
    }

    #[test]
    fn add_is_idempotent_and_keeps_the_key() {
        let mut store = store();
        assert!(store.contains(&to_hex(&[1u8; 32])));
        assert!(!store.add("phone 2", "android", [1u8; 32]));
        assert_eq!(store.peers().len(), 1);
        assert_eq!(store.peers()[0].name, "phone 2");
        assert_eq!(store.key_of(&store.peers()[0]), Some([1u8; 32]));
    }

    #[test]
    fn remove_works() {
        let mut store = store();
        assert!(store.remove(&to_hex(&[1u8; 32])));
        assert!(!store.remove(&to_hex(&[1u8; 32])));
        assert!(store.peers().is_empty());
    }
}
