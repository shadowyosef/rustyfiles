//! Where Link keeps its files on this app: the same data folder as rustyfiles'
//! settings (`RUSTYFILES_CONFIG_DIR` when set, as a portable copy or a test does).
//!
//! The Shadow Notch original read this from `notch-core`; the fork carries its
//! own four lines instead so the Link crates stay independent of the app.

use std::path::PathBuf;

pub fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("RUSTYFILES_CONFIG_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    dirs::config_dir().map(|d| d.join("rustyfiles")).unwrap_or_else(std::env::temp_dir)
}

pub fn ensure_config_dir() -> std::io::Result<()> {
    std::fs::create_dir_all(config_dir())
}
