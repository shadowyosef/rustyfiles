//! The Sync service page: one card per folder-sync job with its state, its
//! progress and its buttons (run, dry run, pause, edit, log, delete), and the
//! way into the Add / Edit wizard. The jobs and the runs live in
//! `sync_runtime`; this file only draws and asks.

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rf_sync::{Job, LogEntry, LogKind};

use crate::prompt::{self, Button, Kind as PromptKind};
use crate::t;
use crate::theme::{self, Palette};

use super::sync_forms;
use super::sync_runtime::RunState;
use super::view::ServicesView;
use super::widgets;

pub fn render(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let jobs = view.sync_jobs.clone();
    let states = view.sync_states.clone();
    let all_paused = !jobs.is_empty() && jobs.iter().all(|job| job.paused);
    let mut col = v_flex().id("svc-sync-page").flex_1().min_h_0().overflow_y_scroll().px_5().py_4().gap_3();
    col = col.child(header(&jobs, all_paused, p, cx));
    if let Some(error) = view.error.clone() {
        col = col.child(div().text_xs().text_color(p.danger).child(error));
    }
    if let Some(notice) = view.notice.clone() {
        col = col.child(div().text_xs().text_color(p.text_secondary).child(notice));
    }
    if jobs.is_empty() {
        col = col.child(widgets::empty_state(t!("No sync yet. Add one with the two folders you want kept together."), p));
    }
    for (i, job) in jobs.iter().enumerate() {
        let state = states.get(&job.id).cloned().unwrap_or_default();
        col = col.child(job_card(view, i, job, &state, p, cx));
    }
    col.into_any_element()
}

fn header(jobs: &[Job], all_paused: bool, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    h_flex()
        .gap_3()
        .items_center()
        .child(
            div()
                .size(px(28.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .bg(p.accent.opacity(0.14))
                .child(Icon::new(L::RefreshCw).size(px(16.)).text_color(p.accent)),
        )
        .child(
            v_flex()
                .min_w_0()
                .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(t!("Sync")))
                .child(div().text_xs().text_color(p.text_secondary).truncate().child(t!("Keep two folders together, on a schedule or by hand"))),
        )
        .child(div().flex_1())
        .child(add_button(p, cx))
        .when(!jobs.is_empty(), |row| {
            row.child(
                widgets::button("sync-pause-all", if all_paused { t!("Resume All") } else { t!("Pause All") }, false, p)
                    .on_click(cx.listener(move |v, _, _, cx| if all_paused { v.resume_all_sync(cx) } else { v.pause_all_sync(cx) })),
            )
        })
        .into_any_element()
}

/// "Add Sync" with its plus (the app's button, with an icon before the label).
fn add_button(p: &Palette, cx: &mut Context<ServicesView>) -> Stateful<Div> {
    h_flex()
        .id("sync-add")
        .h(px(30.))
        .px_3()
        .gap_1p5()
        .items_center()
        .justify_center()
        .rounded(theme::RADIUS_SM)
        .text_sm()
        .cursor_pointer()
        .bg(p.accent)
        .text_color(p.accent_text)
        .hover(|s| s.opacity(0.88))
        .active(|s| s.opacity(0.76))
        .child(Icon::new(L::Plus).size(px(14.)))
        .child(div().child(t!("Add Sync")))
        .on_click(cx.listener(|v, _, window, cx| v.add_sync(window, cx)))
}

fn job_card(view: &ServicesView, i: usize, job: &Job, state: &RunState, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let id = job.id.clone();
    let name = if job.name.trim().is_empty() { sync_forms::generated_name(job) } else { job.name.clone() };
    let paths = format!("{} → {}", job.a.display(), job.b.display());
    let mode = sync_forms::mode_label(job.mode);
    let schedule = sync_forms::schedule_label(&job.schedule);
    let last = sync_forms::last_run_text(job.last_run.as_deref());
    let paused = job.paused;
    let log_open = view.sync_log_open.as_deref() == Some(job.id.as_str());

    let run = {
        let id = id.clone();
        widgets::button(("sync-run", i), t!("Sync Now"), true, p).on_click(cx.listener(move |v, _, _, cx| v.sync_now(&id, false, cx)))
    };
    let dry = {
        let id = id.clone();
        widgets::button(("sync-dry", i), t!("Dry Run"), false, p).on_click(cx.listener(move |v, _, _, cx| v.sync_now(&id, true, cx)))
    };
    let pause = {
        let id = id.clone();
        widgets::button(("sync-pause", i), if paused { t!("Resume") } else { t!("Pause") }, false, p)
            .on_click(cx.listener(move |v, _, _, cx| v.set_sync_paused(&id, !paused, cx)))
    };
    let edit = {
        let id = id.clone();
        widgets::button(("sync-edit", i), t!("Settings"), false, p)
            .on_click(cx.listener(move |v, _, window, cx| v.edit_sync(id.clone(), window, cx)))
    };
    let log = {
        let id = id.clone();
        widgets::button(("sync-log", i), if log_open { t!("Hide Log") } else { t!("View Log") }, false, p)
            .on_click(cx.listener(move |v, _, _, cx| v.toggle_sync_log(&id, cx)))
    };
    let delete = {
        let id = id.clone();
        widgets::button(("sync-delete", i), t!("Delete"), false, p)
            .on_click(cx.listener(move |v, _, window, cx| v.delete_sync(id.clone(), window, cx)))
    };

    let syncing = match state {
        RunState::Syncing { done, total, path } => Some((*done, *total, path.clone())),
        _ => None,
    };
    let error = match state {
        RunState::Error(text) => Some(text.clone()),
        _ => None,
    };
    let log_rows = log_open.then(|| log_list(view, &job.id, p));

    v_flex()
        .id(("sync-job", i))
        .rounded(theme::RADIUS)
        .border_1()
        .border_color(p.border)
        .bg(p.tile_bg)
        .p_4()
        .gap_2()
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(Icon::new(L::RefreshCw).size(px(15.)).text_color(p.accent))
                .child(div().flex_1().min_w_0().text_sm().font_weight(FontWeight::SEMIBOLD).truncate().child(crate::rtl::display_text(&name)))
                .child(state_chip(state, p)),
        )
        .child(div().text_xs().text_color(p.text_secondary).truncate().child(paths))
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .text_xs()
                .text_color(p.text_tertiary)
                .child(mode)
                .child("·")
                .child(schedule)
                .child("·")
                .child(sync_forms::conflict_label(job.conflict))
                .children(last.map(|at| format!("· {} {at}", t!("Last run"))))
                .when(paused, |row| row.child(format!("· {}", t!("Paused")))),
        )
        .children(syncing.map(|(done, total, path)| {
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().flex_1().min_w_0().child(progress(done, total, p)))
                        .child(div().flex_shrink_0().text_xs().text_color(p.text_secondary).child(format!("{done} / {total}")))
                        .child({
                            let id = id.clone();
                            widgets::button(("sync-cancel", i), t!("Cancel"), false, p)
                                .on_click(cx.listener(move |v, _, _, cx| v.cancel_sync(&id, cx)))
                        }),
                )
                .child(div().text_xs().text_color(p.text_tertiary).truncate().child(path))
        }))
        .children(error.map(|text| {
            h_flex()
                .gap_2()
                .items_center()
                .child(Icon::new(L::TriangleAlert).size(px(13.)).flex_shrink_0().text_color(p.danger))
                .child(div().flex_1().min_w_0().text_xs().text_color(p.danger).truncate().child(text))
                .child({
                    let id = id.clone();
                    widgets::button(("sync-error-clear", i), t!("Clear"), false, p)
                        .on_click(cx.listener(move |v, _, _, cx| v.clear_sync_error(&id, cx)))
                })
        }))
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .child(run)
                .child(dry)
                .child(pause)
                .child(edit)
                .child(log)
                .child(delete),
        )
        .children(log_rows)
        .into_any_element()
}

