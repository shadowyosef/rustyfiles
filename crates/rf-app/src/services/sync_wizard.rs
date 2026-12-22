//! The Add / Edit Sync form: every setting of a job on one screen, in the app's
//! own dialog (`prompt::show_form`). The form is a view of its own, made inside
//! the dialog's window (see `system_forms`: an `InputState` made in the page's
//! window hangs the dialog), and the dialog's Save button reads it through the
//! slot it is handed back in.
//!
//! The two folders are chosen with Windows' own folder picker, never typed: the
//! picker runs on the shell thread and its answer comes back in a task.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::input::InputState;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rf_sync::{Conflict, Job, Mode, Schedule};

use crate::prompt::{self, Body, Button, Kind as PromptKind};
use crate::t;
use crate::theme::{self, Palette};

use super::sync_forms;
use super::view::ServicesView;
use super::widgets;

/// Which folder a "Choose…" button picks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    A,
    B,
}

/// The schedule row chosen; the minutes and the time are read when it is saved.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ScheduleKind {
    Manual,
    Watch,
    Interval,
    Daily,
}

pub(super) fn start_new(view: &mut ServicesView, window: &mut Window, cx: &mut Context<ServicesView>) {
    let mut job = Job { id: sync_forms::new_id(&view.sync_jobs), ..Job::default() };
    job.exclusions = sync_forms::parse_exclusions(sync_forms::DEFAULT_EXCLUSIONS);
    open_form(job, false, window, cx);
}

pub(super) fn start_edit(view: &mut ServicesView, id: &str, window: &mut Window, cx: &mut Context<ServicesView>) {
    let Some(job) = view.sync_jobs.iter().find(|job| job.id == id).cloned() else { return };
    open_form(job, true, window, cx);
}

/// The one dialog, with the form in it; Save saves or says what is missing.
fn open_form(initial: Job, editing: bool, window: &mut Window, cx: &mut Context<ServicesView>) {
    let slot: Rc<RefCell<Option<Entity<SyncForm>>>> = Rc::new(RefCell::new(None));
    let form_slot = slot.clone();
    let me = cx.entity().downgrade();
    let save = Button::new(t!("Save"), PromptKind::Primary, move |_, _, cx| {
        let Some(form) = form_slot.borrow().clone() else { return Ok(()) };
        // (tried: the field messages under the fields show from now on)
        let result = form.update(cx, |form, cx| {
            form.tried = true;
            let result = form.values(cx);
            cx.notify();
            result
        });
        match result {
            Ok(job) => {
                let _ = me.update(cx, |view, cx| view.save_sync_job(job, cx));
                Ok(())
            }
            Err(e) => Err(e),
        }
    });
    let title = if editing { t!("Edit Sync") } else { t!("Add Sync") };
    prompt::show_form(title, None, body(initial, slot), vec![save, Button::cancel()], window, cx);
}

/// The job being edited, in the form's fields.
pub struct SyncForm {
    /// The saved job: everything the form does not change (log, last run, pause)
    /// stays as it is.
    base: Job,
    name: Entity<InputState>,
    a: PathBuf,
    b: PathBuf,
    mode: Mode,
    schedule: ScheduleKind,
    minutes: Entity<InputState>,
    at: Entity<InputState>,
    conflict: Conflict,
    exclusions: Entity<InputState>,
    dry_run: bool,
    trash: bool,
    /// Set by Save: the messages under the fields show only after it.
    tried: bool,
    _pick: Option<Task<()>>,
}

