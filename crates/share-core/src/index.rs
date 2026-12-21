//! Per-root filename index for instant search.
//!
//! The first search on a root starts a background walk; while it runs the
//! reply says `indexing: true` and the UI retries. The index is rebuilt after
//! [`SearchSet::invalidate`] or when it gets older than five minutes.
//!
//! With a [`SearchStore`] the walk result is saved to SQLite, so a restart
//! answers searches immediately from disk instead of walking whole drives.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use walkdir::WalkDir;

/// Hard cap so sharing a whole drive cannot exhaust memory.
pub const MAX_ENTRIES: usize = 150_000;

const MAX_AGE: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Debug, Serialize)]
pub struct IndexHit {
    pub name: String,
    pub path: String,
    pub kind: &'static str,
    pub size: u64,
    pub modified: u64,
}

struct RootIndex {
    entries: Vec<IndexHit>,
    built: Instant,
    truncated: bool,
}

#[derive(Debug, Serialize)]
pub struct SearchReply {
    pub hits: Vec<IndexHit>,
    pub indexing: bool,
    pub total: usize,
    pub truncated: bool,
}

/// SQLite persistence for the search index.
pub struct SearchStore {
    conn: Mutex<rusqlite::Connection>,
}

impl SearchStore {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let conn = rusqlite::Connection::open(path).map_err(|error| error.to_string())?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             CREATE TABLE IF NOT EXISTS search_roots (
                 root_id TEXT PRIMARY KEY,
                 built_at INTEGER NOT NULL,
                 truncated INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS search_entries (
                 root_id TEXT NOT NULL,
                 path TEXT NOT NULL,
                 name TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 size INTEGER NOT NULL,
                 modified INTEGER NOT NULL,
                 PRIMARY KEY (root_id, path)
             );
             CREATE INDEX IF NOT EXISTS search_entries_root ON search_entries(root_id);",
        )
        .map_err(|error| error.to_string())?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Replaces the saved index of one root.
    pub fn replace(
        &self,
        root_id: &str,
        entries: &[IndexHit],
        truncated: bool,
    ) -> Result<(), String> {
        let mut conn = self
            .conn
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let tx = conn.transaction().map_err(|error| error.to_string())?;
        tx.execute("DELETE FROM search_entries WHERE root_id = ?1", [root_id])
            .map_err(|error| error.to_string())?;
        {
            let mut statement = tx
                .prepare(
                    "INSERT OR REPLACE INTO search_entries
                     (root_id, path, name, kind, size, modified)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )
                .map_err(|error| error.to_string())?;
            for entry in entries {
                statement
                    .execute(rusqlite::params![
                        root_id,
                        entry.path,
                        entry.name,
                        entry.kind,
                        entry.size,
                        entry.modified
                    ])
                    .map_err(|error| error.to_string())?;
            }
        }
        tx.execute(
            "INSERT OR REPLACE INTO search_roots (root_id, built_at, truncated)
             VALUES (?1, ?2, ?3)",
            rusqlite::params![root_id, chrono::Utc::now().timestamp(), truncated as i64],
        )
        .map_err(|error| error.to_string())?;
        tx.commit().map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn built_at(&self, root_id: &str) -> Option<i64> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        conn.query_row(
            "SELECT built_at FROM search_roots WHERE root_id = ?1",
            [root_id],
            |row| row.get(0),
        )
        .ok()
    }

    pub fn truncated(&self, root_id: &str) -> bool {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        conn.query_row(
            "SELECT truncated FROM search_roots WHERE root_id = ?1",
            [root_id],
            |row| row.get::<_, i64>(0),
        )
        .map(|value| value != 0)
        .unwrap_or(false)
    }

