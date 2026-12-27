//! Web Share's server and discovery, kept for the whole app in a process-wide
//! static: leaving the Services tab (or closing it) must not stop a running
//! server, and the page may be built at any moment without setting anything up
//! in the middle of a render.
//!
//! The engine is Shadow Notch's `share-core` (vendored in `crates/share-core`):
//! the full web page, every drive as a root by default, optional password,
//! sessions, uploads and WebDAV. This file holds its server for the UI and keeps
//! the preferences in `web-share.toml`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use share_core::discovery::{DiscoveredServer, discover};
use share_core::{AccessMode, Permissions, Server, ServerHandle, ShareConfig, ShareRoot};

/// The port the page listens on until the user picks another.
pub const DEFAULT_PORT: u16 = 8080;
/// The preferences file, in the app's data folder.
pub const FILE_NAME: &str = "web-share.toml";

/// Where the preferences live: `<data folder>/web-share.toml`.
pub fn config_path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE_NAME)
}

/// The app's data folder (the same one as the settings).
pub fn data_dir() -> PathBuf {
    crate::settings::app_dir().unwrap_or_else(std::env::temp_dir)
}

/// This computer's name, as the web page and mDNS show it.
pub fn device_name() -> String {
    std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_else(|_| "rustyfiles".to_string())
}

/// What a connected device may do when the share is not read-only.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Allow {
    pub upload: bool,
    pub delete: bool,
    pub rename: bool,
    pub mkdir: bool,
    pub webdav: bool,
}

impl Default for Allow {
    fn default() -> Self {
        Self { upload: true, delete: true, rename: true, mkdir: true, webdav: true }
    }
}

/// What the Services page keeps between runs.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Prefs {
    pub port: u16,
    /// The folders shared. Empty: the whole computer (every drive).
    pub roots: Vec<PathBuf>,
    /// Empty: open on the network. Set: every other device asks once.
    pub password: String,
    /// A new device waits for Approve here instead of typing a password.
    pub approval: bool,
    pub read_only: bool,
    /// Which writes are allowed when `read_only` is off.
    pub allow: Allow,
    pub show_hidden: bool,
    /// Serve HTTPS with the self-signed certificate share-core makes (the browser warns once).
    pub https: bool,
    /// The share ends by itself after this many minutes (0: never).
    pub expires_minutes: u32,
    /// Bytes per second for every stream (0: no limit).
    pub bandwidth_kbps: u32,
    /// The largest upload in MB (0: share-core's default).
    pub max_upload_mb: u32,
    pub thumbnails: bool,
    pub search: bool,
    /// Start the server by itself when the app starts (with "start with Windows", when the computer starts).
    pub auto_start: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            roots: Vec::new(),
            password: String::new(),
            approval: false,
            read_only: true,
            allow: Allow::default(),
            show_hidden: false,
            https: false,
            expires_minutes: 0,
            bandwidth_kbps: 0,
            max_upload_mb: 0,
            thumbnails: true,
            search: true,
            auto_start: false,
        }
    }
}

impl Prefs {
    /// Reads the file, or the defaults when it is not there (or is broken).
    pub fn load(data_dir: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(config_path(data_dir)) else { return Self::default() };
        match toml::from_str::<Prefs>(&text) {
            Ok(mut p) => {
                if p.port == 0 {
                    p.port = DEFAULT_PORT;
                }
                p
            }
            Err(e) => {
                log::warn!("web-share.toml: {e}");
                Self::default()
            }
        }
    }

