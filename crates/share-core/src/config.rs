//! Share session configuration: roots, access mode, permissions and limits.
//!
//! The module (or the Android shell) builds a [`ShareConfig`] from its saved
//! preferences and hands it to [`crate::Server::start`]. Nothing here depends
//! on the app core or the UI.

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};

use crate::remote::RemoteRoot;

/// What a connected device is allowed to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Permissions {
    pub read: bool,
    pub upload: bool,
    pub delete: bool,
    pub rename: bool,
    pub mkdir: bool,
    pub webdav: bool,
}

impl Default for Permissions {
    fn default() -> Self {
        Self {
            read: true,
            upload: true,
            delete: true,
            rename: true,
            mkdir: true,
            webdav: true,
        }
    }
}

impl Permissions {
    /// Browse, stream and preview only.
    pub fn read_only() -> Self {
        Self {
            read: true,
            upload: false,
            delete: false,
            rename: false,
            mkdir: false,
            webdav: true,
        }
    }

    pub fn can_write(&self) -> bool {
        self.upload || self.delete || self.rename || self.mkdir
    }

    /// Compact wire form used by the session endpoint.
    pub fn labels(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.read {
            out.push("read");
        }
        if self.upload {
            out.push("upload");
        }
        if self.delete {
            out.push("delete");
        }
        if self.rename {
            out.push("rename");
        }
        if self.mkdir {
            out.push("mkdir");
        }
        if self.webdav {
            out.push("webdav");
        }
        out
    }
}

/// How a browser proves it may use the share.
#[derive(Clone, PartialEq, Eq)]
pub enum AccessMode {
    /// Anyone on the network can open the link.
    Open,
    /// A password (or PIN) is required once per device.
    Password(String),
    /// The host must approve each device once; trusted devices are saved.
    Approval,
}

impl AccessMode {
    pub fn password(&self) -> Option<&str> {
        match self {
            Self::Open | Self::Approval => None,
            Self::Password(password) => Some(password),
        }
    }

    pub fn is_open(&self) -> bool {
        matches!(self, Self::Open)
    }

    pub fn needs_approval(&self) -> bool {
        matches!(self, Self::Approval)
    }
}

impl std::fmt::Debug for AccessMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Open => f.write_str("Open"),
            Self::Approval => f.write_str("Approval"),
            Self::Password(_) => f.write_str("Password(<redacted>)"),
        }
    }
}

/// One folder exposed to the browser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareRoot {
    /// Stable id derived from the path, so links survive restarts.
    pub id: String,
    pub label: String,
    pub path: PathBuf,
    /// Bytes per second for this root only (0 = use the global limit).
    pub bandwidth: u64,
}

impl ShareRoot {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let label = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        Self {
            id: root_id(&path),
            label,
            path,
            bandwidth: 0,
        }
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// Limits this root to `bytes` per second (0 = global limit).
    pub fn with_bandwidth(mut self, bytes: u64) -> Self {
        self.bandwidth = bytes;
        self
    }
}

/// Short, stable, filesystem-safe id for a root path.
pub fn root_id(path: &Path) -> String {
    let text = path.to_string_lossy();
    let hash = blake3::hash(text.as_bytes());
    hash.to_hex()[..10].to_string()
}

/// Everything one running server needs.
#[derive(Clone, Debug)]
pub struct ShareConfig {
    pub device_name: String,
    pub roots: Vec<ShareRoot>,
    pub remotes: Vec<RemoteRoot>,
    pub bind: String,
    pub port: u16,
    pub https: bool,
    pub access: AccessMode,
    pub permissions: Permissions,
    pub show_hidden: bool,
    pub thumbnails: bool,
    pub search: bool,
    pub max_upload_bytes: u64,
    /// Bytes per second for every stream (0 = unlimited).
    pub bandwidth_limit: u64,
    /// Optional ffmpeg executable for video posters and HEIC images.
    pub ffmpeg_path: Option<PathBuf>,
    pub expires_at: Option<DateTime<Utc>>,
    pub idle_timeout: Option<Duration>,
    pub cache_dir: PathBuf,
}

impl ShareConfig {
    /// Sensible defaults for one folder, port 8080, open on the LAN.
    pub fn for_root(path: impl Into<PathBuf>) -> Self {
        Self {
            device_name: "Shadow Notch".into(),
            roots: vec![ShareRoot::new(path)],
            remotes: Vec::new(),
            bind: "0.0.0.0".into(),
            port: 8080,
            https: false,
            access: AccessMode::Open,
            permissions: Permissions::default(),
            show_hidden: false,
            thumbnails: true,
            search: true,
            max_upload_bytes: 8 * 1024 * 1024 * 1024,
            bandwidth_limit: 0,
            ffmpeg_path: None,
            expires_at: None,
            idle_timeout: None,
            cache_dir: std::env::temp_dir().join("shadow-notch-share"),
        }
    }

    pub fn with_access(mut self, access: AccessMode) -> Self {
        self.access = access;
        self
    }

    pub fn with_permissions(mut self, permissions: Permissions) -> Self {
        self.permissions = permissions;
        self
    }

    pub fn with_port(mut self, port: u16) -> Self {
        self.port = port;
        self
    }

    pub fn with_expiry(mut self, minutes: Option<u32>) -> Self {
        self.expires_at = minutes
            .filter(|minutes| *minutes > 0)
            .map(|minutes| Utc::now() + chrono::Duration::minutes(minutes as i64));
        self
    }

    pub fn first_root(&self) -> Option<&ShareRoot> {
        self.roots.first()
    }

    pub fn root(&self, id: &str) -> Option<&ShareRoot> {
        self.roots.iter().find(|root| root.id == id)
    }

    pub fn expired(&self) -> bool {
        self.expires_at.is_some_and(|at| Utc::now() >= at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_id_is_stable_and_short() {
        let a = root_id(Path::new("D:/Media"));
        let b = root_id(Path::new("D:/Media"));
        let c = root_id(Path::new("D:/Other"));
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.len(), 10);
    }

    #[test]
    fn password_is_redacted_in_debug() {
        let mode = AccessMode::Password("1234".into());
        let text = format!("{mode:?}");
        assert!(!text.contains("1234"));
        assert!(text.contains("redacted"));
    }

    #[test]
    fn expiry_zero_means_never() {
        let config = ShareConfig::for_root("D:/x").with_expiry(Some(0));
        assert!(config.expires_at.is_none());
        assert!(!config.expired());
    }
}
