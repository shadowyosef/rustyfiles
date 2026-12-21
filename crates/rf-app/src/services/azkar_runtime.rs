//! The Azkar service's data: the store of `rf_azkar` (adhkar, routines,
//! reminders, the day's counters and the settings) kept once for the whole app.
//!
//! The page reads a copy, and every change goes back through here, so two
//! places never write the file over each other. Writes go to a thread of their
//! own: a click counts at once and the disk is never waited on.

use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use rf_azkar::{Settings, Store};

use super::runtime::data_dir;

/// The store, the reminder targets that fired on which minute of the day, and
/// the day those minutes belong to (a new day starts them over, as it does the
/// counters).
struct Inner {
    store: Store,
    fired: HashMap<String, u32>,
    day: String,
}

/// The one Azkar runtime of this app run (cheap to clone: the state is shared).
#[derive(Clone)]
pub struct AzkarRuntime(Arc<Mutex<Inner>>);

static RUNTIME: OnceLock<AzkarRuntime> = OnceLock::new();

/// The process-wide runtime, made on first use (it reads `azkar.json` once).
pub fn runtime() -> &'static AzkarRuntime {
    RUNTIME.get_or_init(|| {
        AzkarRuntime(Arc::new(Mutex::new(Inner {
            store: Store::load(&data_dir()),
            fired: HashMap::new(),
            day: rf_azkar::Counters::today(),
        })))
    })
}

/// The minute of the day now (0..1440): what `is_due` compares.
pub fn now_minutes() -> u32 {
    use chrono::Timelike as _;
    let now = chrono::Local::now();
    now.hour() * 60 + now.minute()
}

impl AzkarRuntime {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The store as the page draws it (a copy: the page reads it without
    /// holding the lock).
    pub fn store(&self) -> Store {
        let mut inner = self.lock();
        inner.store.counters.roll();
        inner.store.clone()
    }

    /// Counts one item and gives its new count (it stops at the item's target unless the settings allow past it).
    pub fn bump(&self, id: &str) -> u32 {
        let mut inner = self.lock();
        let n = inner.store.bump(id);
        save_soon(inner.store.clone());
        n
    }

    pub fn reset(&self, id: &str) {
        let mut inner = self.lock();
        inner.store.counters.reset(id);
        save_soon(inner.store.clone());
    }

    pub fn reset_all(&self) {
        let mut inner = self.lock();
        inner.store.counters.reset_all();
        save_soon(inner.store.clone());
    }

    /// The reminder display's settings (a copy: the island reads them without the store).
    pub fn settings(&self) -> Settings {
        self.lock().store.settings.clone()
    }

    /// Keeps the reminder window's settings.
    pub fn save_settings(&self, settings: Settings) {
        let mut inner = self.lock();
        inner.store.settings = settings;
        save_soon(inner.store.clone());
    }

    /// Writes the store now (the writer does it after every change too; this
    /// is for a caller that wants the file on the disk before it goes on).
    #[allow(dead_code)] // part of the runtime's API: the reminder window saves before it shows
    pub fn save_store(&self) {
        let store = self.store();
        if let Err(e) = store.save(&data_dir()) {
            log::warn!("azkar.json: {e}");
        }
    }

    /// Makes one change (add, remove, toggle...) and gives the store after it.
    pub fn update(&self, change: impl FnOnce(&mut Store)) -> Store {
        let mut inner = self.lock();
        change(&mut inner.store);
        let store = inner.store.clone();
        save_soon(store.clone());
        store
    }

    /// The reminders due at `now` (minutes of the day), as their target and
    /// its name.
    pub fn due(&self, now: u32) -> Vec<(String, String)> {
        let mut inner = self.lock();
        let Inner { store, fired, day } = &mut *inner;
        due_at(store, fired, day, now)
    }

    /// Marks a target as announced on `now`: it is not announced again this
    /// minute, and "every N minutes" counts from it.
    pub fn mark_fired(&self, id: &str, now: u32) {
        let mut inner = self.lock();
        inner.fired.insert(id.to_string(), now);
    }
}

/// The due reminders of `store`, as (target, its name). A target is announced
/// once a minute, and a new day starts the remembered times over.
fn due_at(store: &Store, fired: &mut HashMap<String, u32>, day: &mut String, now: u32) -> Vec<(String, String)> {
    let today = rf_azkar::Counters::today();
    if *day != today {
        *day = today;
        fired.clear();
    }
    store
        .reminders
        .iter()
        .filter(|r| fired.get(&r.target) != Some(&now) && rf_azkar::is_due(r, now, fired.get(&r.target).copied()))
        .map(|r| (r.target.clone(), store.target_name(&r.target)))
        .collect()
}

/// Writes the newest store on a thread of its own: a burst of clicks writes
/// once, and the last copy always wins.
fn save_soon(store: Store) {
    static WRITER: OnceLock<Sender<Store>> = OnceLock::new();
    let tx = WRITER.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Store>();
        std::thread::spawn(move || {
            while let Ok(store) = rx.recv() {
                let mut newest = store;
                while let Ok(next) = rx.try_recv() {
                    newest = next;
                }
                if let Err(e) = newest.save(&data_dir()) {
                    log::warn!("azkar.json: {e}");
                }
            }
        });
        tx
    });
    let _ = tx.send(store);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_azkar::Kind;

    #[test]
    fn a_reminder_is_announced_once_a_minute_and_a_new_day_starts_over() {
        let mut store = Store::default();
        let id = store.add_dhikr("سُبْحَانَ اللَّهِ".into(), 33, Kind::Tasbih);
        let reminder = store.add_reminder(id.clone());
        if let Some(r) = store.reminders.iter_mut().find(|r| r.id == reminder) {
            r.at = vec!["08:00".into()];
            r.every_minutes = 0;
        }
        let mut fired = HashMap::new();
        let mut day = rf_azkar::Counters::today();
        let now = 8 * 60;
        assert_eq!(due_at(&store, &mut fired, &mut day, now).len(), 1);
        fired.insert(id.clone(), now);
        assert!(due_at(&store, &mut fired, &mut day, now).is_empty(), "the same minute is announced once");
        day = "2000-01-01".into();
        assert_eq!(due_at(&store, &mut fired, &mut day, now).len(), 1, "a new day starts the times over");
    }

    #[test]
    fn now_is_a_minute_of_the_day() {
        assert!(now_minutes() < 24 * 60);
    }
}
