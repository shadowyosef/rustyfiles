//! The stored azkar data: the adhkar and routines, their counters (one day at
//! a time) and the reminders, kept in `azkar.json` of the app's data folder.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const FILE_NAME: &str = "azkar.json";

pub fn config_path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE_NAME)
}

/// What an item is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// A dhikr read (its `count` is the times it is said).
    Dhikr,
    /// A tasbih (a short phrase, counted).
    Tasbih,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dhikr {
    pub id: String,
    pub text: String,
    /// How many times it is said in one round.
    pub count: u32,
    pub kind: Kind,
    /// Comes with the app (the user's own are false: they can be removed).
    pub builtin: bool,
}

/// A group of adhkar said one after the other.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Routine {
    pub id: String,
    pub name: String,
    /// The adhkar's ids, in order.
    pub items: Vec<String>,
    pub builtin: bool,
}

/// When one item (an dhikr or a routine) is announced.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reminder {
    pub id: String,
    /// The dhikr's or routine's id.
    pub target: String,
    pub enabled: bool,
    /// Every this many minutes (0: only at the times below).
    pub every_minutes: u32,
    /// "HH:MM" times of day.
    pub at: Vec<String>,
    /// A countdown shown with it, in minutes (0: none).
    pub timer_minutes: u32,
}

/// The counts of one day.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Counters {
    /// The day they belong to (local `YYYY-MM-DD`): another day starts them over.
    pub day: String,
    /// Dhikr id → how many times it was counted.
    pub counts: HashMap<String, u32>,
}

impl Counters {
    pub fn today() -> String {
        chrono::Local::now().format("%Y-%m-%d").to_string()
    }

    /// Starts again when the day changed.
    pub fn roll(&mut self) {
        let today = Self::today();
        if self.day != today {
            self.day = today;
            self.counts.clear();
        }
    }

    pub fn of(&self, id: &str) -> u32 {
        self.counts.get(id).copied().unwrap_or(0)
    }

    pub fn bump(&mut self, id: &str) -> u32 {
        self.roll();
        let n = self.counts.entry(id.to_string()).or_insert(0);
        *n = n.saturating_add(1);
        *n
    }

    /// Puts an item's count at `n` (a counter that reached its target stays there).
    pub fn set(&mut self, id: &str, n: u32) -> u32 {
        self.roll();
        self.counts.insert(id.to_string(), n);
        n
    }

    pub fn reset(&mut self, id: &str) {
        self.counts.remove(id);
    }

    pub fn reset_all(&mut self) {
        self.counts.clear();
    }
}

/// Where the reminder shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Place {
    #[default]
    TopRight,
    TopLeft,
    TopCenter,
    BottomRight,
    BottomLeft,
    BottomCenter,
}

impl Place {
    pub const ALL: [Place; 6] = [Place::TopRight, Place::TopLeft, Place::TopCenter, Place::BottomRight, Place::BottomLeft, Place::BottomCenter];

    pub fn label(self) -> &'static str {
        match self {
            Place::TopRight => "top right",
            Place::TopLeft => "top left",
            Place::TopCenter => "top center",
            Place::BottomRight => "bottom right",
            Place::BottomLeft => "bottom left",
            Place::BottomCenter => "bottom center",
        }
    }
}

/// How a reminder looks and sounds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The separate island window (HyperIsland-like, of its own).
    pub island: bool,
    /// A Windows toast.
    pub toast: bool,
    pub place: Place,
    /// 0.5 to 2: the island's size.
    pub scale: f32,
    /// How long it stays, in seconds.
    pub seconds: u32,
    pub sound: bool,
    /// Keep counting after a dhikr's target (off: the counter stops at it).
    pub past_target: bool,
    /// A running routine moves to its next item when one reaches its target.
    pub next_when_done: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            island: true,
            toast: false,
            place: Place::TopRight,
            scale: 1.0,
            seconds: 10,
            sound: true,
            past_target: false,
            next_when_done: true,
        }
    }
}

/// Everything the Azkar service keeps.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub dhikrs: Vec<Dhikr>,
    pub routines: Vec<Routine>,
    pub reminders: Vec<Reminder>,
    pub counters: Counters,
    pub settings: Settings,
}

impl Store {
    /// Reads the file (the preset set when there is none yet).
    pub fn load(data_dir: &Path) -> Self {
        let mut store: Store = std::fs::read_to_string(config_path(data_dir))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        if store.dhikrs.is_empty() && store.routines.is_empty() {
            let (dhikrs, routines) = crate::presets::seed();
            store.dhikrs = dhikrs;
            store.routines = routines;
        }
        store.counters.roll();
        store
    }

