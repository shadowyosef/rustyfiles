//! What the System service shows and where, kept in `system.toml` of the
//! app's data folder (the caller gives the folder).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The metrics, by id, in the default order.
pub const METRICS: [&str; 7] = ["cpu", "ram", "disk", "net", "temp", "gpu", "quota"];

/// The file's name in the data folder.
pub const FILE_NAME: &str = "system.toml";

pub fn config_path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE_NAME)
}

/// A metric's name in the page (English is the key; ar.json has the Arabic).
pub fn metric_label(id: &str) -> &'static str {
    match id {
        "cpu" => "CPU",
        "ram" => "RAM",
        "disk" => "Disk",
        "net" => "Network",
        "temp" => "Temperature",
        "gpu" => "GPU",
        "quota" => "Quota",
        _ => "?",
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Prefs {
    /// How often the reading is taken, in seconds (1..=60).
    pub update_secs: u32,
    /// The order of the metrics in the page and the taskbar.
    pub order: Vec<String>,
    /// The metrics that show.
    pub shown: Vec<String>,
    /// The interfaces the speed counts (empty: every one that is up).
    pub interfaces: Vec<String>,
    /// A monthly cap in bytes (0: no quota).
    pub quota_bytes: u64,
    /// The quota counts downloads only (else both ways).
    pub quota_down_only: bool,
    /// Where it shows.
    pub tray: bool,
    pub widget: bool,
    pub dock: bool,
    pub services_page: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            update_secs: 2,
            order: METRICS.map(String::from).to_vec(),
            shown: ["cpu", "ram", "disk", "net", "gpu", "quota"].map(String::from).to_vec(),
            interfaces: Vec::new(),
            quota_bytes: 0,
            quota_down_only: false,
            tray: true,
            widget: false,
            dock: false,
            services_page: true,
        }
    }
}

impl Prefs {
    pub fn load(data_dir: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(config_path(data_dir)) else { return Self::default() };
        toml::from_str(&text).unwrap_or_else(|e| {
            log::warn!("system.toml: {e}");
            Self::default()
        })
    }

    pub fn save(&self, data_dir: &Path) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(data_dir)?;
        let path = config_path(data_dir);
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(&path, text.as_bytes())?;
        Ok(path)
    }

    /// The update period, kept sane.
    pub fn period(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.update_secs.clamp(1, 60) as u64)
    }

    /// The metrics to show, in the user's order (an id that is unknown or not
    /// shown is left out).
    pub fn visible(&self) -> Vec<String> {
        let mut order = self.order.clone();
        for id in METRICS {
            if !order.iter().any(|o| o == id) {
                order.push(id.to_string());
            }
        }
        order.into_iter().filter(|id| self.shown.contains(id)).collect()
    }

    pub fn is_shown(&self, id: &str) -> bool {
        self.shown.iter().any(|s| s == id)
    }

    pub fn show(&mut self, id: &str, on: bool) {
        self.shown.retain(|s| s != id);
        if on {
            self.shown.push(id.to_string());
        }
    }

    /// Moves a metric one place up or down in the order.
    pub fn move_metric(&mut self, id: &str, up: bool) {
        let mut order = self.order.clone();
        for m in METRICS {
            if !order.iter().any(|o| o == m) {
                order.push(m.to_string());
            }
        }
        let Some(at) = order.iter().position(|o| o == id) else { return };
        let to = if up { at.saturating_sub(1) } else { (at + 1).min(order.len() - 1) };
        if at != to {
            order.swap(at, to);
        }
        self.order = order;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_visible_ones_follow_the_order_and_the_shown_list() {
        let mut p = Prefs::default();
        p.order = vec!["net".into(), "cpu".into()];
        assert_eq!(p.visible(), vec!["net".to_string(), "cpu".to_string(), "ram".to_string(), "disk".to_string(), "gpu".to_string(), "quota".to_string()]);
        p.show("net", false);
        assert!(!p.visible().contains(&"net".to_string()));
    }

    #[test]
    fn moving_a_metric_stays_in_range() {
        let mut p = Prefs::default();
        p.move_metric("cpu", true);
        assert_eq!(p.order[0], "cpu");
        p.move_metric("cpu", false);
        assert_eq!(p.order[1], "cpu");
    }

    #[test]
    fn prefs_round_trip_through_the_file() {
        let dir = std::env::temp_dir().join(format!("rf-sysmon-prefs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = Prefs { update_secs: 5, quota_bytes: 10 << 30, tray: false, ..Prefs::default() };
        p.save(&dir).unwrap();
        assert_eq!(Prefs::load(&dir), p);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_period_is_clamped() {
        assert_eq!(Prefs { update_secs: 0, ..Prefs::default() }.period().as_secs(), 1);
        assert_eq!(Prefs { update_secs: 1000, ..Prefs::default() }.period().as_secs(), 60);
    }
}
