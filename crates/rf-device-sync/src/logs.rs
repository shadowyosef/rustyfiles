//! A small in-memory ring of what Device Sync did: every connect, pairing
//! message, approval, saved token and auth result, each with a time and the
//! peer. A [`Client`](crate::Client) and a [`ServerHandle`](crate::ServerHandle)
//! keep their own ring; the app reads them for a bug report and the same
//! lines go to `log::info!` for the console.
//!
//! The ring is bounded: a long run keeps the newest [`CAPACITY`] entries.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

/// How many entries one ring keeps.
pub const CAPACITY: usize = 200;

/// One line of the ring: when it happened, which peer, and what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    /// Milliseconds since the Unix epoch.
    pub at: u64,
    /// The other device (`name (address)`, or just the address before its
    /// greeting).
    pub peer: String,
    pub text: String,
}

impl LogEntry {
    /// `17:03:07.123 phone (192.168.1.5): PairAsk received`
    pub fn line(&self) -> String {
        format!("{} {}: {}", clock(self.at), self.peer, self.text)
    }
}

/// The ring itself; shared like the other state of a connection.
#[derive(Debug, Default)]
pub struct LogRing {
    entries: VecDeque<LogEntry>,
}

/// A ring shared between the code and the app reading it.
pub type SharedLog = Arc<Mutex<LogRing>>;

/// An empty ring ready to share.
pub fn shared() -> SharedLog {
    Arc::new(Mutex::new(LogRing::default()))
}

impl LogRing {
    /// Keeps one line and prints it. The text never carries a token or a
    /// clipboard text: the callers say what happened, not the secret.
    pub fn push(&mut self, peer: &str, text: impl Into<String>) {
        let entry = LogEntry {
            at: now_ms(),
            peer: peer.to_string(),
            text: text.into(),
        };
        log::info!("device sync: {}", entry.line());
        self.entries.push_back(entry);
        while self.entries.len() > CAPACITY {
            self.entries.pop_front();
        }
    }

    /// The entries kept, oldest first.
    pub fn entries(&self) -> Vec<LogEntry> {
        self.entries.iter().cloned().collect()
    }
}

/// One line in a shared ring.
pub fn push(log: &SharedLog, peer: &str, text: impl Into<String>) {
    lock(log).push(peer, text);
}

/// The entries of a shared ring, oldest first.
pub fn entries(log: &SharedLog) -> Vec<LogEntry> {
    lock(log).entries()
}

fn lock(log: &SharedLog) -> MutexGuard<'_, LogRing> {
    log.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The current time in milliseconds since the Unix epoch.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|delta| delta.as_millis() as u64)
        .unwrap_or(0)
}

/// Milliseconds since the epoch as `HH:MM:SS.mmm` (UTC).
pub fn clock(at: u64) -> String {
    let seconds = at / 1000;
    let millis = at % 1000;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        (seconds / 3600) % 24,
        (seconds / 60) % 60,
        seconds % 60,
        millis
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_keeps_the_newest_entries() {
        let log = shared();
        for n in 0..(CAPACITY + 5) {
            push(&log, "peer", format!("line {n}"));
        }
        let entries = entries(&log);
        assert_eq!(entries.len(), CAPACITY);
        assert_eq!(entries[0].text, "line 5");
        assert_eq!(entries[CAPACITY - 1].text, format!("line {}", CAPACITY + 4));
        assert_eq!(entries[0].peer, "peer");
    }

    #[test]
    fn a_clock_reads_as_a_time() {
        assert_eq!(clock(0), "00:00:00.000");
        assert_eq!(clock(1_500), "00:00:01.500");
        assert_eq!(clock(3_725_001), "01:02:05.001");
    }

    #[test]
    fn a_line_carries_time_peer_and_text() {
        let entry = LogEntry {
            at: 1_500,
            peer: "phone (10.0.0.2)".into(),
            text: "PairAsk sent".into(),
        };
        assert_eq!(entry.line(), "00:00:01.500 phone (10.0.0.2): PairAsk sent");
    }
}
