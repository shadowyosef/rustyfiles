//! The clipboard ring shown by the UI: the last texts, newest first, in
//! memory only. A restart forgets them and nothing is ever written to disk.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use crate::proto::ClipboardText;

/// How many texts the UI can look back at.
pub const CAPACITY: usize = 20;

/// Shared with the connection threads; cheap to clone.
pub type SharedHistory = Arc<Mutex<History>>;

#[derive(Debug, Default)]
pub struct History {
    items: VecDeque<ClipboardText>,
}

impl History {
    /// Adds one text, dropping the oldest beyond the capacity.
    pub fn push(&mut self, item: ClipboardText) {
        while self.items.len() >= CAPACITY {
            self.items.pop_back();
        }
        self.items.push_front(item);
    }

    /// A copy of the ring, newest first.
    pub fn items(&self) -> Vec<ClipboardText> {
        self.items.iter().cloned().collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_the_newest_twenty() {
        let history = shared();
        for n in 0..25 {
            push(&history, ClipboardText::new(format!("text {n}"), false));
        }
        let items = items(&history);
        assert_eq!(items.len(), CAPACITY);
        assert_eq!(items[0].text, "text 24");
        assert_eq!(items[CAPACITY - 1].text, "text 5");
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
