//! The Azkar reminder display: an island of its own and, when the settings say so, a Windows toast.
//!
//! WHY an island of its own: the Dock's HyperIsland lives in the Dock's process and only while the
//! Dock runs, but a reminder belongs to the file manager and must show with the Dock off. This is a
//! borderless, always-on-top, never-activated pop-up that stays hidden between reminders: the tick
//! in its view looks for due ones twice a minute, so no window is made or lost per reminder.
//!
//! WHAT RUNS: one hidden window whose timer wakes every half minute, and the seconds a reminder is
//! shown. Nothing is drawn while it is hidden. The Windows window itself is in `azkar_island_win`;
//! what stays here is the queue and the place, which a test can read on any machine.

use gpui_kit::App;
use rf_azkar::Place;

/// The island's logical size at scale 1, before the settings' own scale.
const BASE: (f32, f32) = (380., 120.);
/// The distance kept from the work area's edges, logical px (the DPI scale applies to it, the settings' scale does not).
const MARGIN: f32 = 16.;
/// Half a minute between two looks: a reminder is at most that late, never a whole minute.
const TICK_SECS: u64 = 30;

/// One due reminder: its target's id and the name shown for it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Due {
    target: String,
    name: String,
}

/// The due items the island has to show: the one showing now, and those waiting after it.
#[derive(Default)]
struct Queue {
    current: Option<Due>,
    pending: Vec<Due>,
}

impl Queue {
    /// Adds an item unless it is showing or waiting already (the tick sees it again until it is marked fired).
    fn push(&mut self, item: Due) {
        if self.current.as_ref() == Some(&item) || self.pending.contains(&item) {
            return;
        }
        self.pending.push(item);
    }

    /// The next item to show, if nothing is showing.
    fn next(&mut self) -> Option<Due> {
        if self.current.is_some() {
            return None;
        }
        let item = self.pending.first()?.clone();
        self.pending.remove(0);
        self.current = Some(item.clone());
        Some(item)
    }

    fn dismiss(&mut self) {
        self.current = None;
    }
}

/// Where the island stands in a work area, all in device px: `(left, top, width, height)`.
/// `place` is the chosen corner, `dpi` the monitor's scale and `own` the settings' size factor.
fn place_rect(work: (i32, i32, i32, i32), place: Place, dpi: f32, own: f32) -> (i32, i32, i32, i32) {
    let (left, top, width, height) = work;
    let (right, bottom) = (left + width, top + height);
    let dpi = dpi.max(0.5);
    let w = ((BASE.0 * own.max(0.25) * dpi).round() as i32).clamp(1, width.max(1));
    let h = ((BASE.1 * own.max(0.25) * dpi).round() as i32).clamp(1, height.max(1));
    let m = (MARGIN * dpi).round() as i32;
    let (x, y) = match place {
        Place::TopRight => (right - w - m, top + m),
        Place::TopLeft => (left + m, top + m),
        Place::TopCenter => (left + (width - w) / 2, top + m),
        Place::BottomRight => (right - w - m, bottom - h - m),
        Place::BottomLeft => (left + m, bottom - h - m),
        Place::BottomCenter => (left + (width - w) / 2, bottom - h - m),
    };
    // A small screen or a big scale must not push it off the work area.
    let x = x.clamp(left, (right - w).max(left));
    let y = y.clamp(top, (bottom - h).max(top));
    (x, y, w, h)
}

/// Starts the reminder display for this run: the island when the settings ask for it, and the watcher the toast needs.
pub fn autostart(cx: &mut App) {
    #[cfg(windows)]
    win::autostart(cx);
    #[cfg(not(windows))]
    let _ = cx;
}

/// The Azkar settings were saved: the island takes the new place and size, and starts or stops.
pub fn apply(cx: &mut App) {
    #[cfg(windows)]
    win::apply(cx);
    #[cfg(not(windows))]
    let _ = cx;
}

/// Whether the reminder watcher runs: the Azkar page then leaves due reminders to it instead of its own notice.
pub fn started(cx: &App) -> bool {
    #[cfg(windows)]
    {
        win::started(cx)
    }
    #[cfg(not(windows))]
    {
        let _ = cx;
        false
    }
}

/// Shows the reminder window with the current settings (the Azkar page's Test button).
///
/// The island is previewed even when it is switched off: a test has to show at once, and the toast
/// may not be available at all (a source build has no Start menu shortcut for it).
pub fn preview(window: &mut gpui_kit::Window, cx: &mut App) {
    #[cfg(windows)]
    win::preview(window, cx);
    #[cfg(not(windows))]
    let _ = (window, cx);
}

/// One beep with the reminder's sound (the test beside the Sound setting).
pub fn sound() {
    #[cfg(windows)]
    win::beep();
}

#[cfg(windows)]
#[path = "azkar_island_win.rs"]
mod win;

#[cfg(test)]
mod tests {
    use rf_azkar::Place;

    use super::{BASE, Due, Queue, place_rect};

    #[test]
    fn the_island_stands_in_the_chosen_corner_of_the_work_area() {
        let work = (0, 0, 1920, 1040);
        let (x, y, w, _) = place_rect(work, Place::TopRight, 1.0, 1.0);
        assert_eq!((x + w, y), (1920 - 16, 16));
        let (x, y, _, _) = place_rect(work, Place::TopLeft, 1.0, 1.0);
        assert_eq!((x, y), (16, 16));
        let (x, _, _, _) = place_rect(work, Place::TopCenter, 1.0, 1.0);
        assert_eq!(x, (1920 - BASE.0 as i32) / 2);
        let (_, y, _, h) = place_rect(work, Place::BottomCenter, 1.0, 1.0);
        assert_eq!(y + h, 1040 - 16);
        // a work area that starts elsewhere (another monitor's coordinates) keeps the island inside it
        let (x, y, _, _) = place_rect((1920, 0, 1280, 1000), Place::BottomRight, 1.0, 1.0);
        assert_eq!((x, y), (1920 + 1280 - BASE.0 as i32 - 16, 1000 - BASE.1 as i32 - 16));
    }

    #[test]
    fn the_dpi_and_the_settings_scale_grow_the_island_and_it_never_leaves_the_work_area() {
        let (_, _, w, h) = place_rect((0, 0, 1920, 1040), Place::TopRight, 1.5, 2.0);
        assert_eq!((w, h), (1140, 360));
        // a work area smaller than the island: it shrinks to it
        let (x, y, w, h) = place_rect((10, 20, 200, 100), Place::BottomRight, 1.0, 2.0);
        assert_eq!((x, y, w, h), (10, 20, 200, 100));
    }

    #[test]
    fn a_due_item_waits_once_and_comes_in_order() {
        let mut q = Queue::default();
        let a = Due { target: "a".into(), name: "A".into() };
        let b = Due { target: "b".into(), name: "B".into() };
        q.push(a.clone());
        q.push(a.clone());
        q.push(b.clone());
        assert_eq!(q.pending.len(), 2, "the same item is not queued twice");
        assert_eq!(q.next(), Some(a));
        assert_eq!(q.next(), None, "one at a time");
        q.dismiss();
        assert_eq!(q.next(), Some(b));
    }
}
