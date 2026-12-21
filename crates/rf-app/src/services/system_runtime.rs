//! The System service's state: its preferences, the month's use and the last
//! reading of the machine. One runtime for the whole app, so the page, the tray
//! and the Dock read the same numbers.

use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use rf_sysmon::{Monitor, Prefs, Snapshot, Usage, quota};

use super::runtime::data_dir;

struct Inner {
    prefs: Prefs,
    usage: Usage,
    monitor: Option<Monitor>,
    last: Snapshot,
    sampled: Option<Instant>,
    saved: Option<Instant>,
}

/// The one runtime of this app run (cheap to clone: the state is shared).
#[derive(Clone)]
pub struct SystemRuntime(Arc<Mutex<Inner>>);

static RUNTIME: OnceLock<SystemRuntime> = OnceLock::new();

pub fn runtime() -> &'static SystemRuntime {
    RUNTIME.get_or_init(|| {
        let dir = data_dir();
        SystemRuntime(Arc::new(Mutex::new(Inner {
            prefs: Prefs::load(&dir),
            usage: Usage::load(&dir),
            monitor: Monitor::new(),
            last: Snapshot::default(),
            sampled: None,
            saved: None,
        })))
    })
}

impl SystemRuntime {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn prefs(&self) -> Prefs {
        self.lock().prefs.clone()
    }

    /// Saves the preferences in memory and in `system.toml`.
    pub fn save_prefs(&self, prefs: Prefs) -> std::io::Result<()> {
        prefs.save(&data_dir())?;
        self.lock().prefs = prefs;
        Ok(())
    }

    pub fn usage(&self) -> Usage {
        self.lock().usage.clone()
    }

    pub fn snapshot(&self) -> Snapshot {
        self.lock().last.clone()
    }

    pub fn interfaces(&self) -> Vec<String> {
        self.lock().monitor.as_ref().map(|m| m.interfaces()).unwrap_or_default()
    }

    /// Reads the machine now, or gives the last reading when the period has
    /// not passed. The quota gets the bytes of every new reading.
    pub fn sample(&self) -> Snapshot {
        let mut inner = self.lock();
        if inner.sampled.is_some_and(|at| at.elapsed() < inner.prefs.period()) {
            return inner.last.clone();
        }
        let chosen = inner.prefs.interfaces.clone();
        let Some(monitor) = inner.monitor.as_mut() else {
            return inner.last.clone();
        };
        let snapshot = monitor.sample(&chosen);
        let month = quota::current_month();
        inner.usage.add(&month, snapshot.down_delta, snapshot.up_delta);
        if inner.saved.is_none_or(|at| at.elapsed() >= Duration::from_secs(30)) {
            let _ = inner.usage.save(&data_dir());
            inner.saved = Some(Instant::now());
        }
        inner.last = snapshot.clone();
        inner.sampled = Some(Instant::now());
        snapshot
    }

    /// Starts the month's counters over.
    pub fn reset_usage(&self) {
        let mut inner = self.lock();
        inner.usage = Usage { month: quota::current_month(), down: 0, up: 0 };
        let _ = inner.usage.save(&data_dir());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_quiet() {
        let p = Prefs::default();
        assert!(p.services_page);
        assert!(!p.widget && !p.dock, "new surfaces are off until chosen");
        assert_eq!(p.period().as_secs(), 2);
    }
}
