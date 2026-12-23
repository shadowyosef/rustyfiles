//! Pairing secrets: the PIN comparison, the failed-PIN backoff, and the
//! random tokens that authorize later connections.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

const FREE_TRIES: u32 = 5;
const BASE_BLOCK_SECS: u64 = 30;
const MAX_BLOCK_SECS: u64 = 15 * 60;

/// Constant-time PIN comparison (the length is not a secret).
pub fn pin_matches(given: &str, real: &str) -> bool {
    let (a, b) = (given.as_bytes(), real.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

/// A fresh 6-digit PIN, used only when the settings leave it empty.
pub fn new_pin() -> Result<String, String> {
    let mut bytes = [0u8; 4];
    random(&mut bytes)?;
    Ok(format!("{:06}", u32::from_le_bytes(bytes) % 1_000_000))
}

/// A 32-character hex token: 16 random bytes, kept by both sides after
/// pairing and sent with every later connection.
pub fn new_token() -> Result<String, String> {
    random_hex(16)
}

/// `bytes` random bytes as lowercase hex: tokens and device ids.
pub fn random_hex(bytes: usize) -> Result<String, String> {
    let mut buffer = vec![0u8; bytes];
    random(&mut buffer)?;
    Ok(buffer.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn random(bytes: &mut [u8]) -> Result<(), String> {
    getrandom::fill(bytes).map_err(|error| format!("no random source: {error}"))
}

/// Wrong-PIN backoff per peer address, the same shape as the link's pin guard:
/// a few free tries, then a block that doubles.
#[derive(Default)]
pub struct PinGuard {
    fails: HashMap<String, (u32, u64)>, // address -> (failures, blocked until)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|delta| delta.as_secs())
        .unwrap_or(0)
}

impl PinGuard {
    /// Seconds left before this peer may try again (`None` = allowed).
    pub fn wait(&self, addr: &str) -> Option<u64> {
        let (_, until) = self.fails.get(addr)?;
        let now = now();
        (*until > now).then(|| *until - now)
    }

    /// Records a wrong PIN; returns the block time in seconds (0 = no block).
    pub fn fail(&mut self, addr: &str) -> u64 {
        if self.fails.len() > 512 {
            let now = now();
            self.fails.retain(|_, (_, until)| *until > now);
        }
        let entry = self.fails.entry(addr.to_string()).or_insert((0, 0));
        entry.0 += 1;
        if entry.0 >= FREE_TRIES {
            let secs = (BASE_BLOCK_SECS << (entry.0 - FREE_TRIES).min(10)).min(MAX_BLOCK_SECS);
            entry.1 = now() + secs;
            secs
        } else {
            0
        }
    }

    /// A right PIN forgets the peer's failures.
    pub fn success(&mut self, addr: &str) {
        self.fails.remove(addr);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_compare() {
        assert!(pin_matches("123456", "123456"));
        assert!(!pin_matches("123457", "123456"));
        assert!(!pin_matches("12345", "123456"));
        assert!(!pin_matches("", "123456"));
    }

    #[test]
    fn tokens_and_pins_look_right() {
        let pin = new_pin().unwrap();
        assert_eq!(pin.len(), 6);
        assert!(pin.chars().all(|c| c.is_ascii_digit()));
        let token = new_token().unwrap();
        assert_eq!(token.len(), 32);
        assert!(token.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(new_token().unwrap(), token);
    }

    #[test]
    fn backoff_grows_and_resets() {
        let mut guard = PinGuard::default();
        for _ in 0..FREE_TRIES - 1 {
            assert_eq!(guard.fail("1.2.3.4"), 0);
        }
        assert_eq!(guard.fail("1.2.3.4"), BASE_BLOCK_SECS);
        assert!(guard.wait("1.2.3.4").is_some());
        assert!(guard.wait("5.6.7.8").is_none());
        guard.success("1.2.3.4");
        assert!(guard.wait("1.2.3.4").is_none());
    }
}
