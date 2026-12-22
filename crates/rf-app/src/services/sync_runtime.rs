//! The Sync service's data and scheduling: every saved job (`rf_sync`'s
//! [`JobStore`] in `sync_jobs.toml`) kept once for the whole app, the state of
//! each job, and the background threads that run the scheduled jobs and watch
//! the folders of `Schedule::Watch`.
//!
//! WHY a runtime and not the page: a run is blocking disk work (scan, plan,
//! execute) and must never wait on the interface thread; a scheduled run must
//! also start while the user is on another page. The page reads copies and
//! asks; these threads do the waiting.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use notify::{RecursiveMode, Watcher};
use rf_sync::{Job, JobStore, LogEntry, LogKind, Outcome, Schedule};

use crate::t;

use super::runtime::data_dir;

/// How often the scheduler checks the jobs' schedules.
pub const TICK: Duration = Duration::from_secs(15);
/// How long a watched folder must be quiet before a change queues a run: a
/// copy of many files fires many events, and one run serves them all.
pub const DEBOUNCE: Duration = Duration::from_secs(2);

/// What one job is doing now (the page draws it; nothing else stores it).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum RunState {
    /// Not running and not watching: a manual job at rest, or a paused one.
    #[default]
    Idle,
    /// A run is going: the engine's progress so far.
    Syncing { done: usize, total: usize, path: String },
    /// A `Schedule::Watch` job with its watcher on folder A.
    Watching,
    /// The last run failed: its first error (the log has them all).
    Error(String),
}

impl RunState {
    pub fn is_syncing(&self) -> bool {
        matches!(self, RunState::Syncing { .. })
    }
}

/// One job to run, queued from the scheduler, a watcher or the page.
struct RunRequest {
    id: String,
    dry_run: bool,
    /// A press in the page runs a paused job; the scheduler and watchers do not.
    force: bool,
}

struct Inner {
    store: JobStore,
    states: HashMap<String, RunState>,
    /// The stop flag of each running job (the engine reads it between files).
    cancel: HashMap<String, Arc<AtomicBool>>,
    /// Jobs waiting in the runner's queue: a second request for one is dropped.
    queued: HashSet<String>,
    /// One watcher per `Schedule::Watch` job (dropping it stops the watching).
    watchers: HashMap<String, notify::RecommendedWatcher>,
    runs: Sender<RunRequest>,
    watch_events: Sender<String>,
}

/// The one Sync runtime of this app run (cheap to clone: the state is shared).
#[derive(Clone)]
pub struct SyncRuntime(Arc<Mutex<Inner>>);

static RUNTIME: OnceLock<SyncRuntime> = OnceLock::new();

/// The process-wide runtime, made on first use: it reads `sync_jobs.toml`
/// once and starts the scheduler, the runner and the watcher's debounce.
pub fn runtime() -> &'static SyncRuntime {
    RUNTIME.get_or_init(|| {
        let (runs, run_rx) = mpsc::channel();
        let (watch_events, watch_rx) = mpsc::channel();
        let runtime = SyncRuntime(Arc::new(Mutex::new(Inner {
            store: JobStore::load(&data_dir()),
            states: HashMap::new(),
            cancel: HashMap::new(),
            queued: HashSet::new(),
            watchers: HashMap::new(),
            runs,
            watch_events,
        })));
        runtime.start(run_rx, watch_rx);
        runtime
    })
}

/// Starts one named background thread (a failure is logged, not fatal: the
/// page still runs jobs by hand).
fn spawn_thread(name: &str, work: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.to_string()).spawn(work) {
        log::warn!("rf-sync: cannot start the {name} thread: {e}");
    }
}

impl SyncRuntime {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn start(&self, runs: Receiver<RunRequest>, watch_events: Receiver<String>) {
        // (the scheduler's first pass sets the watchers up, off the interface thread)
        // One runner: the engine never runs two jobs at once (two scans of
        // two big trees at the same time would only fight for the disk).
        let runner = self.clone();
        spawn_thread("rf-sync-run", move || {
            while let Ok(request) = runs.recv() {
                runner.run_one(request);
            }
        });
        let scheduler = self.clone();
        spawn_thread("rf-sync-schedule", move || scheduler.schedule_loop());
        let watcher = self.clone();
        spawn_thread("rf-sync-watch", move || watcher.debounce_loop(watch_events));
    }

