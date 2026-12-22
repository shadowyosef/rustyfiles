//! The saved job: two folders, a mode, a schedule, a conflict rule and a log.
//!
//! Plain serde data only: the UI edits it, the store writes it, and the engine
//! reads it. Nothing here touches the disk, so the rules stay easy to test.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// How many log lines a job keeps; the oldest lines fall off first.
pub const LOG_LIMIT: usize = 500;

/// One sync job, as saved in `sync_jobs.toml`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Job {
    /// Stable id the UI uses to find the job again.
    pub id: String,
    /// What the user calls it.
    pub name: String,
    /// The first folder.
    pub a: PathBuf,
    /// The second folder.
    pub b: PathBuf,
    pub mode: Mode,
    pub schedule: Schedule,
    pub conflict: Conflict,
    /// Globs kept out of both scans: a file name or a relative path.
    pub exclusions: Vec<String>,
    /// Plan only: nothing on disk is touched.
    pub dry_run: bool,
    /// Deleted files go to `.rf-trash/<time>/` in `b` instead of being removed.
    pub trash: bool,
    pub paused: bool,
    /// When it last ran, RFC 3339 (the UI shows it).
    pub last_run: Option<String>,
    /// What happened, oldest first, at most [`LOG_LIMIT`] lines.
    pub log: Vec<LogEntry>,
}

impl Default for Job {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            a: PathBuf::new(),
            b: PathBuf::new(),
            mode: Mode::default(),
            schedule: Schedule::default(),
            conflict: Conflict::default(),
            exclusions: default_exclusions(),
            dry_run: false,
            // Deleting for good is the one step that cannot be undone, so a new
            // job keeps deletes in the trash unless the user turns that off.
            trash: true,
            paused: false,
            last_run: None,
            log: Vec::new(),
        }
    }
}

impl Job {
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        a: impl Into<PathBuf>,
        b: impl Into<PathBuf>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            a: a.into(),
            b: b.into(),
            ..Self::default()
        }
    }

    /// Appends a log line, dropping the oldest ones over the limit.
    pub fn push_log(&mut self, entry: LogEntry) {
        self.log.push(entry);
        let over = self.log.len().saturating_sub(LOG_LIMIT);
        if over > 0 {
            self.log.drain(..over);
        }
    }

    /// [`Schedule::due`]'s `last` reading, taken from `last_run`.
    pub fn last_run_minutes(&self) -> Option<u32> {
        let at = chrono::DateTime::parse_from_rfc3339(self.last_run.as_deref()?).ok()?;
        minutes(at.timestamp())
    }
}

/// The exclusions a new job starts with.
pub fn default_exclusions() -> Vec<String> {
    // `.rf-trash` holds what a run deleted; syncing it back would undo the delete.
    ["*.tmp", "Thumbs.db", ".git", "node_modules", ".rf-trash"]
        .map(String::from)
        .to_vec()
}

/// The current minute on the clock [`Schedule::due`] reads: whole minutes since
/// the Unix epoch (UTC).
pub fn now_minutes() -> u32 {
    minutes(chrono::Utc::now().timestamp()).unwrap_or(u32::MAX)
}

fn minutes(seconds: i64) -> Option<u32> {
    u32::try_from(seconds.max(0) / 60).ok()
}

/// What a job does with the two folders.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Both ways; a file gone on one side comes back from the other.
    #[default]
    TwoWay,
    /// A → B, and B loses whatever A does not have.
    Mirror,
    /// A → B, and B keeps whatever A does not have.
    Backup,
}

/// When a job runs. `Manual` and `Watch` are driven by the UI; the engine only
/// answers [`Schedule::due`].
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Schedule {
    /// Only when the user presses Sync.
    #[default]
    Manual,
    /// As soon as the folders change (the UI watches them).
    Watch,
    /// Every `minutes` minutes.
    Interval { minutes: u32 },
    /// Once a day at `at` ("HH:MM" on the clock's time of day).
    Daily { at: String },
}

/// One day on the minutes clock. `Daily` reads days this way, so every 1440
/// minutes is a new day.
const DAY: u32 = 24 * 60;

impl Schedule {
    /// Whether it is time to run, given now and the last run on one clock of
    /// whole minutes (see [`now_minutes`] and [`Job::last_run_minutes`]).
    ///
    /// `Watch` is never due here: the UI's watcher starts that run itself.
    /// A job that never ran is due at once, so a closed app catches up.
    pub fn due(&self, now_minutes: u32, last: Option<u32>) -> bool {
        match self {
            Schedule::Manual | Schedule::Watch => false,
            Schedule::Interval { minutes } => {
                // A zero interval would be due every minute; treat it as one.
                let every = (*minutes).max(1);
                last.is_none_or(|last| now_minutes >= last.saturating_add(every))
            }
            Schedule::Daily { at } => {
                let Some(at) = parse_hhmm(at) else {
                    return false;
                };
                let today = now_minutes / DAY * DAY + at;
                let latest = if now_minutes >= today {
                    today
                } else {
                    today.saturating_sub(DAY)
                };
                last.is_none_or(|last| last < latest)
            }
        }
    }
}

