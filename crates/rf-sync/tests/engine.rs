//! The engine on real folders: copies, deletes, conflicts, trash and cancel.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use rf_sync::{Conflict, Job, Mode, Op, Outcome, Plan, execute, plan, scan};

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

/// Sets a file's time, so "changed" and "same" are not left to the wall clock.
fn touch_at(path: &Path, seconds: u64) {
    let time = UNIX_EPOCH + Duration::from_secs(seconds);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
}

fn job(a: &Path, b: &Path, mode: Mode) -> Job {
    Job {
        a: a.to_path_buf(),
        b: b.to_path_buf(),
        mode,
        trash: false,
        ..Job::default()
    }
}

fn sync(job: &Job) -> Outcome {
    let a = scan(&job.a, &job.exclusions);
    let b = scan(&job.b, &job.exclusions);
    let ops = plan(&a, &b, job);
    execute(job, &ops, &AtomicBool::new(false), |_| {})
}

#[test]
fn backup_copies_new_and_changed_and_never_deletes() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    write(&a.join("new.txt"), "new");
    write(&a.join("changed.txt"), "fresh");
    write(&a.join("same.txt"), "same");
    write(&b.join("changed.txt"), "stale");
    write(&b.join("extra.txt"), "extra");
    write(&b.join("same.txt"), "same");
    touch_at(&a.join("changed.txt"), 2_000);
    touch_at(&b.join("changed.txt"), 1_000);
    touch_at(&a.join("same.txt"), 1_500);
    touch_at(&b.join("same.txt"), 1_500);

    let out = sync(&job(&a, &b, Mode::Backup));

    assert_eq!(read(&b.join("new.txt")), "new");
    assert_eq!(read(&b.join("changed.txt")), "fresh");
    assert_eq!(read(&b.join("extra.txt")), "extra", "backup never deletes");
    assert_eq!(read(&b.join("same.txt")), "same");
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    assert_eq!((out.copied, out.updated, out.deleted), (1, 1, 0));
}

#[test]
fn mirror_deletes_extras() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    write(&a.join("keep.txt"), "keep");
    write(&b.join("keep.txt"), "keep");
    write(&b.join("extra.txt"), "extra");
    touch_at(&a.join("keep.txt"), 1_000);
    touch_at(&b.join("keep.txt"), 1_000);

    let out = sync(&job(&a, &b, Mode::Mirror));

    assert!(!b.join("extra.txt").exists());
    assert_eq!(read(&b.join("keep.txt")), "keep");
    assert_eq!(out.deleted, 1);
}

#[test]
fn two_way_keep_newest_copies_the_newer_side() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    write(&a.join("x.txt"), "older");
    touch_at(&a.join("x.txt"), 1_000);
    write(&b.join("x.txt"), "newer");
    touch_at(&b.join("x.txt"), 2_000);
    write(&a.join("only_a.txt"), "from a");
    write(&b.join("only_b.txt"), "from b");

    let out = sync(&job(&a, &b, Mode::TwoWay));

    assert_eq!(read(&a.join("x.txt")), "newer");
    assert_eq!(read(&b.join("x.txt")), "newer");
    assert_eq!(read(&b.join("only_a.txt")), "from a");
    assert_eq!(
        read(&a.join("only_b.txt")),
        "from b",
        "copied back, not deleted"
    );
    assert_eq!((out.copied, out.updated), (2, 1));
}

#[test]
fn two_way_keep_both_renames_the_loser() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    write(&a.join("doc.txt"), "old");
    touch_at(&a.join("doc.txt"), 1_000);
    write(&b.join("doc.txt"), "brand new");
    touch_at(&b.join("doc.txt"), 2_000);

    let mut j = job(&a, &b, Mode::TwoWay);
    j.conflict = Conflict::KeepBoth;
    sync(&j);

    assert_eq!(read(&a.join("doc.txt")), "brand new");
    let kept: Vec<PathBuf> = fs::read_dir(&a)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            let name = path.file_name().unwrap().to_string_lossy();
            name.starts_with("doc.conflict-") && name.ends_with(".txt")
        })
        .collect();
    assert_eq!(kept.len(), 1, "the old version is kept once");
    assert_eq!(read(&kept[0]), "old");
}

