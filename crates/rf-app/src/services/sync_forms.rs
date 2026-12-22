//! The Sync page and wizard's shared words and small parsers: how a mode, a
//! schedule and a conflict rule read, the exclusions text, and the name a job
//! gets when the user leaves it empty.

use std::path::Path;

use rf_sync::{Conflict, Job, Mode, Schedule};

use crate::t;

/// What a new job leaves out of both scans: temp files, version folders, git,
/// build output, and the two Windows system folders no backup should copy.
pub const DEFAULT_EXCLUSIONS: &str =
    "*.tmp, Thumbs.db, .git, node_modules, target, $RECYCLE.BIN, System Volume Information";

pub fn mode_label(mode: Mode) -> String {
    match mode {
        Mode::TwoWay => t!("Two Way"),
        Mode::Mirror => t!("Mirror"),
        Mode::Backup => t!("Backup"),
    }
    .to_string()
}

pub fn schedule_label(schedule: &Schedule) -> String {
    match schedule {
        Schedule::Manual => t!("Manual").to_string(),
        Schedule::Watch => t!("Watch").to_string(),
        Schedule::Interval { minutes } => t!("Every {n} min").replace("{n}", &minutes.to_string()),
        Schedule::Daily { at } => format!("{} {}", t!("Daily at"), engine_to_local(at)),
    }
}

pub fn conflict_label(conflict: Conflict) -> String {
    match conflict {
        Conflict::KeepNewest => t!("Keep Newest"),
        Conflict::KeepBoth => t!("Keep Both"),
        Conflict::Skip => t!("Skip"),
    }
    .to_string()
}

/// The exclusions as the wizard's text box shows them.
pub fn exclusions_text(exclusions: &[String]) -> String {
    exclusions.join(", ")
}

/// A comma (or line) separated list, trimmed, without the empty or repeated ones.
pub fn parse_exclusions(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in text.split([',', '\n']) {
        let part = part.trim();
        if !part.is_empty() && !out.iter().any(|seen| seen == part) {
            out.push(part.to_string());
        }
    }
    out
}

/// "HH:MM" that a `Schedule::Daily` can read.
pub fn valid_time(text: &str) -> bool {
    let Some((hour, minute)) = text.trim().split_once(':') else { return false };
    let (Ok(hour), Ok(minute)) = (hour.trim().parse::<u32>(), minute.trim().parse::<u32>()) else {
        return false;
    };
    hour < 24 && minute < 60
}

/// The engine schedules on UTC minutes (`rf_sync::now_minutes`), but the user
/// types the "HH:MM" on their own clock: these two convert, so a daily job runs
/// at the time the user reads. The offset is today's (a DST change moves a
/// saved job by an hour until it is saved again).
pub fn local_to_engine(at: &str) -> String {
    shift(at, -offset_minutes())
}

pub fn engine_to_local(at: &str) -> String {
    shift(at, offset_minutes())
}

fn offset_minutes() -> i64 {
    chrono::Local::now().offset().local_minus_utc() as i64 / 60
}

fn shift(at: &str, by: i64) -> String {
    let Some((hour, minute)) = at.trim().split_once(':') else { return at.to_string() };
    let (Ok(hour), Ok(minute)) = (hour.trim().parse::<i64>(), minute.trim().parse::<i64>()) else {
        return at.to_string();
    };
    let minutes = (hour * 60 + minute + by).rem_euclid(24 * 60);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// The name a job gets when the user left it empty: its two folders, with the
/// arrow its mode goes.
pub fn generated_name(job: &Job) -> String {
    let arrow = if job.mode == Mode::TwoWay { "↔" } else { "→" };
    format!("{} {arrow} {}", folder_name(&job.a), folder_name(&job.b))
}

fn folder_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

/// A job id no saved job has (the time, then a counter for two made in one millisecond).
pub fn new_id(existing: &[Job]) -> String {
    let base = format!("sync-{}", chrono::Utc::now().timestamp_millis());
    let mut id = base.clone();
    let mut n = 2;
    while existing.iter().any(|job| job.id == id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// The last run as the page shows it (local time, to the minute).
pub fn last_run_text(last: Option<&str>) -> Option<String> {
    let at = chrono::DateTime::parse_from_rfc3339(last?).ok()?;
    Some(at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn exclusions_are_split_clean_and_unique() {
        assert_eq!(parse_exclusions(" *.tmp , .git,, *.tmp\nnode_modules "), vec!["*.tmp", ".git", "node_modules"]);
        assert!(parse_exclusions("  ,  ").is_empty());
        assert_eq!(exclusions_text(&["a".into(), "b".into()]), "a, b");
    }

    #[test]
    fn a_daily_time_is_hh_mm_only() {
        assert!(valid_time("09:00"));
        assert!(valid_time(" 23:59 "));
        assert!(!valid_time("24:00"));
        assert!(!valid_time("9:60"));
        assert!(!valid_time("nine"));
        assert!(!valid_time("09"));
    }

    #[test]
    fn an_empty_name_comes_from_the_folders() {
        let job = Job { a: PathBuf::from(r"D:\Photos"), b: PathBuf::from(r"E:\Backup"), ..Job::default() };
        assert_eq!(generated_name(&job), "Photos ↔ Backup");
        let mirror = Job { mode: Mode::Mirror, ..job };
        assert_eq!(generated_name(&mirror), "Photos → Backup");
    }

    #[test]
    fn a_new_id_never_repeats_a_saved_one() {
        let taken = Job { id: format!("sync-{}", chrono::Utc::now().timestamp_millis()), ..Job::default() };
        assert_ne!(new_id(std::slice::from_ref(&taken)), taken.id);
        assert!(!new_id(&[]).is_empty());
    }

    #[test]
    fn the_engine_time_round_trips_a_local_time() {
        for at in ["00:00", "09:00", "23:59"] {
            assert_eq!(engine_to_local(&local_to_engine(at)), at);
        }
        assert_eq!(local_to_engine("later"), "later", "an unreadable time is kept as it is");
    }

    #[test]
    fn a_last_run_reads_only_from_a_real_stamp() {
        assert!(last_run_text(Some("2026-12-22T12:00:00Z")).is_some());
        assert!(last_run_text(Some("yesterday")).is_none());
        assert!(last_run_text(None).is_none());
    }
}
