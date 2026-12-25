//! The clipboard history ring shown by the UI: newest first, with timestamps,
//! source device label, pin/edit/delete/clear operations, configurable limit
//! (default 100), and optional JSON disk persistence.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::proto::ClipboardText;

/// Default number of clipboard items kept per device.
pub const CAPACITY: usize = 100;

/// One persisted clipboard entry with metadata and UI actions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: u64,
    pub text: String,
    #[serde(default)]
    pub sensitive: bool,
    pub timestamp: u64,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub pinned: bool,
    /// Optional local path for a synced screenshot/image entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_path: Option<String>,
}

/// Shared with the connection threads; cheap to clone.
pub type SharedHistory = Arc<Mutex<History>>;

#[derive(Debug)]
pub struct History {
    items: VecDeque<HistoryEntry>,
    limit: usize,
    next_id: u64,
}

impl Default for History {
    fn default() -> Self {
        Self {
            items: VecDeque::new(),
            limit: CAPACITY,
            next_id: 1,
        }
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl History {
    pub fn limit(&self) -> usize {
        self.limit
    }

    /// Updates the max entry count and trims oldest unpinned items if needed.
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit.max(1);
        self.trim();
    }

    fn trim(&mut self) {
        while self.items.len() > self.limit {
            if let Some(pos) = self.items.iter().rposition(|e| !e.pinned) {
                self.items.remove(pos);
            } else {
                break;
            }
        }
    }

    /// Adds one text, keeping newest first and dropping oldest unpinned items.
    pub fn push(&mut self, item: ClipboardText) {
        self.push_from(item, "", None);
    }

    /// Adds one entry with source device name and optional image path.
    pub fn push_from(&mut self, item: ClipboardText, source: &str, image_path: Option<String>) {
        let id = self.next_id;
        self.next_id += 1;
        let entry = HistoryEntry {
            id,
            text: item.text,
            sensitive: item.sensitive,
            timestamp: now_secs(),
            source: source.to_string(),
            pinned: false,
            image_path,
        };
        self.items.push_front(entry);
        self.trim();
    }

    pub fn edit(&mut self, id: u64, new_text: String) -> bool {
        if let Some(entry) = self.items.iter_mut().find(|e| e.id == id) {
            entry.text = new_text;
            entry.timestamp = now_secs();
            true
        } else {
            false
        }
    }

    pub fn toggle_pin(&mut self, id: u64) -> bool {
        if let Some(entry) = self.items.iter_mut().find(|e| e.id == id) {
            entry.pinned = !entry.pinned;
            true
        } else {
            false
        }
    }

    pub fn remove(&mut self, id: u64) -> bool {
        if let Some(pos) = self.items.iter().position(|e| e.id == id) {
            self.items.remove(pos);
            true
        } else {
            false
        }
    }

    /// Clears all entries (or only unpinned if `keep_pinned` is true).
    pub fn clear(&mut self, keep_pinned: bool) {
        if keep_pinned {
            self.items.retain(|e| e.pinned);
        } else {
            self.items.clear();
        }
    }

    /// Returns all entries, pinned first then newest first.
    pub fn entries(&self) -> Vec<HistoryEntry> {
        let mut out: Vec<HistoryEntry> = self.items.iter().cloned().collect();
        out.sort_by(|a, b| b.pinned.cmp(&a.pinned).then_with(|| b.timestamp.cmp(&a.timestamp)).then_with(|| b.id.cmp(&a.id)));
        out
    }

    /// A backwards-compatible copy of the ring as `ClipboardText`, newest first.
    pub fn items(&self) -> Vec<ClipboardText> {
        self.items
            .iter()
            .map(|e| ClipboardText::new(e.text.clone(), e.sensitive))
            .collect()
    }

    /// Loads non-sensitive entries from JSON (missing file is ignored).
    pub fn load_from(&mut self, path: &Path) -> Result<(), String> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        let loaded: Vec<HistoryEntry> = serde_json::from_str(&text)
            .map_err(|e| format!("cannot parse {}: {e}", path.display()))?;
        let max_id = loaded.iter().map(|e| e.id).max().unwrap_or(0);
        self.items = VecDeque::from(loaded);
        self.next_id = max_id + 1;
        self.trim();
        Ok(())
    }

    /// Saves non-sensitive entries to JSON (UTF-8, no BOM).
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        let kept: Vec<&HistoryEntry> = self.items.iter().filter(|e| !e.sensitive).collect();
        let json = serde_json::to_string_pretty(&kept).map_err(|e| e.to_string())?;
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(path, json)
            .map_err(|e| format!("cannot write {}: {e}", path.display()))
    }
}

pub fn shared() -> SharedHistory {
    Arc::new(Mutex::new(History::default()))
}

pub fn push(history: &SharedHistory, item: ClipboardText) {
    history
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(item);
}

pub fn items(history: &SharedHistory) -> Vec<ClipboardText> {
    history
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .items()
}

pub fn entries(history: &SharedHistory) -> Vec<HistoryEntry> {
    history
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entries()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_the_newest_up_to_limit() {
        let history = shared();
        {
            let mut h = history.lock().unwrap();
            h.set_limit(100);
            for n in 0..105 {
                h.push(ClipboardText::new(format!("text {n}"), false));
            }
        }
        let items = items(&history);
        assert_eq!(items.len(), 100);
        assert_eq!(items[0].text, "text 104");
        assert_eq!(items[99].text, "text 5");
    }

    #[test]
    fn pin_edit_remove_and_clear_work() {
        let mut h = History::default();
        h.push_from(ClipboardText::new("one", false), "PC", None);
        h.push_from(ClipboardText::new("two", false), "Phone", None);
        let id1 = h.entries().iter().find(|e| e.text == "one").unwrap().id;
        assert!(h.toggle_pin(id1));
        assert!(h.edit(id1, "one-edited".into()));
        assert_eq!(h.entries()[0].text, "one-edited");
        h.clear(true);
        assert_eq!(h.entries().len(), 1);
        assert!(h.remove(id1));
        assert!(h.entries().is_empty());
    }

    #[test]
    fn sensitive_items_stay_marked() {
        let history = shared();
        push(&history, ClipboardText::new("secret", true));
        let items = items(&history);
        assert!(items[0].sensitive);
        assert!(!format!("{:?}", items[0]).contains("secret"));
    }
}
