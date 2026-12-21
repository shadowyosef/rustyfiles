//! In-memory audit trail of share activity (downloads, writes, logins).
//!
//! Bounded on purpose: the last [`MAX`] actions stay available for the
//! Devices screen; nothing is written to disk.

use std::collections::VecDeque;
use std::sync::Mutex;

use chrono::Utc;
use serde::Serialize;

pub const MAX: usize = 500;

#[derive(Clone, Debug, Serialize)]
pub struct AuditEntry {
    pub at: String,
    pub peer: String,
    pub action: &'static str,
    pub path: String,
    pub bytes: u64,
    pub ok: bool,
}

#[derive(Default)]
pub struct AuditLog {
    inner: Mutex<VecDeque<AuditEntry>>,
}

impl AuditLog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&self, peer: &str, action: &'static str, path: &str, bytes: u64, ok: bool) {
        let entry = AuditEntry {
            at: Utc::now().to_rfc3339(),
            peer: peer.to_string(),
            action,
            path: path.to_string(),
            bytes,
            ok,
        };
        let mut log = self.inner.lock().unwrap_or_else(|poison| poison.into_inner());
        if log.len() >= MAX {
            log.pop_front();
        }
        log.push_back(entry);
    }

    /// Newest first.
    pub fn list(&self, limit: usize) -> Vec<AuditEntry> {
        let log = self.inner.lock().unwrap_or_else(|poison| poison.into_inner());
        log.iter().rev().take(limit.min(MAX)).cloned().collect()
    }

    pub fn clear(&self) {
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_newest_entries_bounded() {
        let log = AuditLog::new();
        for index in 0..(MAX + 5) {
            log.record("peer", "download", &format!("file-{index}"), index as u64, true);
        }
        let entries = log.list(MAX);
        assert_eq!(entries.len(), MAX);
        assert_eq!(entries[0].path, format!("file-{}", MAX + 4));
        assert_eq!(entries[MAX - 1].path, "file-5");
    }

    #[test]
    fn clear_empties_the_log() {
        let log = AuditLog::new();
        log.record("peer", "upload", "a.txt", 10, true);
        assert_eq!(log.list(10).len(), 1);
        log.clear();
        assert!(log.list(10).is_empty());
    }
}