fn state_chip(state: &RunState, p: &Palette) -> AnyElement {
    let (dot, label) = match state {
        RunState::Idle => (p.text_tertiary, t!("Idle").to_string()),
        RunState::Syncing { done, total, .. } => (p.accent, format!("{} {done}/{total}", t!("Syncing"))),
        RunState::Watching => (widgets::running_green(), t!("Watching").to_string()),
        RunState::Error(_) => (p.danger, t!("Error").to_string()),
    };
    h_flex()
        .gap_1p5()
        .items_center()
        .child(div().size(px(8.)).rounded_full().bg(dot))
        .child(div().text_xs().text_color(p.text_secondary).child(label))
        .into_any_element()
}

fn progress(done: usize, total: usize, p: &Palette) -> impl IntoElement {
    let fraction = if total == 0 { 0. } else { (done as f32 / total as f32).clamp(0., 1.) };
    div().h(px(6.)).w_full().rounded_full().bg(p.divider).child(div().h_full().rounded_full().bg(p.accent).w(relative(fraction)))
}

/// The job's log, newest first, a bounded list (the file keeps the rest).
fn log_list(view: &ServicesView, id: &str, p: &Palette) -> AnyElement {
    let entries = view.sync.logs(id);
    let mut rows = v_flex().gap_1();
    if entries.is_empty() {
        rows = rows.child(widgets::empty_state(t!("No runs yet."), p));
    }
    for (i, entry) in entries.iter().rev().take(20).enumerate() {
        rows = rows.child(log_row(i, entry, p));
    }
    v_flex()
        .gap_1()
        .p_2()
        .rounded(theme::RADIUS_SM)
        .bg(p.hover)
        .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(p.text_tertiary).child(t!("Log")))
        .child(rows)
        .into_any_element()
}