    /// Every 15 s: put the watchers in line with the jobs, then queue the due ones.
    fn schedule_loop(&self) {
        loop {
            self.reconcile_watchers();
            let now = rf_sync::now_minutes();
            let due = {
                let inner = self.lock();
                due_jobs(&inner.store.jobs, now)
            };
            for id in due {
                self.enqueue(&id, false, false);
            }
            std::thread::sleep(TICK);
        }
    }

    /// Waits for a watched folder to be quiet for [`DEBOUNCE`], then queues one run.
    fn debounce_loop(&self, events: Receiver<String>) {
        let mut last: HashMap<String, Instant> = HashMap::new();
        loop {
            match events.recv_timeout(Duration::from_millis(250)) {
                Ok(id) => {
                    last.insert(id, Instant::now());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            let ready: Vec<String> = last.iter().filter(|(_, at)| at.elapsed() >= DEBOUNCE).map(|(id, _)| id.clone()).collect();
            for id in ready {
                last.remove(&id);
                self.enqueue(&id, false, false);
            }
        }
    }

    /// Queues one run unless the job is already queued or running (or paused,
    /// when nothing pressed it).
    fn enqueue(&self, id: &str, dry_run: bool, force: bool) {
        let mut inner = self.lock();
        if inner.queued.contains(id) || inner.states.get(id).is_some_and(RunState::is_syncing) {
            return;
        }
        let Some(job) = inner.store.get(id) else { return };
        if job.paused && !force {
            return;
        }
        inner.queued.insert(id.to_string());
        if inner.runs.send(RunRequest { id: id.to_string(), dry_run, force }).is_err() {
            inner.queued.remove(id);
        }
    }

    /// The runner's one job: scan both folders, plan, execute, then keep the
    /// outcome in the job's log and last run.
    fn run_one(&self, request: RunRequest) {
        let (saved, cancel) = {
            let mut inner = self.lock();
            inner.queued.remove(&request.id);
            let Some(saved) = inner.store.get(&request.id).cloned() else { return };
            if saved.paused && !request.force {
                return;
            }
            let cancel = Arc::new(AtomicBool::new(false));
            inner.cancel.insert(request.id.clone(), cancel.clone());
            inner.states.insert(request.id.clone(), RunState::Syncing { done: 0, total: 0, path: String::new() });
            (saved, cancel)
        };
        let mut job = saved;
        if request.dry_run {
            job.dry_run = true;
        }
        // A missing folder is not an empty one: a Mirror run with A gone would
        // delete all of B. Stop with an error instead (the log says which).
        let missing = [&job.a, &job.b].into_iter().find(|folder| !folder.is_dir()).cloned();
        if let Some(folder) = missing {
            let outcome = Outcome { errors: vec![format!("{}: {}", t!("Folder not found"), folder.display())], ..Outcome::default() };
            self.finish(&request.id, job.dry_run, &outcome);
            return;
        }
        // (blocking, and this is a thread of its own: the page never waits on it)
        let a = rf_sync::scan(&job.a, &job.exclusions);
        let b = rf_sync::scan(&job.b, &job.exclusions);
        let plan = rf_sync::plan(&a, &b, &job);
        {
            let mut inner = self.lock();
            inner.states.insert(request.id.clone(), RunState::Syncing { done: 0, total: plan.len(), path: String::new() });
        }
        let id = request.id.clone();
        let outcome = rf_sync::execute(&job, &plan, &cancel, |progress| {
            let mut inner = self.lock();
            inner.states.insert(id.clone(), RunState::Syncing { done: progress.done, total: progress.total, path: progress.path });
        });
        self.finish(&request.id, job.dry_run, &outcome);
    }

    /// Saves what a run did into its job (log, last run) and puts it back to rest.
    fn finish(&self, id: &str, dry_run: bool, outcome: &Outcome) {
        let mut inner = self.lock();
        inner.cancel.remove(id);
        let Some(mut job) = inner.store.get(id).cloned() else {
            inner.states.remove(id);
            return;
        };
        job.last_run = Some(chrono::Utc::now().to_rfc3339());
        let kind = if outcome.errors.is_empty() { LogKind::Copied } else { LogKind::Error };
        job.push_log(LogEntry::now(kind, "", summary_line(outcome, dry_run)));
        for error in &outcome.errors {
            job.push_log(LogEntry::now(LogKind::Error, "", error.clone()));
        }
        let state = if outcome.errors.is_empty() {
            if matches!(job.schedule, Schedule::Watch) && !job.paused && inner.watchers.contains_key(id) {
                RunState::Watching
            } else {
                RunState::Idle
            }
        } else {
            let first = outcome.errors.first().cloned().unwrap_or_default();
            RunState::Error(if outcome.errors.len() > 1 { format!("{first} (+{})", outcome.errors.len() - 1) } else { first })
        };
        inner.store.upsert(job);
        // (a few KB, written on this runner thread, never on the interface's)
        if let Err(e) = inner.store.save(&data_dir()) {
            log::warn!("rf-sync: cannot save sync_jobs.toml: {e}");
        }
        inner.states.insert(id.to_string(), state);
    }

    /// Keeps one watcher for each Watch job that is not paused, and drops the
    /// others (pausing or changing the schedule stops the watching).
    fn reconcile_watchers(&self) {
        let wanted: Vec<(String, std::path::PathBuf)> = {
            let inner = self.lock();
            inner
                .store
                .jobs
                .iter()
                .filter(|job| matches!(job.schedule, Schedule::Watch) && !job.paused)
                .map(|job| (job.id.clone(), job.a.clone()))
                .collect()
        };
        let mut inner = self.lock();
        let ids: HashSet<&String> = wanted.iter().map(|(id, _)| id).collect();
        inner.watchers.retain(|id, _| ids.contains(id));
        for (id, folder) in wanted {
            if inner.watchers.contains_key(&id) {
                continue;
            }
            match watcher_for(&id, &folder, inner.watch_events.clone()) {
                Some(watcher) => {
                    inner.watchers.insert(id, watcher);
                }
                None => log::warn!("rf-sync: cannot watch {} for job {id}", folder.display()),
            }
        }
        // A job that stopped watching is idle again, not "watching".
        let idle: Vec<String> = inner
            .states
            .iter()
            .filter(|(id, state)| matches!(state, RunState::Watching) && !inner.watchers.contains_key(*id))
            .map(|(id, _)| id.clone())
            .collect();
        for id in idle {
            inner.states.insert(id, RunState::Idle);
        }
    }

    /// Every saved job (a copy: the page reads it without the lock).
    pub fn jobs(&self) -> Vec<Job> {
        self.lock().store.jobs.clone()
    }

    /// Writes the jobs file as it is now.
    #[allow(dead_code)] // part of the runtime's API: the page saves through upsert / remove
    pub fn save(&self) -> std::io::Result<()> {
        self.lock().store.save(&data_dir())
    }

    /// Adds or replaces one job (and its watcher, if it watches).
    pub fn upsert(&self, job: Job) -> std::io::Result<()> {
        let saved = {
            let mut inner = self.lock();
            inner.store.upsert(job);
            inner.store.save(&data_dir())
        };
        self.reconcile_watchers();
        saved
    }

    /// Forgets one job: its watcher, its state and its queued run go too.
    pub fn remove(&self, id: &str) -> std::io::Result<()> {
        let mut inner = self.lock();
        inner.store.jobs.retain(|job| job.id != id);
        inner.states.remove(id);
        // A run of it still going stops between two files: it must not copy
        // into a job the user just deleted.
        if let Some(flag) = inner.cancel.remove(id) {
            flag.store(true, Ordering::Relaxed);
        }
        inner.queued.remove(id);
        inner.watchers.remove(id);
        inner.store.save(&data_dir())
    }

    /// What each job is doing now.
    pub fn states(&self) -> HashMap<String, RunState> {
        let inner = self.lock();
        inner.store.jobs.iter().map(|job| (job.id.clone(), state_of(&inner, job))).collect()
    }

    /// Queues one run now (`dry_run` plans without touching the disk). A paused
    /// job runs too: the press is the user's own.
    pub fn sync_now(&self, id: &str, dry_run: bool) {
        self.enqueue(id, dry_run, true);
    }

    /// Stops the running job between two files.
    pub fn cancel(&self, id: &str) {
        let inner = self.lock();
        if let Some(flag) = inner.cancel.get(id) {
            flag.store(true, Ordering::Relaxed);
        }
    }

    /// Pauses one job (a running one stops) or resumes it.
    pub fn set_paused(&self, id: &str, paused: bool) -> std::io::Result<()> {
        let saved = {
            let mut inner = self.lock();
            if let Some(job) = inner.store.jobs.iter_mut().find(|job| job.id == id) {
                job.paused = paused;
            }
            if paused {
                if let Some(flag) = inner.cancel.get(id) {
                    flag.store(true, Ordering::Relaxed);
                }
            }
            inner.store.save(&data_dir())
        };
        self.reconcile_watchers();
        saved
    }

    pub fn pause_all(&self) -> std::io::Result<()> {
        self.set_all_paused(true)
    }

    pub fn resume_all(&self) -> std::io::Result<()> {
        self.set_all_paused(false)
    }

    fn set_all_paused(&self, paused: bool) -> std::io::Result<()> {
        let saved = {
            let mut inner = self.lock();
            for job in inner.store.jobs.iter_mut() {
                job.paused = paused;
            }
            if paused {
                for flag in inner.cancel.values() {
                    flag.store(true, Ordering::Relaxed);
                }
            }
            inner.store.save(&data_dir())
        };
        self.reconcile_watchers();
        saved
    }

    /// Puts a failed job back to rest (the log keeps the errors).
    pub fn clear_error(&self, id: &str) {
        let mut inner = self.lock();
        if matches!(inner.states.get(id), Some(RunState::Error(_))) {
            inner.states.remove(id);
        }
    }

    /// The job's own log, oldest first.
    pub fn logs(&self, id: &str) -> Vec<LogEntry> {
        self.lock().store.get(id).map(|job| job.log.clone()).unwrap_or_default()
    }
}

/// The state to draw: what the runtime stored, or the rest state the job's
/// schedule and watcher give it (a job nothing ever touched is not in the map).
fn state_of(inner: &Inner, job: &Job) -> RunState {
    if let Some(state) = inner.states.get(&job.id) {
        return state.clone();
    }
    if matches!(job.schedule, Schedule::Watch) && !job.paused && inner.watchers.contains_key(&job.id) {
        RunState::Watching
    } else {
        RunState::Idle
    }
}

/// One watcher on `folder`, whose events only say which job changed (the
/// debounce thread turns them into one run).
fn watcher_for(id: &str, folder: &Path, events: Sender<String>) -> Option<notify::RecommendedWatcher> {
    let id = id.to_string();
    let mut watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
        // A read is an Access event, not a change: a sync's own scan of the
        // folder would otherwise queue a run of itself for ever.
        if let Ok(event) = result {
            if !matches!(event.kind, notify::EventKind::Access(_)) {
                let _ = events.send(id.clone());
            }
        }
    })
    .ok()?;
    watcher.watch(folder, RecursiveMode::Recursive).ok()?;
    Some(watcher)
}

