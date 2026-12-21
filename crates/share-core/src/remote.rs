//! Remote roots: content that is not a local filesystem path, such as an
//! Android SAF tree. The HTTP API serves the same shapes as local folders for
//! browsing and streaming; other features report that they are unsupported.

use std::io::Read;
use std::sync::Arc;

use serde::Serialize;

use crate::media;

#[derive(Clone, Debug, Serialize)]
pub struct RemoteEntry {
    pub name: String,
    pub path: String,
    pub kind: &'static str,
    pub size: u64,
    pub modified: u64,
    pub mime: String,
    pub preview: &'static str,
    pub playable: bool,
}

impl RemoteEntry {
    pub fn new(name: &str, path: &str, is_dir: bool, size: u64, modified: u64) -> Self {
        let preview = if is_dir {
            "folder"
        } else {
            media::preview(name).as_str()
        };
        Self {
            name: name.to_string(),
            path: path.to_string(),
            kind: if is_dir { "dir" } else { "file" },
            size,
            modified,
            mime: if is_dir {
                String::new()
            } else {
                media::mime(name)
            },
            preview,
            playable: !is_dir && media::playable(name),
        }
    }

    /// Builds an entry from a JSON object produced by a platform bridge.
    pub fn from_json(value: &serde_json::Value) -> Option<Self> {
        let name = value.get("name")?.as_str()?;
        let path = value.get("path")?.as_str()?;
        let is_dir = value
            .get("dir")
            .and_then(|dir| dir.as_bool())
            .unwrap_or(false);
        let size = value.get("size").and_then(|size| size.as_u64()).unwrap_or(0);
        let modified = value
            .get("modified")
            .and_then(|modified| modified.as_u64())
            .unwrap_or(0);
        Some(Self::new(name, path, is_dir, size, modified))
    }
}

/// A platform-provided tree. Implementations must be thread safe because the
/// HTTP server calls them from worker threads.
pub trait RemoteSource: Send + Sync + std::fmt::Debug {
    /// Human label for the root, e.g. the SAF tree name.
    fn label(&self) -> &str;
    fn list(&self, path: &str) -> Result<Vec<RemoteEntry>, String>;
    fn stat(&self, path: &str) -> Result<RemoteEntry, String>;
    fn open(&self, path: &str) -> Result<Box<dyn Read + Send>, String>;
    /// Reader positioned at `start`; the default skips by reading.
    fn open_range(&self, path: &str, start: u64) -> Result<Box<dyn Read + Send>, String> {
        let mut reader = self.open(path)?;
        let mut remaining = start;
        let mut buffer = [0u8; 64 * 1024];
        while remaining > 0 {
            let want = remaining.min(buffer.len() as u64) as usize;
            let read = reader.read(&mut buffer[..want]).map_err(|error| error.to_string())?;
            if read == 0 {
                break;
            }
            remaining -= read as u64;
        }
        Ok(reader)
    }

    /// Creates one folder. Default: unsupported.
    fn create_dir(&self, _path: &str) -> Result<(), String> {
        Err("creating folders is not supported on this root".into())
    }

    /// Writes a new file from a reader. Default: unsupported.
    fn create_file(&self, _path: &str, _data: &mut dyn Read) -> Result<u64, String> {
        Err("uploading is not supported on this root".into())
    }

    fn remove(&self, _path: &str) -> Result<(), String> {
        Err("deleting is not supported on this root".into())
    }

    fn rename(&self, _from: &str, _to: &str) -> Result<(), String> {
        Err("renaming is not supported on this root".into())
    }
}

/// One remote root attached to the share.
#[derive(Clone)]
pub struct RemoteRoot {
    pub label: String,
    pub source: Arc<dyn RemoteSource>,
}

impl std::fmt::Debug for RemoteRoot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteRoot").field("label", &self.label).finish()
    }
}

impl RemoteRoot {
    pub fn new(source: Arc<dyn RemoteSource>) -> Self {
        Self {
            label: source.label().to_string(),
            source,
        }
    }

    /// Stable id across restarts (the label is the tree identity).
    pub fn id(&self) -> String {
        crate::config::root_id(std::path::Path::new(&format!("remote:{}", self.label)))
    }
}