    /// All terms must appear in the path (same rule as the in-memory index).
    pub fn search(&self, root_id: &str, terms: &[&str], limit: usize) -> Vec<IndexHit> {
        if terms.is_empty() {
            return Vec::new();
        }
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let mut sql = String::from(
            "SELECT path, name, kind, size, modified FROM search_entries WHERE root_id = ?1",
        );
        for _ in terms {
            sql.push_str(" AND LOWER(path) LIKE ? ESCAPE '\\'");
        }
        sql.push_str(&format!(
            " ORDER BY name LIMIT {}",
            limit.clamp(1, 10_000)
        ));
        let Ok(mut statement) = conn.prepare(&sql) else {
            return Vec::new();
        };
        let mut values = vec![root_id.to_string()];
        values.extend(
            terms
                .iter()
                .map(|term| format!("%{}%", escape_like(&term.to_lowercase()))),
        );
        let Ok(mut rows) = statement.query(rusqlite::params_from_iter(values.iter())) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        while let Ok(Some(row)) = rows.next() {
            let kind: String = row.get(2).unwrap_or_default();
            out.push(IndexHit {
                path: row.get(0).unwrap_or_default(),
                name: row.get(1).unwrap_or_default(),
                kind: if kind == "dir" { "dir" } else { "file" },
                size: row.get::<_, i64>(3).unwrap_or(0).max(0) as u64,
                modified: row.get::<_, i64>(4).unwrap_or(0).max(0) as u64,
            });
        }
        out
    }
}

fn escape_like(term: &str) -> String {
    term.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

pub struct SearchSet {
    entries: Arc<Mutex<HashMap<String, RootIndex>>>,
    building: Arc<Mutex<HashSet<String>>>,
    store: Option<Arc<SearchStore>>,
}

impl Default for SearchSet {
    fn default() -> Self {
        Self::new()
    }
}

impl SearchSet {
    pub fn new() -> Self {
        Self::with_store(None)
    }

    pub fn with_store(store: Option<Arc<SearchStore>>) -> Self {
        Self {
            entries: Arc::new(Mutex::new(HashMap::new())),
            building: Arc::new(Mutex::new(HashSet::new())),
            store,
        }
    }

    pub fn search(
        &self,
        root_id: &str,
        root: &Path,
        query: &str,
        show_hidden: bool,
        limit: usize,
    ) -> SearchReply {
        self.ensure(root_id, root, show_hidden);
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return SearchReply {
                hits: Vec::new(),
                indexing: self.is_building(root_id),
                total: 0,
                truncated: false,
            };
        }
        let terms = query.split_whitespace().collect::<Vec<_>>();
        {
            let map = self.entries.lock().unwrap_or_else(|poison| poison.into_inner());
            if let Some(index) = map.get(root_id) {
                return match_reply(
                    &index.entries,
                    &terms,
                    &query,
                    limit,
                    index.truncated,
                    self.is_building(root_id),
                );
            }
        }
        if let Some(store) = &self.store
            && store.built_at(root_id).is_some()
        {
            let entries = store.search(root_id, &terms, (limit * 4).max(200));
            return match_reply(
                &entries,
                &terms,
                &query,
                limit,
                store.truncated(root_id),
                true,
            );
        }
        SearchReply {
            hits: Vec::new(),
            indexing: true,
            total: 0,
            truncated: false,
        }
    }

    /// Drops a root index after a write, so the next search sees the change.
    pub fn invalidate(&self, root_id: &str) {
        self.entries
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(root_id);
    }

    pub fn invalidate_all(&self) {
        self.entries
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear();
    }

    fn is_building(&self, root_id: &str) -> bool {
        self.building
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .contains(root_id)
    }

    fn ensure(&self, root_id: &str, root: &Path, show_hidden: bool) {
        {
            let map = self.entries.lock().unwrap_or_else(|poison| poison.into_inner());
            if let Some(index) = map.get(root_id)
                && index.built.elapsed() < MAX_AGE
            {
                return;
            }
        }
        {
            let mut building = self
                .building
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if !building.insert(root_id.to_string()) {
                return;
            }
        }
        let entries = self.entries.clone();
        let building = self.building.clone();
        let store = self.store.clone();
        let id = root_id.to_string();
        let root = root.to_path_buf();
        std::thread::spawn(move || {
            let index = build(&root, show_hidden);
            if let Some(store) = &store {
                let _ = store.replace(&id, &index.entries, index.truncated);
            }
            entries
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .insert(id.clone(), index);
            building
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(&id);
        });
    }
}

