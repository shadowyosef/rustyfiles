//! When a reminder is due: pure functions on minutes of the day, tested.

use crate::model::Reminder;

/// "HH:MM" as minutes since midnight (None when it is not a time).
pub fn minutes_of(hhmm: &str) -> Option<u32> {
    let (h, m) = hhmm.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.trim().parse().ok()?, m.trim().parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// Whether `reminder` should fire at `now` (minutes since midnight), if it
/// last fired at `last` (same scale, today; None: never).
///
/// A time of day fires once, when the clock reaches it. "Every N minutes"
/// fires when N minutes passed since the last one (and at once the first time
/// of a run).
pub fn is_due(reminder: &Reminder, now: u32, last: Option<u32>) -> bool {
    if !reminder.enabled {
        return false;
    }
    if reminder.at.iter().filter_map(|t| minutes_of(t)).any(|m| m == now) {
        return true;
    }
    if reminder.every_minutes > 0 {
        return match last {
            Some(last) => now.saturating_sub(last) >= reminder.every_minutes,
            None => true,
        };
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Reminder;

    fn reminder(at: &[&str], every: u32) -> Reminder {
        Reminder {
            id: "m".into(),
            target: "d".into(),
            enabled: true,
            every_minutes: every,
            at: at.iter().map(|s| s.to_string()).collect(),
            timer_minutes: 0,
        }
    }

    #[test]
    fn times_are_read_strictly() {
        assert_eq!(minutes_of("08:30"), Some(8 * 60 + 30));
        assert_eq!(minutes_of(" 23:59 "), Some(23 * 60 + 59));
        assert_eq!(minutes_of("24:00"), None);
        assert_eq!(minutes_of("12:60"), None);
        assert_eq!(minutes_of("noon"), None);
        assert_eq!(minutes_of("8"), None);
    }

    #[test]
    fn a_time_fires_when_the_clock_reaches_it() {
        let r = reminder(&["08:00"], 0);
        assert!(is_due(&r, 8 * 60, None));
        assert!(!is_due(&r, 8 * 60 + 1, Some(8 * 60)));
        assert!(!is_due(&r, 7 * 60 + 59, None));
    }

    #[test]
    fn every_n_minutes_uses_the_last_one() {
        let r = reminder(&[], 30);
        assert!(is_due(&r, 0, None), "the first of a run");
        assert!(!is_due(&r, 29, Some(0)));
        assert!(is_due(&r, 30, Some(0)));
        assert!(is_due(&r, 90, Some(30)));
    }

    #[test]
    fn a_disabled_reminder_never_fires() {
        let mut r = reminder(&["08:00"], 10);
        r.enabled = false;
        assert!(!is_due(&r, 8 * 60, None));
    }
}