    pub fn save(&self, data_dir: &Path) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(data_dir)?;
        let path = config_path(data_dir);
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(&path, text.as_bytes())?;
        Ok(path)
    }

    /// A password set means every device has to sign in; none means open. The
    /// approval mode wins over both (a new device is asked here).
    pub fn access(&self) -> AccessMode {
        if self.approval {
            AccessMode::Approval
        } else if self.password.is_empty() {
            AccessMode::Open
        } else {
            AccessMode::Password(self.password.clone())
        }
    }

    pub fn permissions(&self) -> Permissions {
        if self.read_only {
            return Permissions::read_only();
        }
        Permissions {
            read: true,
            upload: self.allow.upload,
            delete: self.allow.delete,
            rename: self.allow.rename,
            mkdir: self.allow.mkdir,
            webdav: self.allow.webdav,
        }
    }

    /// The roots the server exposes: the whole computer when none is chosen
    /// (every drive plus common user folders), else the list (drives and folders).
    pub fn share_roots(&self) -> Vec<ShareRoot> {
        if self.roots.is_empty() {
            let mut roots: Vec<ShareRoot> = share_core::files::drives().into_iter().map(ShareRoot::new).collect();
            let shortcuts = [
                dirs::desktop_dir(),
                dirs::download_dir(),
                dirs::document_dir(),
                dirs::picture_dir(),
                dirs::audio_dir(),
                dirs::video_dir(),
                dirs::home_dir(),
            ];
            for path in shortcuts.into_iter().flatten() {
                if path.is_dir()
                    && !roots
                        .iter()
                        .any(|r| r.path.to_string_lossy().eq_ignore_ascii_case(&path.to_string_lossy()))
                {
                    roots.push(ShareRoot::new(path));
                }
            }
            roots
        } else {
            self.roots.iter().cloned().map(ShareRoot::new).collect()
        }
    }

    /// Adds one folder to the list (a no-op when it is there already: Windows
    /// paths ignore case). Adding the first folder leaves the drives out.
    pub fn add_root(&mut self, path: PathBuf) {
        let exists = self.roots.iter().any(|r| r.to_string_lossy().eq_ignore_ascii_case(&path.to_string_lossy()));
        if !exists {
            self.roots.push(path);
        }
    }

    /// Back to the whole computer.
    pub fn reset_roots(&mut self) {
        self.roots.clear();
    }

    /// The engine's configuration for one start.
    pub fn config(&self, data_dir: &Path) -> ShareConfig {
        let roots = self.share_roots();
        let first = roots.first().map(|r| r.path.clone()).unwrap_or_else(|| PathBuf::from("C:\\"));
        let mut config = ShareConfig::for_root(first);
        config.device_name = device_name();
        config.roots = roots;
        config.port = self.port;
        config.access = self.access();
        config.permissions = self.permissions();
        config.show_hidden = self.show_hidden;
        config.https = self.https;
        config.expires_at = (self.expires_minutes > 0).then(|| chrono::Utc::now() + chrono::Duration::minutes(self.expires_minutes as i64));
        config.bandwidth_limit = self.bandwidth_kbps as u64 * 1024;
        if self.max_upload_mb > 0 {
            config.max_upload_bytes = self.max_upload_mb as u64 * 1024 * 1024;
        }
        config.thumbnails = self.thumbnails;
        config.search = self.search;
        config.cache_dir = data_dir.join("web-share-cache");
        config
    }
}

#[derive(Default)]
struct Inner {
    prefs: Option<Prefs>,
    server: Option<ServerHandle>,
    devices: Vec<DiscoveredServer>,
    scanned: bool,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(server) = &mut self.server {
            server.stop();
        }
    }
}

/// The one runtime of this app run (cheap to clone: the state is shared).
#[derive(Clone, Default)]
pub struct ShareRuntime(Arc<Mutex<Inner>>);

static RUNTIME: OnceLock<ShareRuntime> = OnceLock::new();

/// The process-wide runtime, made on first use.
pub fn runtime() -> &'static ShareRuntime {
    RUNTIME.get_or_init(ShareRuntime::default)
}

impl ShareRuntime {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The preferences, read from disk once.
    pub fn prefs(&self) -> Prefs {
        if let Some(p) = self.lock().prefs.clone() {
            return p;
        }
        let p = Prefs::load(&data_dir());
        self.lock().prefs = Some(p.clone());
        p
    }

    /// Saves them in memory and on disk. A running server keeps what it started
    /// with (the settings dialog says so).
    pub fn save_prefs(&self, prefs: Prefs) -> std::io::Result<()> {
        prefs.save(&data_dir())?;
        self.lock().prefs = Some(prefs);
        Ok(())
    }

    pub fn is_running(&self) -> bool {
        self.lock().server.as_ref().is_some_and(|s| s.is_running())
    }

    /// The address other devices open (`http://<ip>:<port>/`).
    pub fn url(&self) -> Option<String> {
        self.lock().server.as_ref().map(|s| s.url())
    }

    /// Starts the server on the saved settings.
    pub fn start(&self) -> Result<(), String> {
        if self.is_running() {
            return Ok(());
        }
        let prefs = self.prefs();
        let config = prefs.config(&data_dir());
        if config.roots.is_empty() {
            return Err("no drive or folder to share".to_string());
        }
        let server = Server::start(config).map_err(|e| format!("{e}"))?;
        self.lock().server = Some(server);
        Ok(())
    }

    /// Starts the server at app start when "start sharing when the computer starts" is on. On a
    /// thread of its own: binding the port and the discovery must not hold the first window.
    pub fn start_with_app(&self) {
        if !self.prefs().auto_start || self.is_running() {
            return;
        }
        let runtime = self.clone();
        let spawned = std::thread::Builder::new().name("web-share-start".into()).spawn(move || {
            if let Err(e) = runtime.start() {
                log::warn!("web share did not start with the app: {e}");
            }
        });
        if let Err(e) = spawned {
            log::warn!("web share: its start thread could not be made: {e}");
        }
    }

