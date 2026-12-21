//! Web Share's settings: the shared folder, the port, the sign-in and whether
//! the server may write. Kept in `services.toml` of the app's data folder (the
//! caller gives the folder), apart from the app's own `settings.toml` so a
//! fork's file is one place to look at and easy to carry to another machine.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::ShareError;

/// The port the server listens on until the user picks another.
pub const DEFAULT_PORT: u16 = 47800;

/// The file's name in the data folder.
pub const FILE_NAME: &str = "services.toml";

/// Where the settings live: `<data folder>/services.toml`.
pub fn config_path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE_NAME)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ShareConfig {
    /// The folder served. `None`: not chosen yet, and the server does not start.
    pub root: Option<PathBuf>,
    pub port: u16,
    pub username: String,
    /// Argon2's PHC string (`$argon2id$…`). Empty: no password set yet.
    pub password_hash: String,
    /// Read-only: listing and downloading only.
    pub read_only: bool,
}

impl Default for ShareConfig {
    fn default() -> Self {
        Self { root: None, port: DEFAULT_PORT, username: "rustyfiles".to_string(), password_hash: String::new(), read_only: true }
    }
}

impl ShareConfig {
    /// Reads the file, or the defaults when it is not there (or not readable as
    /// one: a broken file must not keep the app from opening).
    pub fn load(data_dir: &Path) -> Self {
        let path = config_path(data_dir);
        let Ok(text) = std::fs::read_to_string(&path) else { return Self::default() };
        match toml::from_str::<ShareConfig>(&text) {
            Ok(mut c) => {
                if c.port == 0 {
                    c.port = DEFAULT_PORT;
                }
                c
            }
            Err(e) => {
                log::warn!("services.toml: {e}");
                Self::default()
            }
        }
    }

    /// Writes the file (the folder is made when it is not there).
    pub fn save(&self, data_dir: &Path) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(data_dir)?;
        let path = config_path(data_dir);
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(&path, text.as_bytes())?;
        Ok(path)
    }

    /// Whether the server has what it needs: a folder that is there, a user name
    /// and a password.
    pub fn ready(&self) -> Result<(), ShareError> {
        match &self.root {
            Some(r) if r.is_dir() => {}
            Some(r) => return Err(ShareError::NoRoot(r.display().to_string())),
            None => return Err(ShareError::NoRoot("(none chosen)".into())),
        }
        if self.username.trim().is_empty() || self.password_hash.is_empty() {
            return Err(ShareError::NoPassword);
        }
        Ok(())
    }

    /// The address shown in the page's header: the port with the LAN IP.
    pub fn shown_port(&self) -> u16 {
        if self.port == 0 { DEFAULT_PORT } else { self.port }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rf-services-config-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn defaults_are_safe() {
        let c = ShareConfig::default();
        assert_eq!(c.port, DEFAULT_PORT);
        assert!(c.read_only);
        assert!(c.root.is_none());
        assert!(matches!(c.ready(), Err(ShareError::NoRoot(_))));
    }

    #[test]
    fn round_trips_through_the_file() {
        let dir = temp_dir("roundtrip");
        let root = dir.join("shared");
        std::fs::create_dir_all(&root).unwrap();
        let c = ShareConfig { root: Some(root), port: 51234, username: "me".into(), password_hash: "$argon2id$x".into(), read_only: false };
        c.save(&dir).unwrap();
        let back = ShareConfig::load(&dir);
        assert_eq!(c, back);
        assert!(back.ready().is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_or_broken_file_falls_back() {
        let dir = temp_dir("broken");
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(ShareConfig::load(&dir), ShareConfig::default());
        std::fs::write(config_path(&dir), b"this is not toml [").unwrap();
        assert_eq!(ShareConfig::load(&dir), ShareConfig::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ready_needs_a_password() {
        let mut c = ShareConfig { root: Some(std::env::temp_dir()), ..ShareConfig::default() };
        assert!(matches!(c.ready(), Err(ShareError::NoPassword)));
        c.password_hash = "$argon2id$x".into();
        assert!(c.ready().is_ok());
    }
}
