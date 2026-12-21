//! The system monitor behind the Services page's System service: CPU, memory,
//! disks, network speed, the monthly data quota and what shows where.
//!
//! Headless on purpose (no GPUI): the page draws it, the tray and the Dock will
//! read the same snapshot. Every part is its own module:
//! - `prefs`: what is shown, in which order, on which interface, and the quota
//! - `snapshot`: one reading of the machine
//! - `net`: the interface byte counters (Windows)
//! - `quota`: the month's use, kept on disk

pub mod apps;
pub mod gpu;
pub mod limit;
pub mod net;
pub mod prefs;
pub mod quota;
pub mod snapshot;

pub use prefs::{METRICS, Prefs, metric_label};
pub use quota::Usage;
pub use snapshot::{Monitor, Snapshot};
