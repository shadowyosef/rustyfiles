//! Device Sync settings, stored with the other config as `device-sync.toml`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::proto::DEFAULT_PORT;

/// The file name inside the app's config folder.
pub const FILE: &str = "device-sync.toml";

/// Everything one device needs to run its side of Device Sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// TCP port; 0 lets the tests (or a second instance) pick a free one.
    pub port: u16,
    /// This device's name, shown to the other side.
    pub name: String,
    /// The folders shared with paired devices.
    pub roots: Vec<PathBuf>,
    /// May paired devices write into the shared folders?
    pub allow_write: bool,
    /// May paired devices exchange clipboard text with us? Off until the
    /// user turns it on - receiving someone else's clipboard is a big step.
    pub allow_clipboard: bool,
    /// The pairing PIN. Empty means the server makes a fresh random one at
    /// start and reports it through its `Started` event.
    pub pin: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            name: computer_name(),
            roots: Vec::new(),
            allow_write: false,
            allow_clipboard: false,
            pin: String::new(),
        }
    }
}

impl Settings {
    /// Reads `<dir>/device-sync.toml`; a missing file is the default settings.
    pub fn load(dir: &Path) -> Result<Self, String> {
        let path = dir.join(FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
        };
        toml::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|error| format!("cannot parse {}: {error}", path.display()))
    }

    /// Writes `<dir>/device-sync.toml` as UTF-8 (no BOM), creating `dir`.
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir)
            .map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
        let text = toml::to_string_pretty(self).map_err(|error| error.to_string())?;
        let path = dir.join(FILE);
        std::fs::write(&path, text)
            .map_err(|error| format!("cannot write {}: {error}", path.display()))
    }
}

/// The computer's name, or "device" where the system does not tell us.
fn computer_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "device".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_conservative() {
        let settings = Settings::default();
        assert_eq!(settings.port, DEFAULT_PORT);
        assert!(!settings.allow_write);
        assert!(!settings.allow_clipboard);
        assert!(settings.roots.is_empty());
        assert!(!settings.name.is_empty());
    }

    #[test]
    fn saves_and_loads() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            port: 45999,
            name: "laptop".into(),
            roots: vec![PathBuf::from("D:\\shared")],
            allow_write: true,
            allow_clipboard: true,
            pin: "123456".into(),
        };
        settings.save(dir.path()).unwrap();
        assert_eq!(Settings::load(dir.path()).unwrap(), settings);
        let text = std::fs::read_to_string(dir.path().join(FILE)).unwrap();
        assert!(text.starts_with("port = "));
        assert!(!text.starts_with('\u{feff}'));
    }

    #[test]
    fn a_missing_file_is_the_default() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Settings::load(dir.path()).unwrap(), Settings::default());
    }

    #[test]
    fn older_files_keep_their_values_and_get_new_defaults() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), "port = 45000\nallow_write = true\n").unwrap();
        let settings = Settings::load(dir.path()).unwrap();
        assert_eq!(settings.port, 45000);
        assert!(settings.allow_write);
        assert!(!settings.allow_clipboard);
        assert_eq!(settings.name, Settings::default().name);
    }
}
