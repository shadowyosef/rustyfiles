//! Comparing two scans into the list of operations a run will do.
//!
//! Pure on purpose: no disk and no clock. The same scans and job always give
//! the same plan, so it can be previewed in the UI and tested without files.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::job::{Conflict, Job, Mode};
use crate::scan::FileInfo;

/// Two files count as the same when their size matches and their times are
/// this close: FAT and some network shares store times in 2 s steps.
pub const MTIME_TOLERANCE_SECS: u64 = 2;

/// What a run would do, in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub ops: Vec<Op>,
}

impl Plan {
    pub fn len(&self) -> usize {
        self.ops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub fn push(&mut self, op: Op) {
        self.ops.push(op);
    }
}

impl From<Vec<Op>> for Plan {
    fn from(ops: Vec<Op>) -> Self {
        Self { ops }
    }
}

/// One step of a plan. Paths are absolute (folder + relative path).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Copy { from: PathBuf, to: PathBuf },
    Delete { path: PathBuf },
    Rename { from: PathBuf, to: PathBuf },
    Skip { path: PathBuf, reason: String },
}

impl Op {
    /// The file the op is about (for progress and errors).
    pub fn path(&self) -> &Path {
        match self {
            Op::Copy { to, .. } | Op::Rename { to, .. } => to,
            Op::Delete { path } | Op::Skip { path, .. } => path,
        }
    }

    /// One line for the log or a dry run.
    pub fn describe(&self) -> String {
        match self {
            Op::Copy { from, to } => format!("copy {} -> {}", from.display(), to.display()),
            Op::Delete { path } => format!("delete {}", path.display()),
            Op::Rename { from, to } => format!("rename {} -> {}", from.display(), to.display()),
            Op::Skip { path, reason } => format!("skip {}: {reason}", path.display()),
        }
    }
}

/// Why a file was left alone (shown in the log).
pub mod reason {
    /// Both copies changed since the last run and the job says to skip.
    pub const CONFLICT: &str = "changed on both sides";
}

/// The plan for one job: what to copy where, what to delete, what to leave.
pub fn plan(a_files: &[FileInfo], b_files: &[FileInfo], job: &Job) -> Plan {
    let a: BTreeMap<&str, &FileInfo> = a_files.iter().map(|f| (f.rel.as_str(), f)).collect();
    let b: BTreeMap<&str, &FileInfo> = b_files.iter().map(|f| (f.rel.as_str(), f)).collect();
    let mut rels: BTreeSet<&str> = a.keys().copied().collect();
    rels.extend(b.keys().copied());

    let mut out = Plan::default();
    for rel in rels {
        match (a.get(rel), b.get(rel)) {
            (Some(x), Some(y)) => {
                if !same(x, y) {
                    plan_changed(&mut out, job, x, y);
                }
            }
            (Some(x), None) => out.push(Op::Copy {
                from: job.a.join(&x.rel),
                to: job.b.join(&x.rel),
            }),
            (None, Some(y)) => match job.mode {
                // Two-way never deletes: a file gone on one side comes back from the other.
                Mode::TwoWay => out.push(Op::Copy {
                    from: job.b.join(&y.rel),
                    to: job.a.join(&y.rel),
                }),
                Mode::Mirror => out.push(Op::Delete {
                    path: job.b.join(&y.rel),
                }),
                Mode::Backup => {}
            },
            (None, None) => {}
        }
    }
    out
}

/// Same size and the times within the tolerance.
pub fn same(x: &FileInfo, y: &FileInfo) -> bool {
    x.size == y.size && x.modified.abs_diff(y.modified) <= MTIME_TOLERANCE_SECS
}

fn plan_changed(plan: &mut Plan, job: &Job, x: &FileInfo, y: &FileInfo) {
    let a_path = job.a.join(&x.rel);
    let b_path = job.b.join(&y.rel);

    if job.mode != Mode::TwoWay {
        // One-way: A is the truth, so B only ever follows it; the conflict
        // rule is for two-way, where neither side owns the file.
        plan.push(Op::Copy {
            from: a_path,
            to: b_path,
        });
        return;
    }

    match job.conflict {
        Conflict::Skip => plan.push(Op::Skip {
            path: a_path,
            reason: reason::CONFLICT.to_string(),
        }),
        Conflict::KeepNewest => {
            if x.modified >= y.modified {
                plan.push(Op::Copy {
                    from: a_path,
                    to: b_path,
                });
            } else {
                plan.push(Op::Copy {
                    from: b_path,
                    to: a_path,
                });
            }
        }
        Conflict::KeepBoth => {
            // The older copy is renamed out of the way, then the newer one
            // takes the original name, so both versions survive.
            let (loser, winner_from, winner_to, loser_time) = if x.modified >= y.modified {
                (b_path.clone(), a_path, b_path, y.modified)
            } else {
                (a_path.clone(), b_path, a_path, x.modified)
            };
            plan.push(Op::Rename {
                from: loser.clone(),
                to: conflict_name(&loser, loser_time),
            });
            plan.push(Op::Copy {
                from: winner_from,
                to: winner_to,
            });
        }
    }
}

