//! The Add / Edit Sync wizard: one prompt per step (the azkar_edit pattern),
//! so no form of our own is needed: name, the two folders, mode, schedule,
//! conflict rule, exclusions, and the two options at the end.
//!
//! A folder step can open the native picker instead: the picker runs on the
//! shell thread, and when it answers the wizard goes on in the same window
//! (never waiting for it on the interface thread).

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::*;
use rf_sync::{Conflict, Job, Mode, Schedule};

use crate::prompt::{self, Button, Check, Choice, Kind as PromptKind};
use crate::t;

use super::sync_forms;
use super::view::ServicesView;

/// What the wizard is building: the job so far, and the id it replaces
/// (`None`: a new job).
#[derive(Clone)]
struct Draft {
    job: Job,
    editing: Option<String>,
}

impl Draft {
    fn new(existing: &[Job]) -> Self {
        let mut job = Job { id: sync_forms::new_id(existing), ..Job::default() };
        job.exclusions = sync_forms::parse_exclusions(sync_forms::DEFAULT_EXCLUSIONS);
        Self { job, editing: None }
    }

    fn edit(job: &Job) -> Self {
        Self { job: job.clone(), editing: Some(job.id.clone()) }
    }

    fn title(&self) -> &'static str {
        if self.editing.is_some() { t!("Edit Sync") } else { t!("Add Sync") }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    A,
    B,
}

/// Opens the wizard's next step after the current dialog is closed: a prompt opened inside a
/// button handler would be the one that handler's own dialog closes on its way out (prompt::press).
fn after(window: &mut Window, cx: &mut App, step: impl FnOnce(&mut Window, &mut App) + 'static) {
    window.defer(cx, step);
}

pub(super) fn start_new(view: &mut ServicesView, window: &mut Window, cx: &mut Context<ServicesView>) {
    let me = cx.entity().downgrade();
    ask_name(me, Draft::new(&view.sync_jobs), window, cx);
}

pub(super) fn start_edit(view: &mut ServicesView, id: &str, window: &mut Window, cx: &mut Context<ServicesView>) {
    let Some(job) = view.sync_jobs.iter().find(|job| job.id == id).cloned() else { return };
    let me = cx.entity().downgrade();
    ask_name(me, Draft::edit(&job), window, cx);
}

fn ask_name(me: WeakEntity<ServicesView>, draft: Draft, window: &mut Window, cx: &mut App) {
    let title = draft.title();
    prompt::show(
        title,
        Some(t!("Its name (empty: from the folder names).").to_string()),
        Some((draft.job.name.clone(), t!("Name").to_string())),
        vec![
            Button::new(t!("Next"), PromptKind::Primary, move |text, window, cx| {
                let mut draft = draft.clone();
                draft.job.name = text.unwrap_or_default().trim().to_string();
                let me = me.clone();
                after(window, cx, move |window, cx| ask_folder(me, draft, Side::A, window, cx));
                Ok(())
            }),
            Button::cancel(),
        ],
        window,
        cx,
    );
}

fn ask_folder(me: WeakEntity<ServicesView>, draft: Draft, side: Side, window: &mut Window, cx: &mut App) {
    let title = draft.title();
    let (label, current) = match side {
        Side::A => (t!("Folder A"), draft.job.a.clone()),
        Side::B => (t!("Folder B"), draft.job.b.clone()),
    };
    let message = match side {
        Side::A => t!("The folder that is the truth for a one-way sync, and one half of a two-way one."),
        Side::B => t!("The other folder."),
    };
    let browse = (me.clone(), draft.clone());
    let next = (me.clone(), draft);
    prompt::show(
        format!("{title}: {label}"),
        Some(message.to_string()),
        Some((current.display().to_string(), t!("C:/folder").to_string())),
        vec![
            Button::new(t!("Browse..."), PromptKind::Normal, move |_, window, cx| {
                browse_folder(browse.0.clone(), browse.1.clone(), side, window, cx);
                Ok(())
            }),
            Button::new(t!("Next"), PromptKind::Primary, move |text, window, cx| {
                let path = PathBuf::from(text.unwrap_or_default().trim());
                if path.as_os_str().is_empty() {
                    return Err(t!("A folder is needed").to_string());
                }
                let mut draft = next.1.clone();
                match side {
                    Side::A => draft.job.a = path,
                    Side::B => {
                        if path == draft.job.a {
                            return Err(t!("The two folders must differ").to_string());
                        }
                        draft.job.b = path;
                    }
                }
                let me = next.0.clone();
                after(window, cx, move |window, cx| match side {
                    Side::A => ask_folder(me, draft, Side::B, window, cx),
                    Side::B => ask_mode(me, draft, window, cx),
                });
                Ok(())
            }),
            Button::cancel(),
        ],
        window,
        cx,
    );
}