#[test]
fn two_way_skip_leaves_the_conflict_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    write(&a.join("x.txt"), "one");
    touch_at(&a.join("x.txt"), 1_000);
    write(&b.join("x.txt"), "two");
    touch_at(&b.join("x.txt"), 2_000);

    let mut j = job(&a, &b, Mode::TwoWay);
    j.conflict = Conflict::Skip;
    let out = sync(&j);

    assert_eq!(read(&a.join("x.txt")), "one");
    assert_eq!(read(&b.join("x.txt")), "two");
    assert_eq!(out.skipped, 1);
}

#[test]
fn exclusions_keep_temp_and_node_modules_out() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    write(&a.join("keep.txt"), "k");
    write(&a.join("skip.tmp"), "t");
    write(&a.join("node_modules/pkg.js"), "j");

    sync(&job(&a, &b, Mode::Backup));

    assert!(b.join("keep.txt").exists());
    assert!(!b.join("skip.tmp").exists());
    assert!(!b.join("node_modules").exists());
}

#[test]
fn dry_run_touches_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    write(&a.join("new.txt"), "new");
    write(&a.join("changed.txt"), "fresh");
    write(&b.join("changed.txt"), "stale");
    touch_at(&a.join("changed.txt"), 2_000);
    touch_at(&b.join("changed.txt"), 1_000);

    let mut j = job(&a, &b, Mode::Backup);
    j.dry_run = true;
    let out = sync(&j);

    assert!(!b.join("new.txt").exists());
    assert_eq!(read(&b.join("changed.txt")), "stale");
    assert_eq!(
        (out.copied, out.updated),
        (1, 1),
        "counters preview the run"
    );
    assert!(out.errors.is_empty());
}

#[test]
fn cancel_stops_between_files() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    for i in 0..5 {
        write(&a.join(format!("f{i}.txt")), &i.to_string());
    }

    let j = job(&a, &b, Mode::Backup);
    let ops = plan(&scan(&a, &[]), &scan(&b, &[]), &j);
    let cancel = AtomicBool::new(false);
    let out = execute(&j, &ops, &cancel, |progress| {
        if progress.done == 1 {
            cancel.store(true, Ordering::Relaxed);
        }
    });

    assert!(out.cancelled);
    assert_eq!(fs::read_dir(&b).unwrap().count(), 1, "only the first file");
}

#[test]
fn trash_keeps_a_deleted_file() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    fs::create_dir_all(&a).unwrap();
    write(&b.join("extra.txt"), "keep me");

    let mut j = job(&a, &b, Mode::Mirror);
    j.trash = true;
    let out = sync(&j);

    assert!(!b.join("extra.txt").exists());
    assert_eq!(out.deleted, 1);
    let trashed = find_file(&b.join(".rf-trash"), "extra.txt").expect("the file is in the trash");
    assert_eq!(read(&trashed), "keep me");
}

fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    for entry in fs::read_dir(dir).ok()? {
        let path = entry.ok()?.path();
        if path.is_dir() {
            if let Some(found) = find_file(&path, name) {
                return Some(found);
            }
        } else if path.file_name().is_some_and(|file| file == name) {
            return Some(path);
        }
    }
    None
}

#[test]
fn a_bad_file_does_not_stop_the_rest() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    write(&a.join("good.txt"), "good");

    let j = job(&a, &b, Mode::Backup);
    let ops = Plan::from(vec![
        Op::Copy {
            from: a.join("missing.txt"),
            to: b.join("missing.txt"),
        },
        Op::Copy {
            from: a.join("good.txt"),
            to: b.join("good.txt"),
        },
    ]);
    let out = execute(&j, &ops, &AtomicBool::new(false), |_| {});

    assert_eq!(out.errors.len(), 1);
    assert!(out.errors[0].contains("missing.txt"), "{:?}", out.errors);
    assert_eq!(read(&b.join("good.txt")), "good");
    assert_eq!(out.copied, 1);
}