/// The ids the scheduler may start now: not paused, and due on their schedule.
fn due_jobs(jobs: &[Job], now: u32) -> Vec<String> {
    jobs.iter()
        .filter(|job| !job.paused && job.schedule.due(now, job.last_run_minutes()))
        .map(|job| job.id.clone())
        .collect()
}

/// One line for the log at the end of a run.
fn summary_line(outcome: &Outcome, dry_run: bool) -> String {
    let mut text = format!("copied {}, updated {}, deleted {}, skipped {}", outcome.copied, outcome.updated, outcome.deleted, outcome.skipped);
    if !outcome.errors.is_empty() {
        text.push_str(&format!(", errors {}", outcome.errors.len()));
    }
    if outcome.cancelled {
        text.push_str(" (cancelled)");
    }
    if dry_run {
        text.push_str(" (dry run)");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(id: &str, schedule: Schedule, paused: bool, last_run: Option<&str>) -> Job {
        Job {
            id: id.into(),
            schedule,
            paused,
            last_run: last_run.map(String::from),
            ..Job::default()
        }
    }

    #[test]
    fn only_unpaused_due_jobs_are_scheduled() {
        let every = Schedule::Interval { minutes: 5 };
        let jobs = [
            job("manual", Schedule::Manual, false, None),
            job("watch", Schedule::Watch, false, None),
            job("paused", every.clone(), true, None),
            job("fresh", every.clone(), false, None),
            job("ran", every, false, Some("1970-01-01T01:40:00Z")),
        ];
        // (minutes since the epoch: 100 is the "ran" job's last run)
        assert_eq!(due_jobs(&jobs, 104), vec!["fresh".to_string()]);
        assert_eq!(due_jobs(&jobs, 105), vec!["fresh".to_string(), "ran".to_string()]);
    }

    #[test]
    fn a_summary_counts_and_marks_what_happened() {
        let outcome = Outcome { copied: 2, updated: 1, deleted: 3, skipped: 4, errors: vec!["x: no".into()], cancelled: true };
        assert_eq!(summary_line(&outcome, false), "copied 2, updated 1, deleted 3, skipped 4, errors 1 (cancelled)");
        let quiet = Outcome { copied: 1, ..Outcome::default() };
        assert_eq!(summary_line(&quiet, true), "copied 1, updated 0, deleted 0, skipped 0 (dry run)");
    }

}