impl SyncForm {
    pub fn new(initial: Job, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut input = |value: String, placeholder: String, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut s = InputState::new(window, cx).placeholder(placeholder);
                s.set_value(value, window, cx);
                s
            })
        };
        let (schedule, minutes, at) = match &initial.schedule {
            Schedule::Manual => (ScheduleKind::Manual, String::new(), String::new()),
            Schedule::Watch => (ScheduleKind::Watch, String::new(), String::new()),
            Schedule::Interval { minutes } => (ScheduleKind::Interval, minutes.to_string(), String::new()),
            Schedule::Daily { at } => (ScheduleKind::Daily, String::new(), sync_forms::engine_to_local(at)),
        };
        Self {
            name: input(initial.name.clone(), t!("generated from the folders").to_string(), cx),
            a: initial.a.clone(),
            b: initial.b.clone(),
            mode: initial.mode,
            schedule,
            minutes: input(minutes, "15".to_string(), cx),
            at: input(at, "09:00".to_string(), cx),
            conflict: initial.conflict,
            exclusions: input(sync_forms::exclusions_text(&initial.exclusions), t!("node_modules, *.tmp").to_string(), cx),
            dry_run: initial.dry_run,
            trash: initial.trash,
            base: initial,
            tried: false,
            _pick: None,
        }
    }

    pub fn has_keys(&self, window: &Window, cx: &App) -> bool {
        [&self.name, &self.minutes, &self.at, &self.exclusions].iter().any(|i| i.read(cx).focus_handle(cx).is_focused(window))
    }

    pub fn enter(&mut self, first: bool, window: &mut Window, cx: &mut App) {
        let target = if first { &self.name } else { &self.exclusions };
        let handle = target.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Opens the native folder picker for one side and keeps its answer.
    fn pick_folder(&mut self, side: Side, cx: &mut Context<Self>) {
        let (tx, rx) = futures::channel::oneshot::channel::<Option<PathBuf>>();
        rf_win::sta::run(move |owner| {
            let _ = tx.send(rf_win::dialogs::pick(owner, t!("Choose the folder"), rf_win::dialogs::Pick::Folder));
        });
        self._pick = Some(cx.spawn(async move |this, cx| {
            let Ok(Some(path)) = rx.await else { return };
            let _ = this.update(cx, |form, cx| {
                match side {
                    Side::A => form.a = path,
                    Side::B => form.b = path,
                }
                cx.notify();
            });
        }));
    }

    /// The minutes of an Interval, or why they are not a number.
    fn minutes_value(&self, cx: &App) -> Result<u32, String> {
        let minutes: u32 = self.minutes.read(cx).value().trim().parse().map_err(|_| t!("A number of minutes is needed").to_string())?;
        if minutes == 0 {
            return Err(t!("A number of minutes is needed").to_string());
        }
        Ok(minutes)
    }

    /// The "HH:MM" of a Daily on the user's clock, or why it is not a time.
    fn time_value(&self, cx: &App) -> Result<String, String> {
        let at = self.at.read(cx).value().trim().to_string();
        if !sync_forms::valid_time(&at) {
            return Err(t!("A time is needed, as HH:MM").to_string());
        }
        Ok(at)
    }

    /// The job the fields make, or why they make none.
    pub fn values(&self, cx: &App) -> Result<Job, String> {
        if self.a.as_os_str().is_empty() {
            return Err(t!("Choose Folder A").to_string());
        }
        if self.b.as_os_str().is_empty() {
            return Err(t!("Choose Folder B").to_string());
        }
        if self.a == self.b {
            return Err(t!("The two folders must differ").to_string());
        }
        let schedule = match self.schedule {
            ScheduleKind::Manual => Schedule::Manual,
            ScheduleKind::Watch => Schedule::Watch,
            ScheduleKind::Interval => Schedule::Interval { minutes: self.minutes_value(cx)? },
            ScheduleKind::Daily => Schedule::Daily { at: sync_forms::local_to_engine(&self.time_value(cx)?) },
        };
        let mut job = self.base.clone();
        job.name = self.name.read(cx).value().trim().to_string();
        job.a = self.a.clone();
        job.b = self.b.clone();
        job.mode = self.mode;
        job.schedule = schedule;
        job.conflict = self.conflict;
        job.exclusions = sync_forms::parse_exclusions(&self.exclusions.read(cx).value());
        job.dry_run = self.dry_run;
        job.trash = self.trash;
        Ok(job)
    }
}

