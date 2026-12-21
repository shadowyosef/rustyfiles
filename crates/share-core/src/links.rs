//! Temporary share links: one unguessable URL that grants read access to a
//! single file, even when the main share needs a password.
//!
//! Links live in memory only: restarting the share revokes all of them.

use std::collections::HashMap;
use std::sync::Mutex;

use chrono::{DateTime, Duration, Utc};
use serde::Serialize;

#[derive(Clone, Debug)]
pub struct Link {
    pub root_id: String,
    pub path: String,
    pub name: String,
    pub created: DateTime<Utc>,
    pub expires: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize)]
pub struct LinkInfo {
    pub token: String,
    pub name: String,
    pub path: String,
    pub root_id: String,
    pub created: String,
    pub expires: Option<String>,
}

#[derive(Default)]
pub struct ShareLinks {
    inner: Mutex<HashMap<String, Link>>,
}

impl ShareLinks {
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a link valid for `minutes` (0 = until the server stops).
    pub fn create(
        &self,
        root_id: &str,
        path: &str,
        name: &str,
        minutes: u32,
    ) -> String {
        let token = uuid::Uuid::new_v4().to_string();
        let now = Utc::now();
        let link = Link {
            root_id: root_id.to_string(),
            path: path.to_string(),
            name: name.to_string(),
            created: now,
            expires: (minutes > 0).then(|| now + Duration::minutes(minutes as i64)),
        };
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(token.clone(), link);
        token
    }

    /// Resolves a token, dropping it when expired.
    pub fn get(&self, token: &str) -> Option<Link> {
        let mut map = self.inner.lock().unwrap_or_else(|poison| poison.into_inner());
        let link = map.get(token).cloned()?;
        if link.expires.is_some_and(|at| Utc::now() >= at) {
            map.remove(token);
            return None;
        }
        Some(link)
    }

    pub fn revoke(&self, token: &str) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(token)
            .is_some()
    }

    /// Revokes every link whose token starts with `prefix` (the short id
    /// shown in the UI). Returns how many were removed.
    pub fn revoke_prefix(&self, prefix: &str) -> usize {
        if prefix.len() < 6 {
            return 0;
        }
        let mut map = self.inner.lock().unwrap_or_else(|poison| poison.into_inner());
        let tokens = map
            .keys()
            .filter(|token| token.starts_with(prefix))
            .cloned()
            .collect::<Vec<_>>();
        for token in &tokens {
            map.remove(token);
        }
        tokens.len()
    }

    pub fn list(&self) -> Vec<LinkInfo> {
        let map = self.inner.lock().unwrap_or_else(|poison| poison.into_inner());
        let now = Utc::now();
        let mut out = map
            .iter()
            .filter(|(_, link)| link.expires.map(|at| at > now).unwrap_or(true))
            .map(|(token, link)| LinkInfo {
                token: token.chars().take(8).collect(),
                name: link.name.clone(),
                path: link.path.clone(),
                root_id: link.root_id.clone(),
                created: link.created.to_rfc3339(),
                expires: link.expires.map(|at| at.to_rfc3339()),
            })
            .collect::<Vec<_>>();
        out.sort_by(|a, b| b.created.cmp(&a.created));
        out
    }

    pub fn count(&self) -> usize {
        self.list().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_resolves_and_revokes() {
        let links = ShareLinks::new();
        let token = links.create("root", "docs/a.pdf", "a.pdf", 0);
        let link = links.get(&token).expect("valid");
        assert_eq!(link.path, "docs/a.pdf");
        assert!(link.expires.is_none());
        assert_eq!(links.count(), 1);
        assert!(links.revoke(&token));
        assert!(links.get(&token).is_none());
    }

    #[test]
    fn expired_links_are_dropped() {
        let links = ShareLinks::new();
        let token = links.create("root", "a.txt", "a.txt", 1);
        {
            let mut map = links.inner.lock().unwrap();
            map.get_mut(&token).unwrap().expires = Some(Utc::now() - Duration::seconds(1));
        }
        assert!(links.get(&token).is_none());
        assert_eq!(links.count(), 0);
    }

    #[test]
    fn unknown_tokens_are_none() {
        let links = ShareLinks::new();
        assert!(links.get("nope").is_none());
    }
}
