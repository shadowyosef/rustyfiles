//! Access gate: open on the LAN, or password protected with a
//! rate-limited login and a session cookie.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::approvals::{Approvals, DEVICE_COOKIE};
use crate::config::AccessMode;
use crate::http::Ctx;
use crate::sessions::{COOKIE, Sessions};

const MAX_FAILURES: u32 = 6;
const WINDOW: Duration = Duration::from_secs(60);
const BLOCK: Duration = Duration::from_secs(60);

pub struct Auth {
    mode: AccessMode,
    attempts: Mutex<HashMap<String, Attempt>>,
}

#[derive(Default)]
struct Attempt {
    count: u32,
    first: Option<Instant>,
    blocked_until: Option<Instant>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Gate {
    Allowed,
    Login,
    Blocked,
    /// Approval mode: the device is waiting for the host.
    Pending,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LoginError {
    Wrong,
    Blocked,
}

impl Auth {
    pub fn new(mode: AccessMode) -> Self {
        Self {
            mode,
            attempts: Mutex::new(HashMap::new()),
        }
    }

    pub fn requires_password(&self) -> bool {
        matches!(self.mode, AccessMode::Password(_))
    }

    /// Whether this request may proceed.
    pub fn check(&self, ctx: &Ctx, sessions: &Sessions, approvals: &Approvals) -> Gate {
        if self.mode.is_open() {
            return Gate::Allowed;
        }
        if self.mode.needs_approval() {
            let device = ctx.cookie(DEVICE_COOKIE).unwrap_or_default();
            if device.is_empty() {
                return Gate::Pending;
            }
            if approvals.is_trusted(&device) {
                return Gate::Allowed;
            }
            approvals.request(&device, &ctx.peer, ctx.header("User-Agent").unwrap_or(""));
            return Gate::Pending;
        }
        if let Some(token) = ctx.cookie(COOKIE)
            && sessions.touch(&token)
        {
            return Gate::Allowed;
        }
        if self.basic_ok(ctx) {
            return Gate::Allowed;
        }
        if self.is_blocked(&ctx.peer) {
            return Gate::Blocked;
        }
        Gate::Login
    }

    fn basic_ok(&self, ctx: &Ctx) -> bool {
        let Some((_user, password)) = basic_credentials(ctx) else {
            return false;
        };
        match self.mode.password() {
            Some(expected) => safe_eq(expected.as_bytes(), password.as_bytes()),
            None => true,
        }
    }

    /// Validates a password and creates a session on success.
    pub fn login(
        &self,
        peer: &str,
        password: &str,
        sessions: &Sessions,
        agent: &str,
    ) -> Result<String, LoginError> {
        if self.is_blocked(peer) {
            return Err(LoginError::Blocked);
        }
        let ok = match self.mode.password() {
            Some(expected) => safe_eq(expected.as_bytes(), password.as_bytes()),
            // Open and approval modes have no password login.
            None => false,
        };
        if !ok {
            self.record_failure(peer);
            return Err(LoginError::Wrong);
        }
        self.clear(peer);
        Ok(sessions.create(peer, agent))
    }

    fn is_blocked(&self, peer: &str) -> bool {
        let map = self
            .attempts
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        map.get(peer)
            .and_then(|attempt| attempt.blocked_until)
            .is_some_and(|until| until > Instant::now())
    }

    fn record_failure(&self, peer: &str) {
        let mut map = self
            .attempts
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let attempt = map.entry(peer.to_string()).or_default();
        let now = Instant::now();
        match attempt.first {
            Some(first) if now.duration_since(first) < WINDOW => {
                attempt.count += 1;
            }
            _ => {
                attempt.first = Some(now);
                attempt.count = 1;
            }
        }
        if attempt.count >= MAX_FAILURES {
            attempt.blocked_until = Some(now + BLOCK);
            attempt.count = 0;
            attempt.first = None;
        }
    }

    fn clear(&self, peer: &str) {
        self.attempts
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(peer);
    }
}

/// `Authorization: Basic ...` -> (user, password).
pub fn basic_credentials(ctx: &Ctx) -> Option<(String, String)> {
    let header = ctx.header("Authorization")?;
    let encoded = header.strip_prefix("Basic ").or_else(|| header.strip_prefix("basic "))?;
    let decoded = decode_base64(encoded.trim())?;
    let text = String::from_utf8_lossy(&decoded);
    let (user, password) = text.split_once(':')?;
    Some((user.to_string(), password.to_string()))
}

/// Constant-time-ish comparison: no early exit on the first wrong byte.
fn safe_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Standard base64 with optional padding; returns None on bad input.
pub fn decode_base64(input: &str) -> Option<Vec<u8>> {
    fn value(byte: u8) -> Option<u8> {
        match byte {
            b'A'..=b'Z' => Some(byte - b'A'),
            b'a'..=b'z' => Some(byte - b'a' + 26),
            b'0'..=b'9' => Some(byte - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for byte in input.bytes() {
        if byte == b'=' || byte.is_ascii_whitespace() {
            continue;
        }
        let val = value(byte)? as u32;
        acc = (acc << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_base64() {
        assert_eq!(decode_base64("dXNlcjpwYXNz").unwrap(), b"user:pass");
        assert_eq!(decode_base64("YQ==").unwrap(), b"a");
        assert_eq!(decode_base64("").unwrap(), b"");
        assert!(decode_base64("!!").is_none());
    }

    #[test]
    fn safe_eq_works() {
        assert!(safe_eq(b"1234", b"1234"));
        assert!(!safe_eq(b"1234", b"1235"));
        assert!(!safe_eq(b"1234", b"123"));
    }

    #[test]
    fn blocks_after_repeated_failures() {
        let auth = Auth::new(AccessMode::Password("1234".into()));
        let sessions = Sessions::new(None);
        for _ in 0..MAX_FAILURES {
            assert_eq!(
                auth.login("10.0.0.2", "wrong", &sessions, "test"),
                Err(LoginError::Wrong)
            );
        }
        assert_eq!(
            auth.login("10.0.0.2", "1234", &sessions, "test"),
            Err(LoginError::Blocked)
        );
        // Another peer is not affected.
        assert!(auth.login("10.0.0.3", "1234", &sessions, "test").is_ok());
    }

    #[test]
    fn open_mode_needs_nothing() {
        let auth = Auth::new(AccessMode::Open);
        assert!(!auth.requires_password());
    }
}
