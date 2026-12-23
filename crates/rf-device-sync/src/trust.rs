//! The devices this one trusts, kept as JSON in the config folder.
//!
//! One entry per paired device: its id, its name, the token it presents when
//! it connects, and its fingerprint. `token` (top level) is this device's own
//! token, which every trusted peer keeps in its copy of this file: a peer
//! accepts it from us, and we accept the peer's from them.
//!
//! A token is a secret, so this file is as private as the other config files.
//! A missing or broken file is an empty store: a device you cannot trust is
//! worse than one you pair again.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

use crate::auth;

/// File inside the app's config folder.
pub const FILE: &str = "device-sync-trusted.json";

/// One device that paired with this one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedPeer {
    /// The peer's random device id (32 hex), as discovery announces it.
    pub device: String,
    #[serde(default)]
    pub name: String,
    /// The token the peer presents to us when it connects.
    pub token: String,
    #[serde(default)]
    pub fingerprint: String,
}

/// The file itself (a struct, so a later field can be added without breaking
/// older files).
#[derive(Debug, Default, Serialize, Deserialize)]
struct TrustFile {
    #[serde(default)]
    token: String,
    #[serde(default)]
    peers: Vec<TrustedPeer>,
}

/// The trusted devices of one app, and this device's own token.
#[derive(Debug)]
pub struct TrustStore {
    /// `None` for a store that is kept in memory only (a server started
    /// without a config folder), so nothing is ever written by surprise.
    path: Option<PathBuf>,
    own_token: String,
    peers: Vec<TrustedPeer>,
}

impl TrustStore {
    /// An empty store that is never written.
    pub fn memory() -> Self {
        Self {
            path: None,
            own_token: String::new(),
            peers: Vec::new(),
        }
    }

    /// Reads `<dir>/device-sync-trusted.json`; a missing or broken file is
    /// an empty store.
    pub fn open(dir: &Path) -> Self {
        let path = dir.join(FILE);
        let file = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| {
                serde_json::from_str::<TrustFile>(text.trim_start_matches('\u{feff}')).ok()
            })
            .unwrap_or_default();
        Self {
            path: Some(path),
            own_token: file.token,
            peers: file.peers,
        }
    }

    /// This device's token, the one trusted peers accept (empty until
    /// [`ensure_own_token`](Self::ensure_own_token) or a load).
    pub fn own_token(&self) -> &str {
        &self.own_token
    }

    /// Sets this device's token (a test or an import).
    pub fn set_own_token(&mut self, token: impl Into<String>) {
        self.own_token = token.into();
    }

    /// The own token, made once when missing, and saved.
    pub fn ensure_own_token(&mut self) -> Result<String, String> {
        if self.own_token.is_empty() {
            self.own_token = auth::new_token()?;
            self.write()?;
        }
        Ok(self.own_token.clone())
    }

    /// A copy of every trusted device.
    pub fn entries(&self) -> Vec<TrustedPeer> {
        self.peers.clone()
    }

    /// One trusted device by its id.
    pub fn get(&self, device: &str) -> Option<TrustedPeer> {
        self.peers
            .iter()
            .find(|peer| peer.device == device)
            .cloned()
    }

    /// The device that owns `token`, if any: it is how a connection proves
    /// which trusted device it is.
    pub fn by_token(&self, token: &str) -> Option<TrustedPeer> {
        self.peers.iter().find(|peer| peer.token == token).cloned()
    }

    /// The tokens a server accepts from trusted devices.
    pub fn tokens(&self) -> Vec<String> {
        self.peers.iter().map(|peer| peer.token.clone()).collect()
    }

    /// Adds a device, replacing the entry with the same id, and saves.
    pub fn save(&mut self, peer: TrustedPeer) -> Result<(), String> {
        match self.peers.iter_mut().find(|old| old.device == peer.device) {
            Some(old) => *old = peer,
            None => self.peers.push(peer),
        }
        self.write()
    }

    /// Forgets a device and saves; `Ok(Some)` is the entry that was there.
    pub fn remove(&mut self, device: &str) -> Result<Option<TrustedPeer>, String> {
        let Some(index) = self.peers.iter().position(|peer| peer.device == device) else {
            return Ok(None);
        };
        let removed = self.peers.remove(index);
        self.write()?;
        Ok(Some(removed))
    }

    fn write(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
        }
        let text = serde_json::to_string_pretty(&TrustFile {
            token: self.own_token.clone(),
            peers: self.peers.clone(),
        })
        .map_err(|error| error.to_string())?;
        std::fs::write(path, text)
            .map_err(|error| format!("cannot write {}: {error}", path.display()))
    }
}

/// Shared with the server threads and the app; cheap to clone.
pub type SharedTrust = Arc<Mutex<TrustStore>>;

