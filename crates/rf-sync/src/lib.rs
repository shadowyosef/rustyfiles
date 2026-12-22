//! Folder sync engine: scan two folders, plan what to do, run the plan.
//!
//! Headless on purpose (no GPUI, no app types): the Sync page will draw it and
//! the scheduler will ask [`Schedule::due`]. Each part is its own module:
//! - [`job`]: the saved job (folders, mode, schedule, conflict rule, log)
//! - [`scan`]: walking a folder with exclusions
//! - [`plan`]: comparing two scans into operations (pure)
//! - [`run`]: doing the operations, with progress, cancel and trash
//! - [`store`]: `sync_jobs.toml` in the data folder

pub mod job;
pub mod plan;
pub mod run;
pub mod scan;
pub mod store;

pub use job::{Conflict, Job, LogEntry, LogKind, Mode, Schedule, now_minutes};
pub use plan::{Op, Plan, plan};
pub use run::{Outcome, Progress, execute};
pub use scan::{FileInfo, scan};
pub use store::JobStore;