impl Render for SyncForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let border = |focused: bool| if focused { p.accent } else { p.border };
        let focused = |i: &Entity<InputState>, cx: &App| i.read(cx).focus_handle(cx).is_focused(window);

        let mut modes = v_flex().gap_1();
        for (i, (mode, label)) in [(Mode::TwoWay, t!("Two Way")), (Mode::Mirror, t!("Mirror")), (Mode::Backup, t!("Backup"))].into_iter().enumerate() {
            modes = modes.child(radio_row(("sync-mode", i), self.mode == mode, label.to_string(), &p, cx, move |f| f.mode = mode));
        }
        let mut schedules = v_flex().gap_1();
        for (i, (kind, label)) in [
            (ScheduleKind::Manual, t!("Manual")),
            (ScheduleKind::Watch, t!("Watch")),
            (ScheduleKind::Interval, t!("Interval")),
            (ScheduleKind::Daily, t!("Daily")),
        ]
        .into_iter()
        .enumerate()
        {
            schedules = schedules.child(radio_row(("sync-schedule", i), self.schedule == kind, label.to_string(), &p, cx, move |f| f.schedule = kind));
        }
        let mut conflicts = v_flex().gap_1();
        for (i, (conflict, label)) in [
            (Conflict::KeepNewest, t!("Keep Newest")),
            (Conflict::KeepBoth, t!("Keep Both")),
            (Conflict::Skip, t!("Skip")),
        ]
        .into_iter()
        .enumerate()
        {
            conflicts = conflicts.child(radio_row(("sync-conflict", i), self.conflict == conflict, label.to_string(), &p, cx, move |f| f.conflict = conflict));
        }

        let a_missing = self.tried && self.a.as_os_str().is_empty();
        let b_missing = self.tried && self.b.as_os_str().is_empty();
        let same = !self.a.as_os_str().is_empty() && self.a == self.b;
        let minutes_error = if self.tried && self.schedule == ScheduleKind::Interval { self.minutes_value(cx).err() } else { None };
        let time_error = if self.tried && self.schedule == ScheduleKind::Daily { self.time_value(cx).err() } else { None };

        v_flex()
            .id("sync-form")
            .gap_3()
            .max_h(px(520.))
            .overflow_y_scroll()
            .child(field(t!("Job name"), prompt::text_box(&self.name, false, None, border(focused(&self.name, cx)), &p), &p))
            .child(section(
                t!("Folders"),
                v_flex()
                    .gap_2()
                    .child(field(
                        t!("Folder A"),
                        folder_row(
                            ("sync-a", "sync-a-choose"),
                            &self.a,
                            &p,
                            cx,
                            |f, cx| f.pick_folder(Side::A, cx),
                        ),
                        &p,
                    ))
                    .children(a_missing.then(|| error_text(t!("Choose Folder A"), &p)))
                    .child(field(
                        t!("Folder B"),
                        folder_row(
                            ("sync-b", "sync-b-choose"),
                            &self.b,
                            &p,
                            cx,
                            |f, cx| f.pick_folder(Side::B, cx),
                        ),
                        &p,
                    ))
                    .children(b_missing.then(|| error_text(t!("Choose Folder B"), &p)))
                    .children(same.then(|| error_text(t!("The two folders must differ"), &p))),
                &p,
            ))
            .child(section(t!("Mode"), modes, &p))
            .child(section(
                t!("Schedule"),
                v_flex()
                    .gap_2()
                    .child(schedules)
                    .when(self.schedule == ScheduleKind::Interval, |d| {
                        d.child(field(
                            t!("Every how many minutes?"),
                            prompt::text_box(&self.minutes, false, None, border(focused(&self.minutes, cx)), &p),
                            &p,
                        ))
                        .children(minutes_error.map(|e| error_text(e, &p)))
                    })
                    .when(self.schedule == ScheduleKind::Daily, |d| {
                        d.child(field(
                            t!("At what time? (HH:MM)"),
                            prompt::text_box(&self.at, false, None, border(focused(&self.at, cx)), &p),
                            &p,
                        ))
                        .children(time_error.map(|e| error_text(e, &p)))
                    }),
                &p,
            ))
            .child(section(t!("On a conflict"), conflicts, &p))
            .child(field(
                t!("Exclusions"),
                prompt::text_box(&self.exclusions, false, None, border(focused(&self.exclusions, cx)), &p),
                &p,
            ))
            .child(
                v_flex()
                    .gap_1()
                    .child(switch("sync-dry", self.dry_run, t!("Dry Run").to_string(), &p, cx, |f| f.dry_run = !f.dry_run))
                    .child(switch("sync-trash", self.trash, t!("Trash").to_string(), &p, cx, |f| f.trash = !f.trash)),
            )
    }
}