    pub fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(data_dir)?;
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(config_path(data_dir), text.as_bytes())
    }

    pub fn dhikr(&self, id: &str) -> Option<&Dhikr> {
        self.dhikrs.iter().find(|d| d.id == id)
    }

    pub fn routine(&self, id: &str) -> Option<&Routine> {
        self.routines.iter().find(|r| r.id == id)
    }

    /// Adds a dhikr of the user's own and gives its id.
    pub fn add_dhikr(&mut self, text: String, count: u32, kind: Kind) -> String {
        let id = new_id("d");
        self.dhikrs.push(Dhikr { id: id.clone(), text, count: count.max(1), kind, builtin: false });
        id
    }

    /// Adds a routine of the user's own and gives its id.
    pub fn add_routine(&mut self, name: String, items: Vec<String>) -> String {
        let id = new_id("r");
        self.routines.push(Routine { id: id.clone(), name, items, builtin: false });
        id
    }

    /// Removes a dhikr of the user's (a builtin stays) and its reminders.
    pub fn remove_dhikr(&mut self, id: &str) -> bool {
        let before = self.dhikrs.len();
        self.dhikrs.retain(|d| d.id != id || d.builtin);
        let changed = self.dhikrs.len() != before;
        if changed {
            self.reminders.retain(|r| r.target != id);
            for routine in &mut self.routines {
                routine.items.retain(|i| i != id);
            }
        }
        changed
    }

    pub fn remove_routine(&mut self, id: &str) -> bool {
        let before = self.routines.len();
        self.routines.retain(|r| r.id != id || r.builtin);
        let changed = self.routines.len() != before;
        if changed {
            self.reminders.retain(|r| r.target != id);
        }
        changed
    }

    /// Counts one item, stopping at its target unless the settings allow past it.
    pub fn bump(&mut self, id: &str) -> u32 {
        let target = self.dhikr(id).map(|d| d.count);
        let past = self.settings.past_target;
        let n = self.counters.bump(id);
        match target {
            Some(target) if !past && n > target => {
                self.counters.set(id, target);
                target
            }
            _ => n,
        }
    }

    /// Changes an item of the user's (a builtin stays as it came) and gives whether it did.
    pub fn update_dhikr(&mut self, id: &str, text: String, count: u32, kind: Kind) -> bool {
        let text = text.trim().to_string();
        if text.is_empty() {
            return false;
        }
        let Some(d) = self.dhikrs.iter_mut().find(|d| d.id == id && !d.builtin) else { return false };
        d.text = text;
        d.count = count.max(1);
        d.kind = kind;
        true
    }

    /// The user's own items as a JSON text: what [`Store::import_dhikrs`] takes back on another machine.
    pub fn export_dhikrs(&self) -> String {
        let items: Vec<&Dhikr> = self.dhikrs.iter().filter(|d| !d.builtin).collect();
        serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".to_string())
    }

    /// Adds the items of an exported text (under new ids: the file's may be another machine's) and gives how many came in.
    /// An item whose text and kind are here already is skipped, so importing the same file twice adds nothing.
    pub fn import_dhikrs(&mut self, json: &str) -> Result<usize, String> {
        let items: Vec<Dhikr> = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let mut added = 0;
        for item in items {
            let text = item.text.trim().to_string();
            if text.is_empty() || self.dhikrs.iter().any(|d| d.text == text && d.kind == item.kind) {
                continue;
            }
            self.add_dhikr(text, item.count.max(1), item.kind);
            added += 1;
        }
        Ok(added)
    }

    /// Today's progress: the items that reached their target, and all of them.
    pub fn summary(&self) -> (usize, usize) {
        let done = self.dhikrs.iter().filter(|d| self.counters.of(&d.id) >= d.count).count();
        (done, self.dhikrs.len())
    }

    /// Adds a reminder for `target`.
    pub fn add_reminder(&mut self, target: String) -> String {
        let id = new_id("m");
        self.reminders.push(Reminder { id: id.clone(), target, enabled: true, every_minutes: 0, at: vec!["08:00".into()], timer_minutes: 0 });
        id
    }

    pub fn remove_reminder(&mut self, id: &str) {
        self.reminders.retain(|r| r.id != id);
    }

    /// The name shown for a reminder's target.
    pub fn target_name(&self, target: &str) -> String {
        if let Some(d) = self.dhikr(target) {
            return d.text.chars().take(40).collect();
        }
        if let Some(r) = self.routine(target) {
            return r.name.clone();
        }
        target.to_string()
    }
}

