//! The month's data use, and the cap the user set: kept in `quota.toml` of the
//! data folder, read and written by the page as the network moves.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const FILE_NAME: &str = "quota.toml";

pub fn config_path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE_NAME)
}

/// The month the counters belong to (`2026-12`, local time).
pub fn current_month() -> String {
    chrono::Local::now().format("%Y-%m").to_string()
}

/// What the month used.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Usage {
    pub month: String,
    pub down: u64,
    pub up: u64,
}

impl Usage {
    /// Reads the file (the local month when it is not there).
    pub fn load(data_dir: &Path) -> Self {
        let mut usage = std::fs::read_to_string(config_path(data_dir))
            .ok()
            .and_then(|text| toml::from_str::<Usage>(&text).ok())
            .unwrap_or_default();
        usage.roll(&current_month());
        usage
    }

    pub fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(data_dir)?;
        let text = toml::to_string(self).map_err(std::io::Error::other)?;
        std::fs::write(config_path(data_dir), text.as_bytes())
    }

    /// A new month starts the counters over.
    pub fn roll(&mut self, month: &str) {
        if self.month != month {
            self.month = month.to_string();
            self.down = 0;
            self.up = 0;
        }
    }

    /// Adds one reading's bytes (rolling the month first).
    pub fn add(&mut self, month: &str, down: u64, up: u64) {
        self.roll(month);
        self.down = self.down.saturating_add(down);
        self.up = self.up.saturating_add(up);
    }

    /// The bytes counted against the cap.
    pub fn used(&self, down_only: bool) -> u64 {
        if down_only { self.down } else { self.down.saturating_add(self.up) }
    }
}

/// The part of the cap used (0..=1), or None when there is no cap.
pub fn fraction(quota: u64, used: u64) -> Option<f32> {
    (quota > 0).then(|| (used as f32 / quota as f32).clamp(0., 1.))
}

/// The cap left, or None when there is no cap.
pub fn remaining(quota: u64, used: u64) -> Option<u64> {
    (quota > 0).then(|| quota.saturating_sub(used))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_month_starts_over() {
        let mut u = Usage { month: "2026-11".into(), down: 10, up: 5 };
        u.add("2026-12", 3, 2);
        assert_eq!(u, Usage { month: "2026-12".into(), down: 3, up: 2 });
        u.add("2026-12", 1, 1);
        assert_eq!((u.down, u.up), (4, 3));
    }

    #[test]
    fn downloads_only_or_both() {
        let u = Usage { month: "2026-12".into(), down: 10, up: 5 };
        assert_eq!(u.used(true), 10);
        assert_eq!(u.used(false), 15);
    }

    #[test]
    fn no_cap_means_no_fraction() {
        assert_eq!(fraction(0, 100), None);
        assert_eq!(remaining(0, 100), None);
        assert_eq!(fraction(100, 50), Some(0.5));
        assert_eq!(fraction(100, 200), Some(1.0));
        assert_eq!(remaining(100, 30), Some(70));
        assert_eq!(remaining(100, 200), Some(0));
    }

    #[test]
    fn usage_round_trips_through_the_file() {
        let dir = std::env::temp_dir().join(format!("rf-sysmon-quota-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let u = Usage { month: current_month(), down: 7, up: 3 };
        u.save(&dir).unwrap();
        assert_eq!(Usage::load(&dir), u);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