/// The [`Body`] `prompt::show_form` takes: the form is made inside the dialog's
/// own window (its text boxes belong there) and handed back through `slot`.
pub fn body(initial: Job, slot: Rc<RefCell<Option<Entity<SyncForm>>>>) -> prompt::MakeBody {
    Box::new(move |_submit, window, cx| {
        let form = cx.new(|cx| SyncForm::new(initial.clone(), window, cx));
        *slot.borrow_mut() = Some(form.clone());
        let keys_form = form.clone();
        let enter_form = form.clone();
        let keys: Rc<dyn Fn(&Window, &App) -> bool> = Rc::new(move |window, cx| keys_form.read(cx).has_keys(window, cx));
        let enter: Rc<dyn Fn(bool, &mut Window, &mut App)> = Rc::new(move |first, window, cx| {
            let _ = enter_form.update(cx, |f, cx| f.enter(first, window, cx));
        });
        Body { view: form.into(), has_keys: keys, enter }
    })
}

/// A labelled control.
fn field(label: impl Into<SharedString>, control: impl IntoElement, p: &Palette) -> impl IntoElement {
    v_flex().gap_1().child(div().text_xs().text_color(p.text_secondary).child(label.into())).child(control)
}

/// A titled group of rows.
fn section(title: impl Into<SharedString>, content: impl IntoElement, p: &Palette) -> impl IntoElement {
    v_flex()
        .gap_2()
        .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(p.text_tertiary).child(title.into()))
        .child(content)
}

/// The path chosen (or that none is) and its "Choose…" button.
fn folder_row(
    id: (&'static str, &'static str),
    path: &Path,
    p: &Palette,
    cx: &mut Context<SyncForm>,
    pick: impl Fn(&mut SyncForm, &mut Context<SyncForm>) + 'static,
) -> impl IntoElement {
    h_flex()
        .id(id.0)
        .h(px(34.))
        .gap_2()
        .items_center()
        .px_2()
        .rounded(theme::RADIUS_SM)
        .bg(p.hover)
        .child(Icon::new(L::Folder).size(px(14.)).flex_shrink_0().text_color(p.text_secondary))
        .child(div().flex_1().min_w_0().text_sm().truncate().child(if path.as_os_str().is_empty() {
            t!("No folder chosen").to_string()
        } else {
            path.display().to_string()
        }))
        .child(widgets::button(id.1, t!("Choose…"), false, p).on_click(cx.listener(move |f, _, _, cx| pick(f, cx))))
}

/// A row with a radio mark: one of the mutually exclusive values.
fn radio_row(
    id: (&'static str, usize),
    on: bool,
    label: String,
    p: &Palette,
    cx: &mut Context<SyncForm>,
    run: impl Fn(&mut SyncForm) + 'static,
) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h(px(30.))
        .gap_2()
        .items_center()
        .px_2()
        .rounded(theme::RADIUS_SM)
        .cursor_pointer()
        .hover(|s| s.bg(p.hover))
        .child(radio_mark(on, p))
        .child(div().text_sm().child(label))
        .on_click(cx.listener(move |f, _, _, cx| {
            run(f);
            cx.notify();
        }))
}

fn radio_mark(on: bool, p: &Palette) -> Div {
    let mark = div()
        .size(px(16.))
        .flex_shrink_0()
        .rounded_full()
        .border_1()
        .border_color(if on { p.accent } else { p.border });
    if on {
        mark.flex().items_center().justify_center().child(div().size(px(8.)).rounded_full().bg(p.accent))
    } else {
        mark
    }
}

/// A check row for an on/off field.
fn switch(
    id: &'static str,
    on: bool,
    label: String,
    p: &Palette,
    cx: &mut Context<SyncForm>,
    run: impl Fn(&mut SyncForm) + 'static,
) -> Stateful<Div> {
    widgets::switch_row(id, on, label, p).on_click(cx.listener(move |f, _, _, cx| {
        run(f);
        cx.notify();
    }))
}

fn error_text(text: impl Into<SharedString>, p: &Palette) -> Div {
    div().text_xs().text_color(p.danger).child(text.into())
}
