//! Doing a plan on disk: copies, deletes (or trash), renames, progress, errors.
//!
//! One bad file never stops the run: its error is recorded and the rest goes
//! on. Cancellation is checked between files, never in the middle of a copy,
//! so a file is never left half written by us.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::job::Job;
use crate::plan::{Op, Plan};

/// Where deletes go inside the destination root when `job.trash` is on.
pub const TRASH_DIR: &str = ".rf-trash";

/// How far a run got (one call per op).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
    /// The file the op was about.
    pub path: String,
}

/// What a run did. In a dry run the counters say what would happen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub copied: usize,
    pub updated: usize,
    pub deleted: usize,
    pub skipped: usize,
    /// One line per failed file ("path: error"); the run continued.
    pub errors: Vec<String>,
    pub cancelled: bool,
}

/// Runs `plan` for `job`, stopping when `cancel` is set.
///
/// `progress` is called after every op (also a failed one), so the UI can
/// draw a bar without knowing the plan.
pub fn execute(
    job: &Job,
    plan: &Plan,
    cancel: &AtomicBool,
    mut progress: impl FnMut(Progress),
) -> Outcome {
    let mut out = Outcome::default();
    let total = plan.ops.len();
    let mut trash: Option<PathBuf> = None;

    for (index, op) in plan.ops.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            out.cancelled = true;
            break;
        }

        // Read before the copy: afterwards the destination exists either way.
        let existed = matches!(op, Op::Copy { to, .. } if to.exists());

        if job.dry_run {
            log::info!("rf-sync dry run ({}): {}", job.name, op.describe());
            count(&mut out, op, existed);
        } else if let Err(err) = apply(job, op, &mut trash) {
            out.errors.push(format!("{}: {err}", op.path().display()));
        } else {
            count(&mut out, op, existed);
        }

        progress(Progress {
            done: index + 1,
            total,
            path: op.path().to_string_lossy().into_owned(),
        });
    }

    out
}

fn count(out: &mut Outcome, op: &Op, existed: bool) {
    match op {
        Op::Copy { .. } if existed => out.updated += 1,
        Op::Copy { .. } => out.copied += 1,
        // A rename is half of KeepBoth: the old version moved aside.
        Op::Rename { .. } => out.updated += 1,
        Op::Delete { .. } => out.deleted += 1,
        Op::Skip { .. } => out.skipped += 1,
    }
}

fn apply(job: &Job, op: &Op, trash: &mut Option<PathBuf>) -> std::io::Result<()> {
    match op {
        Op::Copy { from, to } => {
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(from, to)?;
        }
        Op::Delete { path } => {
            if job.trash {
                // One folder per run, made on the first delete, so a run's
                // deletes sit together and can be undone as a group.
                if trash.is_none() {
                    *trash = Some(job.b.join(TRASH_DIR).join(stamp()));
                }
                let root = trash.as_deref().expect("trash root set above");
                let target = trash_target(root, path, &job.b);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::rename(path, target)?;
            } else {
                std::fs::remove_file(path)?;
            }
        }
        Op::Rename { from, to } => {
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::rename(from, to)?;
        }
        Op::Skip { .. } => {}
    }
    Ok(())
}

/// Keeps a deleted file's relative place in the trash, and never overwrites an
/// earlier one with the same name (two runs in the same second).
fn trash_target(root: &Path, path: &Path, b: &Path) -> PathBuf {
    let rel = path.strip_prefix(b).unwrap_or(path);
    let mut target = root.join(rel);
    if target.exists() {
        let base = target.clone();
        let name = base
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut n = 1;
        loop {
            target.set_file_name(format!("{name}.{n}"));
            if !target.exists() {
                break;
            }
            n += 1;
        }
    }
    target
}

fn stamp() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}
