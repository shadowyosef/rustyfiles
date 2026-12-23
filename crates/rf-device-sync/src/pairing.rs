//! The pieces mutual-code pairing shares on both ends: the 6-digit code, the
//! approval of a user, and the waiting list between a connection thread and
//! the app that answers it.
//!
//! The code is not a secret on the wire; it is a short check the two users
//! compare on their screens, so a machine in the middle cannot make two
//! different asks look like one.

use std::collections::HashMap;
use std::sync::mpsc;
use std::time::Duration;

/// How long an ask waits for its user. A connection thread is held meanwhile,
/// so an unattended screen must not hold it forever.
pub const TIMEOUT: Duration = Duration::from_secs(120);

/// A fresh 6-digit code: one pairing only (the PIN is the long-lived one).
pub fn new_code() -> Result<String, String> {
    crate::auth::new_pin()
}

/// Checks a code from the network before showing it to a user.
pub fn code_ok(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|byte| byte.is_ascii_digit())
}

/// The asks waiting for an answer, keyed by device id. One device has at
/// most one ask: a newer one replaces an older (whose waiter is then treated
/// as refused).
#[derive(Debug, Default)]
pub struct PendingPairings {
    waiters: HashMap<String, mpsc::Sender<bool>>,
}

impl PendingPairings {
    /// Registers a wait for `device` and returns the side the connection
    /// thread blocks on.
    pub fn open(&mut self, device: &str) -> mpsc::Receiver<bool> {
        let (sender, receiver) = mpsc::channel();
        self.waiters.insert(device.to_string(), sender);
        receiver
    }

    /// The user's answer; false when there is no such ask (already answered
    /// or timed out).
    pub fn answer(&mut self, device: &str, approve: bool) -> bool {
        match self.waiters.remove(device) {
            Some(sender) => sender.send(approve).is_ok(),
            None => false,
        }
    }

    /// Drops an ask that was answered, timed out, or whose connection ended.
    pub fn close(&mut self, device: &str) {
        self.waiters.remove(device);
    }

    // Only the tests look at the waiting list; the server just opens and
    // answers one ask.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.waiters.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.waiters.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_six_digits() {
        let code = new_code().unwrap();
        assert!(code_ok(&code));
        assert!(!code_ok("12345"));
        assert!(!code_ok("12345x"));
        assert!(!code_ok(""));
    }

    #[test]
    fn an_answer_reaches_the_waiting_thread() {
        let mut pending = PendingPairings::default();
        let receiver = pending.open("aaa");
        assert!(pending.answer("aaa", true));
        assert!(receiver.recv().unwrap());
        assert!(!pending.answer("aaa", true), "one ask, one answer");
        assert!(!pending.answer("bbb", false), "no ask, no answer");
        assert!(pending.is_empty());
    }

    #[test]
    fn a_newer_ask_replaces_an_older_one() {
        let mut pending = PendingPairings::default();
        let older = pending.open("aaa");
        let newer = pending.open("aaa");
        assert_eq!(pending.len(), 1);
        // The replaced waiter wakes with an error (the sender is gone).
        assert!(older.recv().is_err());
        assert!(pending.answer("aaa", false));
        assert!(!newer.recv().unwrap());
    }

    #[test]
    fn closing_drops_the_ask() {
        let mut pending = PendingPairings::default();
        let receiver = pending.open("aaa");
        pending.close("aaa");
        assert!(pending.is_empty());
        assert!(receiver.recv().is_err());
    }
}
