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
    /// The user edited [`roots`](Self::roots): an empty list then means
    /// nothing is shared, instead of the app's home-folder default.
    #[serde(default, skip_serializing_if = "is_false")]
    pub roots_edited: bool,
    /// May paired devices write into the shared folders?
    pub allow_write: bool,
    /// May paired devices exchange clipboard text with us? On by default as
    /// requested so both devices stay in sync once paired.
    pub allow_clipboard: bool,
    /// Maximum number of clipboard history entries kept per device.
    #[serde(default = "default_clipboard_limit")]
    pub clipboard_limit: usize,
    /// The pairing PIN. Empty means the server makes a fresh random one at
    /// start and reports it through its `Started` event.
    pub pin: String,
    /// This device's random id (32 hex), made once and kept in the file:
    /// discovery announces it and a trusted peer remembers it. Empty in a
    /// fresh default; [`Settings::load`] fills and saves it.
    pub device: String,
    /// Offer mutual-code pairing? Off by default: it is a new layer, and the
    /// PIN flow keeps working either way.
    pub pairing_enabled: bool,
    /// Start the server with the app? The user can stop it for this run.
    pub server_auto_start: bool,
    /// What this device is (storage, battery, the network...), for the
    /// greeting. The app fills it before starting the server; it is not
    /// saved: the machine's state is read again every run.
    #[serde(skip)]
    pub info: crate::proto::DeviceInfo,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            name: computer_name(),
            roots: Vec::new(),
            roots_edited: false,
            allow_write: false,
            allow_clipboard: true,
            clipboard_limit: default_clipboard_limit(),
            pin: String::new(),
            device: String::new(),
            pairing_enabled: false,
            server_auto_start: true,
            info: crate::proto::DeviceInfo::default(),
        }
    }
}

impl Settings {
    /// Reads `<dir>/device-sync.toml`; a missing file is the default settings.
    ///
    /// The device id is made here, once, and saved: it is the identity a
    /// trusted peer remembers, so it must not change with every run. A
    /// read-only folder still returns a working id for this run.
    pub fn load(dir: &Path) -> Result<Self, String> {
        let path = dir.join(FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
        };
        let mut settings: Self = if text.is_empty() {
            Self::default()
        } else {
            toml::from_str(text.trim_start_matches('\u{feff}'))
                .map_err(|error| format!("cannot parse {}: {error}", path.display()))?
        };
        if settings.device.is_empty() {
            settings.device = crate::identity::new_device()?;
            let _ = settings.save(dir);
        }
        Ok(settings)
    }

    /// The device id, made in memory when the caller built the settings
    /// itself (the server uses this). Save the settings to keep it.
    pub fn ensure_device(&mut self) -> Result<String, String> {
        if self.device.is_empty() {
            self.device = crate::identity::new_device()?;
        }
        Ok(self.device.clone())
    }

    /// The short readable fingerprint shown to the user.
    pub fn fingerprint(&self) -> String {
        crate::identity::fingerprint(&self.device)
    }

    /// What a paired peer may do here, as the greeting announces it: reading
    /// the shared folders is always allowed, writing and the clipboard only
    /// when the user turned them on.
    pub fn permissions(&self) -> Vec<String> {
        let mut permissions = vec![crate::proto::DeviceInfo::READ.to_string()];
        if self.allow_write {
            permissions.push(crate::proto::DeviceInfo::WRITE.to_string());
        }
        if self.allow_clipboard {
            permissions.push(crate::proto::DeviceInfo::CLIPBOARD.to_string());
        }
        permissions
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

/// Keeps a false switch out of the saved file (the default is the absence).
fn is_false(value: &bool) -> bool {
    !*value
}

fn default_clipboard_limit() -> usize {
    100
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
        assert!(settings.allow_clipboard);
        assert_eq!(settings.clipboard_limit, 100);
        assert!(settings.roots.is_empty());
        assert!(!settings.roots_edited, "the home-folder default applies until the user edits the list");
        assert!(!settings.name.is_empty());
        assert!(!settings.pairing_enabled, "the new layer is off by default");
        assert!(settings.server_auto_start);
        assert!(settings.device.is_empty());
    }

    #[test]
    fn saves_and_loads() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            port: 45999,
            name: "laptop".into(),
            roots: vec![PathBuf::from("D:\\shared")],
            roots_edited: true,
            allow_write: true,
            allow_clipboard: true,
            clipboard_limit: 150,
            pin: "123456".into(),
            device: "0123456789abcdef0123456789abcdef".into(),
            pairing_enabled: true,
            server_auto_start: false,
            info: crate::proto::DeviceInfo::default(),
        };
        settings.save(dir.path()).unwrap();
        assert_eq!(Settings::load(dir.path()).unwrap(), settings);
        let text = std::fs::read_to_string(dir.path().join(FILE)).unwrap();
        assert!(text.starts_with("port = "));
        assert!(!text.starts_with('\u{feff}'));
    }

    #[test]
    fn a_missing_file_is_the_default_plus_a_saved_device_id() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings::load(dir.path()).unwrap();
        assert_eq!(settings.port, DEFAULT_PORT);
        assert_eq!(settings.device.len(), 32);
        // The id is written once and is the same on the next load.
        assert!(dir.path().join(FILE).exists());
        assert_eq!(Settings::load(dir.path()).unwrap().device, settings.device);
        assert_eq!(settings.fingerprint().len(), 8);
    }

    #[test]
    fn older_files_keep_their_values_and_get_new_defaults() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), "port = 45000\nallow_write = true\n").unwrap();
        let settings = Settings::load(dir.path()).unwrap();
        assert_eq!(settings.port, 45000);
        assert!(settings.allow_write);
        assert!(settings.allow_clipboard);
        assert_eq!(settings.clipboard_limit, 100);
        assert!(!settings.roots_edited, "an old file keeps the default");
        assert_eq!(settings.name, Settings::default().name);
        assert_eq!(settings.device.len(), 32);
        assert!(!settings.pairing_enabled);
        assert!(settings.server_auto_start);
    }

    #[test]
    fn permissions_follow_the_switches() {
        use crate::proto::DeviceInfo;
        let mut settings = Settings::default();
        settings.allow_clipboard = false;
        assert_eq!(settings.permissions(), vec![DeviceInfo::READ.to_string()]);
        settings.allow_write = true;
        assert_eq!(
            settings.permissions(),
            vec![DeviceInfo::READ.to_string(), DeviceInfo::WRITE.to_string()]
        );
        settings.allow_clipboard = true;
        assert_eq!(
            settings.permissions(),
            vec![
                DeviceInfo::READ.to_string(),
                DeviceInfo::WRITE.to_string(),
                DeviceInfo::CLIPBOARD.to_string()
            ]
        );
    }

    #[test]
    fn the_device_info_is_not_saved() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            info: crate::proto::DeviceInfo::basic("laptop", "windows"),
            ..Settings::default()
        };
        settings.save(dir.path()).unwrap();
        assert_eq!(
            Settings::load(dir.path()).unwrap().info,
            crate::proto::DeviceInfo::default()
        );
    }

    #[test]
    fn ensure_device_fills_only_when_missing() {
        let mut settings = Settings::default();
        let made = settings.ensure_device().unwrap();
        assert_eq!(made.len(), 32);
        assert_eq!(settings.ensure_device().unwrap(), made);
    }
}
