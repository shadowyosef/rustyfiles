//! Device approval for the "approval" access mode.
//!
//! A new device identifies itself with a random id cookie. Until the host
//! trusts it, every request is answered with `pending`. Trusted devices are
//! persisted as JSON so they survive restarts.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::Utc;
use serde::{Deserialize, Serialize};

pub const DEVICE_COOKIE: &str = "sn_device";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub peer: String,
    pub agent: String,
    pub added: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Pending {
    pub id: String,
    pub peer: String,
    pub agent: String,
    pub seen: String,
}

struct Inner {
    trusted: Vec<Device>,
    pending: HashMap<String, Pending>,
}

pub struct Approvals {
    file: PathBuf,
    inner: Mutex<Inner>,
}

impl Approvals {
    pub fn open(file: &Path) -> Self {
        let trusted = std::fs::read_to_string(file)
            .ok()
            .and_then(|text| serde_json::from_str::<Vec<Device>>(&text).ok())
            .unwrap_or_default();
        Self {
            file: file.to_path_buf(),
            inner: Mutex::new(Inner {
                trusted,
                pending: HashMap::new(),
            }),
        }
    }

    pub fn is_trusted(&self, id: &str) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .trusted
            .iter()
            .any(|device| device.id == id)
    }

    /// Records a device asking for access. Returns true when it is trusted.
    pub fn request(&self, id: &str, peer: &str, agent: &str) -> bool {
        let mut inner = self.inner.lock().unwrap_or_else(|poison| poison.into_inner());
        if inner.trusted.iter().any(|device| device.id == id) {
            return true;
        }
        inner.pending.insert(
            id.to_string(),
            Pending {
                id: id.to_string(),
                peer: peer.to_string(),
                agent: agent.to_string(),
                seen: Utc::now().to_rfc3339(),
            },
        );
        false
    }

    pub fn pending(&self) -> Vec<Pending> {
        let inner = self.inner.lock().unwrap_or_else(|poison| poison.into_inner());
        let mut out = inner.pending.values().cloned().collect::<Vec<_>>();
        out.sort_by(|a, b| b.seen.cmp(&a.seen));
        out
    }

    pub fn approve(&self, id: &str) -> bool {
        let mut inner = self.inner.lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(pending) = inner.pending.remove(id) else {
            return false;
        };
        inner.trusted.push(Device {
            id: pending.id,
            peer: pending.peer,
            agent: pending.agent,
            added: Utc::now().to_rfc3339(),
        });
        let list = inner.trusted.clone();
        drop(inner);
        self.save(&list);
        true
    }

    pub fn deny(&self, id: &str) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .pending
            .remove(id)
            .is_some()
    }

    pub fn revoke(&self, id: &str) -> bool {
        let mut inner = self.inner.lock().unwrap_or_else(|poison| poison.into_inner());
        let before = inner.trusted.len();
        inner.trusted.retain(|device| device.id != id);
        let changed = inner.trusted.len() != before;
        let list = inner.trusted.clone();
        drop(inner);
        if changed {
            self.save(&list);
        }
        changed
    }

    pub fn trusted(&self) -> Vec<Device> {
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .trusted
            .clone()
    }

    fn save(&self, list: &[Device]) {
        if let Some(parent) = self.file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(list) {
            let _ = std::fs::write(&self.file, text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_then_trusted_and_persisted() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("trusted.json");
        let approvals = Approvals::open(&file);
        assert!(!approvals.request("dev-a", "10.0.0.2", "Browser"));
        assert_eq!(approvals.pending().len(), 1);
        assert!(approvals.approve("dev-a"));
        assert!(approvals.is_trusted("dev-a"));
        assert!(approvals.request("dev-a", "10.0.0.2", "Browser"));

        // Reload from disk: trust survives a restart.
        let reopened = Approvals::open(&file);
        assert!(reopened.is_trusted("dev-a"));
        assert!(reopened.revoke("dev-a"));
        assert!(!Approvals::open(&file).is_trusted("dev-a"));
    }

    #[test]
    fn deny_and_unknown_ids() {
        let dir = tempfile::tempdir().unwrap();
        let approvals = Approvals::open(&dir.path().join("trusted.json"));
        approvals.request("dev-b", "peer", "agent");
        assert!(approvals.deny("dev-b"));
        assert!(approvals.pending().is_empty());
        assert!(!approvals.approve("nope"));
        assert!(!approvals.revoke("nope"));
    }
}