/// The native folder picker for one step; its answer goes on in a task, then
/// the next step opens in the same window.
fn browse_folder(me: WeakEntity<ServicesView>, draft: Draft, side: Side, window: &mut Window, cx: &mut App) {
    let (tx, rx) = futures::channel::oneshot::channel::<Option<PathBuf>>();
    rf_win::sta::run(move |owner| {
        let _ = tx.send(rf_win::dialogs::pick(owner, t!("Choose the folder"), rf_win::dialogs::Pick::Folder));
    });
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let picked = rx.await.ok().flatten();
        let _ = cx.update_window(handle, |_, window, cx| {
            let mut draft = draft.clone();
            // A cancelled picker gives the step back (an empty path would lose
            // everything typed so far, as no dialog would be open any more).
            let Some(path) = picked else {
                ask_folder(me.clone(), draft, side, window, cx);
                return;
            };
            match side {
                Side::A => draft.job.a = path,
                Side::B => draft.job.b = path,
            }
            // The same folder twice is asked again, where Next says why.
            match side {
                Side::A => ask_folder(me.clone(), draft, Side::B, window, cx),
                Side::B if draft.job.b == draft.job.a => ask_folder(me.clone(), draft, Side::B, window, cx),
                Side::B => ask_mode(me.clone(), draft, window, cx),
            }
        });
    })
    .detach();
}

fn ask_mode(me: WeakEntity<ServicesView>, draft: Draft, window: &mut Window, cx: &mut App) {
    let title = draft.title();
    let selected = Rc::new(Cell::new(match draft.job.mode {
        Mode::TwoWay => 0,
        Mode::Mirror => 1,
        Mode::Backup => 2,
    }));
    let chosen = selected.clone();
    prompt::show_with(
        title,
        Some(t!("What the two folders do.").to_string()),
        None,
        vec![Choice { label: t!("Mode").into(), options: vec![t!("Two Way").into(), t!("Mirror").into(), t!("Backup").into()], selected }],
        vec![
            Button::new(t!("Next"), PromptKind::Primary, move |_, window, cx| {
                let mut draft = draft.clone();
                draft.job.mode = match chosen.get() {
                    1 => Mode::Mirror,
                    2 => Mode::Backup,
                    _ => Mode::TwoWay,
                };
                let me = me.clone();
                after(window, cx, move |window, cx| ask_schedule(me, draft, window, cx));
                Ok(())
            }),
            Button::cancel(),
        ],
        window,
        cx,
    );
}

fn ask_schedule(me: WeakEntity<ServicesView>, draft: Draft, window: &mut Window, cx: &mut App) {
    let title = draft.title();
    let selected = Rc::new(Cell::new(match draft.job.schedule {
        Schedule::Manual => 0,
        Schedule::Watch => 1,
        Schedule::Interval { .. } => 2,
        Schedule::Daily { .. } => 3,
    }));
    let chosen = selected.clone();
    prompt::show_with(
        title,
        Some(t!("When it runs.").to_string()),
        None,
        vec![Choice {
            label: t!("Schedule").into(),
            options: vec![t!("Manual").into(), t!("Watch").into(), t!("Interval").into(), t!("Daily").into()],
            selected,
        }],
        vec![
            Button::new(t!("Next"), PromptKind::Primary, move |_, window, cx| {
                let (me, mut draft, chosen) = (me.clone(), draft.clone(), chosen.clone());
                after(window, cx, move |window, cx| match chosen.get() {
                    2 => ask_minutes(me, draft, window, cx),
                    3 => ask_time(me, draft, window, cx),
                    n => {
                        draft.job.schedule = if n == 1 { Schedule::Watch } else { Schedule::Manual };
                        ask_conflict(me, draft, window, cx);
                    }
                });
                Ok(())
            }),
            Button::cancel(),
        ],
        window,
        cx,
    );
}

fn ask_minutes(me: WeakEntity<ServicesView>, draft: Draft, window: &mut Window, cx: &mut App) {
    let title = draft.title();
    let current = match draft.job.schedule {
        Schedule::Interval { minutes } => minutes.to_string(),
        _ => "15".to_string(),
    };
    prompt::show(
        title,
        Some(t!("Every how many minutes?").to_string()),
        Some((current, "15".to_string())),
        vec![
            Button::new(t!("Next"), PromptKind::Primary, move |text, window, cx| {
                let minutes: u32 = text.unwrap_or_default().trim().parse().map_err(|_| t!("A number of minutes is needed").to_string())?;
                if minutes == 0 {
                    return Err(t!("A number of minutes is needed").to_string());
                }
                let mut draft = draft.clone();
                draft.job.schedule = Schedule::Interval { minutes };
                let me = me.clone();
                after(window, cx, move |window, cx| ask_conflict(me, draft, window, cx));
                Ok(())
            }),
            Button::cancel(),
        ],
        window,
        cx,
    );
}

