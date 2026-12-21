//! Azkar: adhkar, tasbih, routines, their counters and reminders.
//!
//! Headless (no GPUI): the Services page and the reminder window draw it.
//! - `model`: the stored data (adhkar, routines, reminders, counters, settings)
//! - `presets`: the set that comes with the app
//! - `schedule`: when a reminder is due (pure, tested)

pub mod model;
pub mod presets;
pub mod schedule;

pub use model::{Counters, Dhikr, Kind, Place, Reminder, Routine, Settings, Store};
pub use schedule::{is_due, minutes_of};