fn log_row(i: usize, entry: &LogEntry, p: &Palette) -> AnyElement {
    let (icon, color) = match entry.kind {
        LogKind::Copied | LogKind::Updated => (L::Check, p.accent),
        LogKind::Deleted => (L::X, p.danger),
        LogKind::Error => (L::TriangleAlert, p.danger),
        LogKind::Skipped => (L::FileText, p.text_tertiary),
    };
    let at = entry.at.get(11..16).unwrap_or_default();
    let text = if entry.path.is_empty() { entry.message.clone() } else { format!("{}: {}", entry.path, entry.message) };
    h_flex()
        .id(("sync-log", i))
        .gap_2()
        .items_center()
        .child(Icon::new(icon).size(px(12.)).flex_shrink_0().text_color(color))
        .child(div().flex_shrink_0().text_xs().text_color(p.text_tertiary).child(at.to_string()))
        .child(div().flex_1().min_w_0().text_xs().truncate().child(text))
        .into_any_element()
}

impl ServicesView {
    /// Reads the runtime's copy again (after a change, and in the watch loop).
    pub(super) fn refresh_sync(&mut self) {
        self.sync_jobs = self.sync.jobs();
        self.sync_states = self.sync.states();
    }

    pub(super) fn add_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        super::sync_wizard::start_new(self, window, cx);
    }

    pub(super) fn edit_sync(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        super::sync_wizard::start_edit(self, &id, window, cx);
    }

    /// Queues a run (`dry_run` plans only); the runner does it off this thread.
    pub(super) fn sync_now(&mut self, id: &str, dry_run: bool, cx: &mut Context<Self>) {
        self.sync.sync_now(id, dry_run);
        cx.notify();
    }

    pub(super) fn cancel_sync(&mut self, id: &str, cx: &mut Context<Self>) {
        self.sync.cancel(id);
        self.notice = Some(t!("Stopping...").to_string());
        cx.notify();
    }

    pub(super) fn set_sync_paused(&mut self, id: &str, paused: bool, cx: &mut Context<Self>) {
        match self.sync.set_paused(id, paused) {
            Ok(()) => self.notice = Some(if paused { t!("Sync paused").to_string() } else { t!("Sync resumed").to_string() }),
            Err(e) => self.error = Some(e.to_string()),
        }
        self.refresh_sync();
        cx.notify();
    }

    pub(super) fn pause_all_sync(&mut self, cx: &mut Context<Self>) {
        match self.sync.pause_all() {
            Ok(()) => self.notice = Some(t!("Every sync is paused").to_string()),
            Err(e) => self.error = Some(e.to_string()),
        }
        self.refresh_sync();
        cx.notify();
    }

    pub(super) fn resume_all_sync(&mut self, cx: &mut Context<Self>) {
        match self.sync.resume_all() {
            Ok(()) => self.notice = Some(t!("Every sync is running again").to_string()),
            Err(e) => self.error = Some(e.to_string()),
        }
        self.refresh_sync();
        cx.notify();
    }

    pub(super) fn clear_sync_error(&mut self, id: &str, cx: &mut Context<Self>) {
        self.sync.clear_error(id);
        self.refresh_sync();
        cx.notify();
    }

    pub(super) fn toggle_sync_log(&mut self, id: &str, cx: &mut Context<Self>) {
        self.sync_log_open = if self.sync_log_open.as_deref() == Some(id) { None } else { Some(id.to_string()) };
        cx.notify();
    }

    /// Keeps a wizard's job: a generated name when it has none, then the store.
    pub(super) fn save_sync_job(&mut self, mut job: Job, cx: &mut Context<Self>) {
        if job.name.trim().is_empty() {
            job.name = sync_forms::generated_name(&job);
        }
        match self.sync.upsert(job) {
            Ok(()) => {
                self.notice = Some(t!("Sync saved").to_string());
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        self.refresh_sync();
        cx.notify();
    }

    /// Deletes a job after a confirmation (the folders are never touched).
    pub(super) fn delete_sync(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(job) = self.sync_jobs.iter().find(|job| job.id == id).cloned() else { return };
        let name = if job.name.trim().is_empty() { sync_forms::generated_name(&job) } else { job.name };
        let me = cx.entity().downgrade();
        prompt::show(
            format!("{}: {name}", t!("Delete")),
            Some(t!("The job and its log are removed; the folders are not touched.").to_string()),
            None,
            vec![
                Button::new(t!("Delete"), PromptKind::Danger, move |_, _, cx| {
                    let _ = me.update(cx, |v, cx| {
                        match v.sync.remove(&id) {
                            Ok(()) => v.notice = Some(t!("Sync removed").to_string()),
                            Err(e) => v.error = Some(e.to_string()),
                        }
                        if v.sync_log_open.as_deref() == Some(id.as_str()) {
                            v.sync_log_open = None;
                        }
                        v.refresh_sync();
                        cx.notify();
                    });
                    Ok(())
                }),
                Button::cancel(),
            ],
            window,
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::RunState;

    #[test]
    fn a_state_reads_as_one_line() {
        assert!(RunState::Syncing { done: 1, total: 2, path: "x".into() }.is_syncing());
        assert!(!RunState::default().is_syncing());
        assert_eq!(RunState::default(), RunState::Idle);
    }
}