fn ask_time(me: WeakEntity<ServicesView>, draft: Draft, window: &mut Window, cx: &mut App) {
    let title = draft.title();
    let current = match &draft.job.schedule {
        Schedule::Daily { at } => sync_forms::engine_to_local(at),
        _ => "09:00".to_string(),
    };
    prompt::show(
        title,
        Some(t!("At what time? (HH:MM)").to_string()),
        Some((current, "09:00".to_string())),
        vec![
            Button::new(t!("Next"), PromptKind::Primary, move |text, window, cx| {
                let at = text.unwrap_or_default().trim().to_string();
                if !sync_forms::valid_time(&at) {
                    return Err(t!("A time is needed, as HH:MM").to_string());
                }
                let mut draft = draft.clone();
                draft.job.schedule = Schedule::Daily { at: sync_forms::local_to_engine(&at) };
                let me = me.clone();
                after(window, cx, move |window, cx| ask_conflict(me, draft, window, cx));
                Ok(())
            }),
            Button::cancel(),
        ],
        window,
        cx,
    );
}

fn ask_conflict(me: WeakEntity<ServicesView>, draft: Draft, window: &mut Window, cx: &mut App) {
    let title = draft.title();
    let selected = Rc::new(Cell::new(match draft.job.conflict {
        Conflict::KeepNewest => 0,
        Conflict::KeepBoth => 1,
        Conflict::Skip => 2,
    }));
    let chosen = selected.clone();
    prompt::show_with(
        title,
        Some(t!("What wins when both copies changed.").to_string()),
        None,
        vec![Choice {
            label: t!("On a conflict").into(),
            options: vec![t!("Keep Newest").into(), t!("Keep Both").into(), t!("Skip").into()],
            selected,
        }],
        vec![
            Button::new(t!("Next"), PromptKind::Primary, move |_, window, cx| {
                let mut draft = draft.clone();
                draft.job.conflict = match chosen.get() {
                    1 => Conflict::KeepBoth,
                    2 => Conflict::Skip,
                    _ => Conflict::KeepNewest,
                };
                let me = me.clone();
                after(window, cx, move |window, cx| ask_exclusions(me, draft, window, cx));
                Ok(())
            }),
            Button::cancel(),
        ],
        window,
        cx,
    );
}

fn ask_exclusions(me: WeakEntity<ServicesView>, draft: Draft, window: &mut Window, cx: &mut App) {
    let title = draft.title();
    prompt::show(
        title,
        Some(t!("Names or paths kept out of both folders, comma between.").to_string()),
        Some((sync_forms::exclusions_text(&draft.job.exclusions), t!("node_modules, *.tmp").to_string())),
        vec![
            Button::new(t!("Next"), PromptKind::Primary, move |text, window, cx| {
                let mut draft = draft.clone();
                draft.job.exclusions = sync_forms::parse_exclusions(&text.unwrap_or_default());
                let me = me.clone();
                after(window, cx, move |window, cx| ask_options(me, draft, window, cx));
                Ok(())
            }),
            Button::cancel(),
        ],
        window,
        cx,
    );
}

fn ask_options(me: WeakEntity<ServicesView>, draft: Draft, window: &mut Window, cx: &mut App) {
    let title = draft.title();
    let dry = Rc::new(Cell::new(draft.job.dry_run));
    let trash = Rc::new(Cell::new(draft.job.trash));
    let (dry_chosen, trash_chosen) = (dry.clone(), trash.clone());
    prompt::show_with_checks(
        title,
        Some(t!("Saved with the job; the page's Dry Run does one run only.").to_string()),
        Vec::new(),
        vec![
            Check { label: t!("Dry Run").into(), note: "".into(), on: dry },
            Check { label: t!("Trash").into(), note: t!("Deleted files go to .rf-trash").into(), on: trash },
        ],
        vec![
            Button::new(t!("Save"), PromptKind::Primary, move |_, _, cx| {
                let mut job = draft.job.clone();
                job.dry_run = dry_chosen.get();
                job.trash = trash_chosen.get();
                let _ = me.update(cx, |view, cx| view.save_sync_job(job, cx));
                Ok(())
            }),
            Button::cancel(),
        ],
        None,
        window,
        cx,
    );
}