/// `name.ext` → `name.conflict-<YYYYMMDD-HHMMSS>.ext`, next to the original.
///
/// The timestamp is the losing file's own time, not the wall clock: the plan
/// stays pure, and the name tells when that version was last written.
fn conflict_name(path: &Path, modified: u64) -> PathBuf {
    let stamp = chrono::DateTime::from_timestamp(modified as i64, 0)
        .map(|time| time.format("%Y%m%d-%H%M%S").to_string())
        .unwrap_or_else(|| modified.to_string());
    let parent = path.parent().unwrap_or(Path::new(""));
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), format!(".{ext}")),
        _ => (name, String::new()),
    };
    parent.join(format!("{stem}.conflict-{stamp}{ext}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(rel: &str, size: u64, modified: u64) -> FileInfo {
        FileInfo {
            rel: rel.to_string(),
            size,
            modified,
        }
    }

    fn job(mode: Mode) -> Job {
        Job {
            a: PathBuf::from("A"),
            b: PathBuf::from("B"),
            mode,
            ..Job::default()
        }
    }

    #[test]
    fn equal_files_make_no_ops() {
        let a = [file("x.txt", 10, 1_000)];
        let b = [file("x.txt", 10, 1_001)]; // within the 2 s tolerance
        assert!(plan(&a, &b, &job(Mode::TwoWay)).is_empty());
        let b = [file("x.txt", 10, 1_003)]; // too far apart
        assert_eq!(plan(&a, &b, &job(Mode::TwoWay)).len(), 1);
    }

    #[test]
    fn backup_goes_one_way_and_never_deletes() {
        let a = [file("new.txt", 1, 10), file("changed.txt", 2, 20)];
        let b = [file("changed.txt", 3, 10), file("extra.txt", 4, 10)];
        assert_eq!(
            plan(&a, &b, &job(Mode::Backup)).ops,
            vec![
                Op::Copy {
                    from: PathBuf::from("A/changed.txt"),
                    to: PathBuf::from("B/changed.txt")
                },
                Op::Copy {
                    from: PathBuf::from("A/new.txt"),
                    to: PathBuf::from("B/new.txt")
                },
            ]
        );
    }

    #[test]
    fn mirror_deletes_what_a_does_not_have() {
        let a = [file("keep.txt", 1, 10)];
        let b = [file("keep.txt", 1, 10), file("extra.txt", 1, 10)];
        assert_eq!(
            plan(&a, &b, &job(Mode::Mirror)).ops,
            vec![Op::Delete {
                path: PathBuf::from("B/extra.txt")
            }]
        );
    }

    #[test]
    fn two_way_copies_a_missing_file_back() {
        let a = [file("only_a.txt", 1, 10)];
        let b = [file("only_b.txt", 1, 10)];
        assert_eq!(
            plan(&a, &b, &job(Mode::TwoWay)).ops,
            vec![
                Op::Copy {
                    from: PathBuf::from("A/only_a.txt"),
                    to: PathBuf::from("B/only_a.txt")
                },
                Op::Copy {
                    from: PathBuf::from("B/only_b.txt"),
                    to: PathBuf::from("A/only_b.txt")
                },
            ]
        );
    }

    #[test]
    fn keep_newest_copies_the_newer_over_the_older() {
        let a = [file("x.txt", 1, 2_000)];
        let b = [file("x.txt", 2, 1_000)];
        assert_eq!(
            plan(&a, &b, &job(Mode::TwoWay)).ops,
            vec![Op::Copy {
                from: PathBuf::from("A/x.txt"),
                to: PathBuf::from("B/x.txt")
            }]
        );

        let a = [file("x.txt", 1, 1_000)];
        let b = [file("x.txt", 2, 2_000)];
        assert_eq!(
            plan(&a, &b, &job(Mode::TwoWay)).ops,
            vec![Op::Copy {
                from: PathBuf::from("B/x.txt"),
                to: PathBuf::from("A/x.txt")
            }]
        );
    }

    #[test]
    fn keep_both_renames_the_older_then_copies_the_newer() {
        let a = [file("doc.txt", 1, 1_000)];
        let b = [file("doc.txt", 2, 2_000)];
        let mut job = job(Mode::TwoWay);
        job.conflict = Conflict::KeepBoth;
        assert_eq!(
            plan(&a, &b, &job).ops,
            vec![
                Op::Rename {
                    from: PathBuf::from("A/doc.txt"),
                    to: PathBuf::from("A/doc.conflict-19700101-001640.txt")
                },
                Op::Copy {
                    from: PathBuf::from("B/doc.txt"),
                    to: PathBuf::from("A/doc.txt")
                },
            ]
        );
    }

    #[test]
    fn skip_leaves_the_conflict_alone() {
        let a = [file("x.txt", 1, 1_000)];
        let b = [file("x.txt", 2, 2_000)];
        let mut job = job(Mode::TwoWay);
        job.conflict = Conflict::Skip;
        let plan = plan(&a, &b, &job);
        assert_eq!(plan.ops.len(), 1);
        assert!(
            matches!(&plan.ops[0], Op::Skip { path, reason: why } if path == &PathBuf::from("A/x.txt") && why == reason::CONFLICT)
        );
    }
}
