//! In-memory sessions for devices connected to a share.
//!
//! Sessions live only while the server runs; restarting the share logs every
//! device out. The cookie is HttpOnly and SameSite=Lax.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::Serialize;

pub const COOKIE: &str = "sn_share";
const MAX_SESSIONS: usize = 64;
const MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, Serialize)]
pub struct SessionInfo {
    pub id: String,
    pub peer: String,
    pub agent: String,
    pub created: DateTime<Utc>,
    pub last_seen: DateTime<Utc>,
}

struct Session {
    peer: String,
    agent: String,
    created: DateTime<Utc>,
    seen_at: DateTime<Utc>,
    last_seen: Instant,
}

pub struct Sessions {
    idle: Option<Duration>,
    inner: Mutex<HashMap<String, Session>>,
}

impl Sessions {
    pub fn new(idle: Option<Duration>) -> Self {
        Self {
            idle,
            inner: Mutex::new(HashMap::new()),
        }
    }

    /// Creates a session and returns its token.
    pub fn create(&self, peer: &str, agent: &str) -> String {
        let token = uuid::Uuid::new_v4().to_string();
        let now = Utc::now();
        let mut map = self.inner.lock().unwrap_or_else(|poison| poison.into_inner());
        map.retain(|_, session| !self.expired(session));
        if map.len() >= MAX_SESSIONS
            && let Some(oldest) = map
                .iter()
                .min_by_key(|(_, session)| session.last_seen)
                .map(|(id, _)| id.clone())
        {
            map.remove(&oldest);
        }
        map.insert(
            token.clone(),
            Session {
                peer: peer.to_string(),
                agent: agent.to_string(),
                created: now,
                seen_at: now,
                last_seen: Instant::now(),
            },
        );
        token
    }

    /// Marks a session alive; false when unknown or expired.
    pub fn touch(&self, token: &str) -> bool {
        let mut map = self.inner.lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(session) = map.get_mut(token) else {
            return false;
        };
        if self.expired(session) {
            map.remove(token);
            return false;
        }
        session.last_seen = Instant::now();
        session.seen_at = Utc::now();
        true
    }

    pub fn remove(&self, token: &str) {
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(token);
    }

    pub fn clear_except(&self, keep: Option<&str>) -> usize {
        let mut map = self.inner.lock().unwrap_or_else(|poison| poison.into_inner());
        let before = map.len();
        map.retain(|token, _| Some(token.as_str()) == keep);
        before - map.len()
    }

    /// Removes one session by the short id shown in the UI.
    pub fn revoke_prefix(&self, prefix: &str, keep: Option<&str>) -> bool {
        if prefix.len() < 6 {
            return false;
        }
        let mut map = self.inner.lock().unwrap_or_else(|poison| poison.into_inner());
        let token = map
            .keys()
            .find(|token| token.starts_with(prefix) && Some(token.as_str()) != keep)
            .cloned();
        match token {
            Some(token) => {
                map.remove(&token);
                true
            }
            None => false,
        }
    }

    pub fn list(&self) -> Vec<SessionInfo> {
        let map = self.inner.lock().unwrap_or_else(|poison| poison.into_inner());
        let mut out = map
            .iter()
            .filter(|(_, session)| !self.expired(session))
            .map(|(token, session)| SessionInfo {
                id: token.chars().take(8).collect(),
                peer: session.peer.clone(),
                agent: session.agent.clone(),
                created: session.created,
                last_seen: session.seen_at,
            })
            .collect::<Vec<_>>();
        out.sort_by_key(|session| std::cmp::Reverse(session.last_seen));
        out
    }

    pub fn count(&self) -> usize {
        let map = self.inner.lock().unwrap_or_else(|poison| poison.into_inner());
        map.values().filter(|session| !self.expired(session)).count()
    }

    fn expired(&self, session: &Session) -> bool {
        if session.last_seen.elapsed() > MAX_AGE {
            return true;
        }
        match self.idle {
            Some(idle) => session.last_seen.elapsed() > idle,
            None => false,
        }
    }
}

/// `Set-Cookie` value for a fresh session.
pub fn cookie(token: &str) -> String {
    format!(
        "{COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}",
        MAX_AGE.as_secs()
    )
}

pub fn clear_cookie() -> String {
    format!("{COOKIE}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_touches_and_removes() {
        let sessions = Sessions::new(None);
        let token = sessions.create("127.0.0.1", "test");
        assert!(sessions.touch(&token));
        assert_eq!(sessions.count(), 1);
        let list = sessions.list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id.len(), 8);
        sessions.remove(&token);
        assert!(!sessions.touch(&token));
        assert_eq!(sessions.count(), 0);
    }

    #[test]
    fn idle_sessions_expire() {
        let sessions = Sessions::new(Some(Duration::from_millis(1)));
        let token = sessions.create("peer", "agent");
        std::thread::sleep(Duration::from_millis(5));
        assert!(!sessions.touch(&token));
    }

    #[test]
    fn cookie_is_hardened() {
        let value = cookie("abc");
        assert!(value.contains("HttpOnly"));
        assert!(value.contains("SameSite=Lax"));
        assert!(clear_cookie().contains("Max-Age=0"));
    }
}