    /// Stops it. May wait for an open request: the page calls it off the UI thread.
    pub fn stop(&self) {
        let server = self.lock().server.take();
        if let Some(mut server) = server {
            let port = server.port();
            server.stop();
            // The listening socket is closed by the server's thread, but a request thread can hold it
            // a moment more: the next Start would fail with 10048 if it were not waited for here.
            for _ in 0..50 {
                match std::net::TcpListener::bind(("0.0.0.0", port)) {
                    Ok(probe) => {
                        drop(probe);
                        break;
                    }
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(100)),
                }
            }
        }
    }

    /// The share servers seen on the network by the last scan.
    pub fn devices(&self) -> Vec<DiscoveredServer> {
        self.lock().devices.clone()
    }

    /// The devices signed in to the running server (empty when it is stopped).
    pub fn sessions(&self) -> Vec<share_core::sessions::SessionInfo> {
        self.lock().server.as_ref().map(|s| s.state.sessions.list()).unwrap_or_default()
    }

    /// Signs one device out (by the short id the list shows); false when it is gone.
    pub fn revoke_session(&self, id: &str) -> bool {
        self.lock().server.as_ref().map(|s| s.state.sessions.revoke_prefix(id, None)).unwrap_or(false)
    }

    /// Signs out every device; how many.
    pub fn clear_sessions(&self) -> usize {
        self.lock().server.as_ref().map(|s| s.state.sessions.clear_except(None)).unwrap_or(0)
    }

    /// The newest activity of the running server (downloads, writes, logins).
    pub fn audit(&self, limit: usize) -> Vec<share_core::audit::AuditEntry> {
        self.lock().server.as_ref().map(|s| s.state.audit.list(limit)).unwrap_or_default()
    }

    pub fn clear_audit(&self) {
        if let Some(server) = self.lock().server.as_ref() {
            server.state.audit.clear();
        }
    }

    /// Devices waiting for Approve (the approval mode).
    pub fn pending_devices(&self) -> Vec<share_core::approvals::Pending> {
        self.lock().server.as_ref().map(|s| s.state.approvals.pending()).unwrap_or_default()
    }

    pub fn approve_device(&self, id: &str) -> bool {
        self.lock().server.as_ref().map(|s| s.state.approvals.approve(id)).unwrap_or(false)
    }

    pub fn deny_device(&self, id: &str) -> bool {
        self.lock().server.as_ref().map(|s| s.state.approvals.deny(id)).unwrap_or(false)
    }

    /// Devices trusted by the approval mode.
    pub fn trusted_devices(&self) -> Vec<share_core::approvals::Device> {
        self.lock().server.as_ref().map(|s| s.state.approvals.trusted()).unwrap_or_default()
    }

    pub fn revoke_device(&self, id: &str) -> bool {
        self.lock().server.as_ref().map(|s| s.state.approvals.revoke(id)).unwrap_or(false)
    }

    pub fn scanned(&self) -> bool {
        self.lock().scanned
    }

    /// Looks for share servers for a moment (blocking: the page runs it on a
    /// background thread) and keeps what answered.
    pub fn scan_devices(&self, timeout: Duration) {
        let found = discover(timeout);
        let mut inner = self.lock();
        inner.devices = found;
        inner.scanned = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rf-share-prefs-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn the_default_is_the_whole_computer_and_open() {
        let p = Prefs::default();
        assert!(p.roots.is_empty());
        assert_eq!(p.access(), AccessMode::Open);
        assert!(p.permissions().read);
        assert!(!p.permissions().upload, "read-only by default");
        assert!(!p.auto_start, "sharing starts by hand unless asked for");
    }

    #[test]
    fn a_password_closes_the_share() {
        let p = Prefs { password: "1234".into(), ..Prefs::default() };
        assert_eq!(p.access(), AccessMode::Password("1234".into()));
    }

    #[test]
    fn roots_are_added_once_and_reset_clears_them() {
        let mut p = Prefs::default();
        p.add_root(PathBuf::from(r"D:\Media"));
        p.add_root(PathBuf::from(r"d:\media"));
        assert_eq!(p.roots.len(), 1, "Windows paths ignore case");
        p.reset_roots();
        assert!(p.roots.is_empty(), "back to every drive");
    }

    #[test]
    fn prefs_round_trip_through_the_file() {
        let dir = temp_dir("roundtrip");
        let p = Prefs {
            port: 51234,
            roots: vec![PathBuf::from(r"D:\Media")],
            password: "pw".into(),
            read_only: false,
            show_hidden: true,
            https: true,
            expires_minutes: 5,
            bandwidth_kbps: 100,
            auto_start: true,
            ..Prefs::default()
        };
        p.save(&dir).unwrap();
        assert_eq!(Prefs::load(&dir), p);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