pub fn shared(dir: &Path) -> SharedTrust {
    Arc::new(Mutex::new(TrustStore::open(dir)))
}

pub fn shared_memory() -> SharedTrust {
    Arc::new(Mutex::new(TrustStore::memory()))
}

pub fn lock(trust: &SharedTrust) -> MutexGuard<'_, TrustStore> {
    trust
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn own_token(trust: &SharedTrust) -> String {
    lock(trust).own_token().to_string()
}

pub fn ensure_own_token(trust: &SharedTrust) -> Result<String, String> {
    lock(trust).ensure_own_token()
}

pub fn entries(trust: &SharedTrust) -> Vec<TrustedPeer> {
    lock(trust).entries()
}

pub fn get(trust: &SharedTrust, device: &str) -> Option<TrustedPeer> {
    lock(trust).get(device)
}

pub fn by_token(trust: &SharedTrust, token: &str) -> Option<TrustedPeer> {
    lock(trust).by_token(token)
}

pub fn tokens(trust: &SharedTrust) -> Vec<String> {
    lock(trust).tokens()
}

pub fn save(trust: &SharedTrust, peer: TrustedPeer) -> Result<(), String> {
    lock(trust).save(peer)
}

pub fn remove(trust: &SharedTrust, device: &str) -> Result<Option<TrustedPeer>, String> {
    lock(trust).remove(device)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(device: &str, token: &str) -> TrustedPeer {
        TrustedPeer {
            device: device.into(),
            name: format!("name of {device}"),
            token: token.into(),
            fingerprint: "0badf00d".into(),
        }
    }

    #[test]
    fn entries_roundtrip_through_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = TrustStore::open(dir.path());
        store.set_own_token("own-token");
        store.save(peer("aaa", "token-a")).unwrap();
        store.save(peer("bbb", "token-b")).unwrap();

        let reopened = TrustStore::open(dir.path());
        assert_eq!(reopened.own_token(), "own-token");
        assert_eq!(reopened.entries().len(), 2);
        assert_eq!(reopened.get("aaa").unwrap().token, "token-a");
        assert_eq!(reopened.by_token("token-b").unwrap().device, "bbb");
        assert_eq!(reopened.tokens(), ["token-a", "token-b"]);
        let text = std::fs::read_to_string(dir.path().join(FILE)).unwrap();
        assert!(!text.starts_with('\u{feff}'));
    }

    #[test]
    fn saving_the_same_device_replaces_its_entry() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = TrustStore::open(dir.path());
        store.save(peer("aaa", "old")).unwrap();
        store.save(peer("aaa", "new")).unwrap();
        assert_eq!(store.entries().len(), 1);
        assert_eq!(store.get("aaa").unwrap().token, "new");
    }

    #[test]
    fn removing_forgets_only_that_device() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = TrustStore::open(dir.path());
        store.save(peer("aaa", "token-a")).unwrap();
        store.save(peer("bbb", "token-b")).unwrap();
        assert_eq!(store.remove("aaa").unwrap().unwrap().token, "token-a");
        assert!(store.remove("aaa").unwrap().is_none());
        assert_eq!(TrustStore::open(dir.path()).entries().len(), 1);
    }

    #[test]
    fn a_missing_or_broken_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(TrustStore::open(dir.path()).entries().is_empty());
        std::fs::write(dir.path().join(FILE), "not json [").unwrap();
        let store = TrustStore::open(dir.path());
        assert!(store.entries().is_empty());
        assert!(store.own_token().is_empty());
    }

    #[test]
    fn the_own_token_is_made_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = TrustStore::open(dir.path());
        let token = store.ensure_own_token().unwrap();
        assert_eq!(token.len(), 32);
        assert_eq!(store.ensure_own_token().unwrap(), token);
        assert_eq!(TrustStore::open(dir.path()).own_token(), token);
    }

    #[test]
    fn a_memory_store_never_writes() {
        let mut store = TrustStore::memory();
        store.set_own_token("own");
        store.save(peer("aaa", "token-a")).unwrap();
        assert_eq!(store.entries().len(), 1);
        assert_eq!(store.remove("aaa").unwrap().unwrap().token, "token-a");
    }

    #[test]
    fn the_shared_helpers_reach_the_same_store() {
        let dir = tempfile::tempdir().unwrap();
        let trust = shared(dir.path());
        let token = ensure_own_token(&trust).unwrap();
        save(&trust, peer("aaa", "token-a")).unwrap();
        assert_eq!(own_token(&trust), token);
        assert_eq!(get(&trust, "aaa").unwrap().token, "token-a");
        assert_eq!(by_token(&trust, "token-a").unwrap().device, "aaa");
        assert_eq!(tokens(&trust), ["token-a"]);
        assert!(remove(&trust, "aaa").unwrap().is_some());
        assert!(entries(&trust).is_empty());
    }
}