fn new_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    format!("{prefix}-{now:x}-{}", N.fetch_add(1, Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rf-azkar-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_new_day_starts_the_counts_over() {
        let mut c = Counters { day: "2026-12-21".into(), counts: HashMap::from([("a".to_string(), 5)]) };
        c.roll();
        assert_eq!(c.of("a"), 0, "another day: cleared");
        assert_eq!(c.bump("a"), 1);
        assert_eq!(c.bump("a"), 2);
        c.reset("a");
        assert_eq!(c.of("a"), 0);
    }

    #[test]
    fn the_store_round_trips_and_seeds() {
        let dir = temp("store");
        let mut store = Store::load(&dir);
        assert!(!store.dhikrs.is_empty(), "the presets come with the app");
        let id = store.add_dhikr("سبحان الله وبحمده".into(), 33, Kind::Tasbih);
        store.add_reminder(id.clone());
        store.save(&dir).unwrap();
        let back = Store::load(&dir);
        assert_eq!(back.dhikrs.len(), store.dhikrs.len());
        assert_eq!(back.reminders.len(), 1);
        assert_eq!(back.settings.seconds, 10);
        assert!(!back.settings.past_target, "a new setting is off by default");
        assert!(back.settings.next_when_done, "a routine moves on by default");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_counter_stops_at_its_target_unless_the_settings_allow_past_it() {
        let mut store = Store::default();
        let id = store.add_dhikr("x".into(), 3, Kind::Dhikr);
        assert_eq!((store.bump(&id), store.bump(&id), store.bump(&id)), (1, 2, 3));
        assert_eq!(store.bump(&id), 3, "the target is the last count");
        assert_eq!(store.counters.of(&id), 3);
        store.settings.past_target = true;
        assert_eq!(store.bump(&id), 4, "the setting lets it go on");
    }

    #[test]
    fn only_the_users_own_items_are_changed() {
        let mut store = Store::default();
        let own = store.add_dhikr("mine".into(), 2, Kind::Tasbih);
        assert!(store.update_dhikr(&own, "  changed  ".into(), 0, Kind::Dhikr));
        let d = store.dhikr(&own).unwrap();
        assert_eq!((d.text.as_str(), d.count, d.kind), ("changed", 1, Kind::Dhikr), "the text is trimmed and a count is at least one");
        assert!(!store.update_dhikr(&own, "   ".into(), 5, Kind::Dhikr), "an empty text is refused");
        store.dhikrs.push(Dhikr { id: "b".into(), text: "builtin".into(), count: 1, kind: Kind::Dhikr, builtin: true });
        assert!(!store.update_dhikr("b", "other".into(), 5, Kind::Dhikr), "a builtin stays as it came");
        assert_eq!(store.dhikr("b").unwrap().text, "builtin");
    }

    #[test]
    fn the_users_items_go_out_and_come_back() {
        let mut store = Store::default();
        store.add_dhikr("one".into(), 5, Kind::Dhikr);
        store.add_dhikr("two".into(), 7, Kind::Tasbih);
        store.dhikrs.push(Dhikr { id: "b".into(), text: "builtin".into(), count: 1, kind: Kind::Dhikr, builtin: true });
        let text = store.export_dhikrs();
        assert_eq!(text.matches("\"text\"").count(), 2, "the builtins come with the app already");
        let mut other = Store::default();
        assert_eq!(other.import_dhikrs(&text).unwrap(), 2);
        assert_eq!(other.dhikrs.len(), 2);
        assert!(other.dhikrs.iter().all(|d| !d.builtin && d.id != "b"));
        assert_ne!(other.dhikrs[0].id, store.dhikrs[0].id, "new ids: the file's may be another machine's");
        assert_eq!(other.import_dhikrs(&text).unwrap(), 0, "the same items are not added twice");
        assert!(other.import_dhikrs("not json").is_err());
    }

    #[test]
    fn the_summary_counts_the_items_that_reached_their_target() {
        let mut store = Store::default();
        let a = store.add_dhikr("a".into(), 2, Kind::Dhikr);
        store.add_dhikr("b".into(), 1, Kind::Tasbih);
        assert_eq!(store.summary(), (0, 2));
        store.bump(&a);
        store.bump(&a);
        assert_eq!(store.summary(), (1, 2));
    }

    #[test]
    fn removing_an_item_takes_its_reminders_and_routine_rows() {
        let mut store = Store::default();
        let id = store.add_dhikr("x".into(), 1, Kind::Dhikr);
        let rid = store.add_routine("r".into(), vec![id.clone()]);
        store.add_reminder(id.clone());
        assert!(store.remove_dhikr(&id));
        assert!(store.routine(&rid).unwrap().items.is_empty());
        assert!(store.reminders.is_empty());
    }
}