fn match_reply(
    entries: &[IndexHit],
    terms: &[&str],
    query: &str,
    limit: usize,
    truncated: bool,
    indexing: bool,
) -> SearchReply {
    let mut matches = entries
        .iter()
        .filter(|entry| {
            let haystack = entry.path.to_lowercase();
            terms.iter().all(|term| haystack.contains(term))
        })
        .map(|entry| (score(entry, query), entry))
        .collect::<Vec<_>>();
    matches.sort_by(|(a_score, a), (b_score, b)| {
        b_score
            .cmp(a_score)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    let total = matches.len();
    let hits = matches
        .into_iter()
        .take(limit)
        .map(|(_, entry)| entry.clone())
        .collect();
    SearchReply {
        hits,
        indexing,
        total,
        truncated,
    }
}

fn score(entry: &IndexHit, query: &str) -> u8 {
    let name = entry.name.to_lowercase();
    if name == query {
        3
    } else if name.starts_with(query) {
        2
    } else if name.contains(query) {
        1
    } else {
        0
    }
}

fn build(root: &Path, show_hidden: bool) -> RootIndex {
    let mut entries = Vec::new();
    let mut truncated = false;
    for item in WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| entry.depth() == 0 || show_hidden || !is_hidden(entry.path()))
    {
        let Ok(item) = item else { continue };
        if item.path() == root {
            continue;
        }
        if entries.len() >= MAX_ENTRIES {
            truncated = true;
            break;
        }
        let Ok(rel) = item.path().strip_prefix(root) else {
            continue;
        };
        let path = rel
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        let meta = item.metadata().ok();
        entries.push(IndexHit {
            name: item.file_name().to_string_lossy().into_owned(),
            path,
            kind: if item.file_type().is_dir() { "dir" } else { "file" },
            size: meta.as_ref().map(|meta| meta.len()).unwrap_or(0),
            modified: meta
                .as_ref()
                .map(crate::files::modified_ms)
                .unwrap_or(0),
        });
    }
    RootIndex {
        entries,
        built: Instant::now(),
        truncated,
    }
}

fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .map(|name| name.to_string_lossy().starts_with('.'))
        .unwrap_or(false)
}

/// Convenience used by tests and tools that want the index ready now.
pub fn build_blocking(root: &Path, show_hidden: bool) -> Vec<IndexHit> {
    build(root, show_hidden).entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_names_and_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("photos")).unwrap();
        std::fs::write(root.join("photos").join("cat.jpg"), b"x").unwrap();
        std::fs::write(root.join("report.pdf"), b"x").unwrap();
        std::fs::write(root.join(".hidden.mkv"), b"x").unwrap();

        let hits = build_blocking(&root, false);
        assert_eq!(hits.len(), 3); // photos, cat.jpg, report.pdf
        assert!(!hits.iter().any(|hit| hit.name == ".hidden.mkv"));

        let set = SearchSet::new();
        set.entries
            .lock()
            .unwrap()
            .insert("r".into(), build(&root, false));
        let reply = set.search("r", &root, "cat", false, 10);
        assert_eq!(reply.total, 1);
        assert_eq!(reply.hits[0].name, "cat.jpg");
        assert_eq!(reply.hits[0].path, "photos/cat.jpg");
        let nested = set.search("r", &root, "photos cat", false, 10);
        assert_eq!(nested.total, 1);
        let none = set.search("r", &root, "dog", false, 10);
        assert_eq!(none.total, 0);
    }

    fn hit(name: &str, path: &str) -> IndexHit {
        IndexHit {
            name: name.into(),
            path: path.into(),
            kind: "file",
            size: 1,
            modified: 0,
        }
    }

    #[test]
    fn store_persists_and_answers_queries() {
        let dir = tempfile::tempdir().unwrap();
        let store = SearchStore::open(&dir.path().join("search.sqlite")).unwrap();
        let entries = vec![hit("cat.jpg", "photos/cat.jpg"), hit("report.pdf", "report.pdf")];
        store.replace("root", &entries, false).unwrap();
        assert!(store.built_at("root").is_some());
        let hits = store.search("root", &["cat"], 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, "photos/cat.jpg");
        assert!(store.search("root", &["dog"], 10).is_empty());
        // Wildcards are escaped, not treated as patterns.
        assert!(store.search("root", &["%"], 10).is_empty());
        // Replacing a root drops the old rows.
        store.replace("root", &entries[..1], false).unwrap();
        assert!(store.search("root", &["report"], 10).is_empty());
    }

    #[test]
    fn search_set_uses_the_store_on_a_cold_start() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let store = Arc::new(SearchStore::open(&dir.path().join("search.sqlite")).unwrap());
        store
            .replace("cold", &[hit("needle.txt", "needle.txt")], false)
            .unwrap();
        let set = SearchSet::with_store(Some(store));
        let reply = set.search("cold", &root, "needle", false, 10);
        assert_eq!(reply.hits.len(), 1, "{reply:?}");
        assert_eq!(reply.hits[0].name, "needle.txt");
    }
}