/// "HH:MM" as minutes of the day (None when it is not a real time).
fn parse_hhmm(at: &str) -> Option<u32> {
    let (hour, minute) = at.trim().split_once(':')?;
    let hour: u32 = hour.trim().parse().ok()?;
    let minute: u32 = minute.trim().parse().ok()?;
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

/// What wins when both copies changed since the last run.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Conflict {
    /// The newer file overwrites the older one.
    #[default]
    KeepNewest,
    /// The older one is renamed `name.conflict-<time>.ext`, then the newer
    /// one takes the original name, so both versions survive.
    KeepBoth,
    /// Neither is touched; the run logs it.
    Skip,
}

/// One line of a job's log.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct LogEntry {
    /// RFC 3339.
    pub at: String,
    pub kind: LogKind,
    /// The relative path the line is about.
    pub path: String,
    pub message: String,
}

impl LogEntry {
    /// A line stamped with the current UTC time.
    pub fn now(kind: LogKind, path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            at: chrono::Utc::now().to_rfc3339(),
            kind,
            path: path.into(),
            message: message.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LogKind {
    Copied,
    Updated,
    Deleted,
    #[default]
    Skipped,
    Error,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_and_watch_are_never_due() {
        assert!(!Schedule::Manual.due(10_000, None));
        assert!(!Schedule::Watch.due(10_000, Some(0)));
    }

    #[test]
    fn interval_waits_between_runs() {
        let every = Schedule::Interval { minutes: 5 };
        assert!(every.due(100, None), "never ran: run now");
        assert!(!every.due(104, Some(100)));
        assert!(every.due(105, Some(100)));
        assert!(every.due(200, Some(100)));
    }

    #[test]
    fn interval_zero_still_waits_a_minute() {
        let every = Schedule::Interval { minutes: 0 };
        assert!(!every.due(100, Some(100)));
        assert!(every.due(101, Some(100)));
    }

    #[test]
    fn daily_runs_once_a_day_at_its_time() {
        let daily = Schedule::Daily { at: "09:00".into() };
        let day = DAY;
        // Never ran: due at once (the app may have been closed at 09:00).
        assert!(daily.due(day * 3 + 600, None));
        // Last ran yesterday 09:00, now 08:59: not yet.
        assert!(!daily.due(day * 4 + 539, Some(day * 3 + 540)));
        // Now 09:00: due.
        assert!(daily.due(day * 4 + 540, Some(day * 3 + 540)));
        // Already ran today 09:00: not again.
        assert!(!daily.due(day * 4 + 700, Some(day * 4 + 540)));
        // The app was off at 09:00 and opened at 10:00: catch up.
        assert!(daily.due(day * 4 + 600, Some(day * 3 + 540)));
    }

    #[test]
    fn daily_bad_time_never_runs() {
        assert!(!Schedule::Daily { at: "25:00".into() }.due(10_000, None));
        assert!(!Schedule::Daily { at: "later".into() }.due(10_000, None));
    }

    #[test]
    fn log_is_bounded() {
        let mut job = Job::default();
        for i in 0..LOG_LIMIT + 10 {
            job.push_log(LogEntry {
                at: String::new(),
                kind: LogKind::Skipped,
                path: format!("f{i}"),
                message: String::new(),
            });
        }
        assert_eq!(job.log.len(), LOG_LIMIT);
        assert_eq!(job.log[0].path, "f10", "the oldest lines fell off");
    }

    #[test]
    fn saved_jobs_read_back_with_defaults() {
        let job: Job = toml::from_str("id = \"j1\"\nname = \"docs\"\n").unwrap();
        assert_eq!(job.id, "j1");
        assert_eq!(job.mode, Mode::TwoWay);
        assert_eq!(job.schedule, Schedule::Manual);
        assert!(job.exclusions.contains(&"node_modules".to_string()));
        assert!(job.trash);
    }

    #[test]
    fn last_run_reads_on_the_schedule_clock() {
        let job = Job {
            last_run: Some("1970-01-01T01:40:00Z".into()),
            ..Job::default()
        };
        assert_eq!(job.last_run_minutes(), Some(100));
        assert_eq!(Job::default().last_run_minutes(), None);
    }
}
