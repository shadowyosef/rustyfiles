//! The Azkar service page: the adhkar and the tasbih with their counters,
//! the routines that go through a list of them, and the reminders. The data
//! lives in `azkar_runtime` on top of the `rf_azkar` engine; the dialogs and
//! the export / import are in `azkar_edit`.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::input::InputState;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rf_azkar::{Dhikr, Kind, Store};

use crate::prompt::{self, Button, Kind as PromptKind};
use crate::t;
use crate::theme::{self, Palette};

use super::view::ServicesView;
use super::{azkar_forms, widgets};

pub fn render(view: &mut ServicesView, p: &Palette, window: &mut Window, cx: &mut Context<ServicesView>) -> AnyElement {
    let store = view.azkar_store.clone();
    let query = search_query(view, window, cx);
    let search = view.azkar_search.clone();
    // The scroll is the page's: more adhkar than fit are read by scrolling, not by a taller card.
    let mut col = v_flex().id("svc-azkar").flex_1().min_h_0().overflow_y_scroll().px_5().py_4().gap_3();
    col = col.child(header(p, cx));
    if let Some(search) = search {
        col = col.child(search_row(&search, p));
    }
    if let Some(error) = view.error.clone() {
        col = col.child(div().text_xs().text_color(p.danger).child(error));
    }
    if let Some(notice) = view.notice.clone() {
        col = col.child(div().text_xs().text_color(p.text_secondary).child(notice));
    }
    col = col.child(summary(&store, p));
    if let Some(card) = routine_card(view, &store, p, cx) {
        col = col.child(card);
    }
    col = col.child(dhikr_card(Kind::Dhikr, &store, &query, p, cx));
    col = col.child(dhikr_card(Kind::Tasbih, &store, &query, p, cx));
    col = col.child(routines_card(&store, p, cx));
    col = col.child(reminders_card(&store, p, cx));
    col.into_any_element()
}

/// The search box's text, made on first draw (an input needs a window) and typed into live.
fn search_query(view: &mut ServicesView, window: &mut Window, cx: &mut Context<ServicesView>) -> String {
    if view.azkar_search.is_none() {
        let e = cx.new(|cx| InputState::new(window, cx).placeholder(t!("Search")));
        // Typing redraws the page (the box is not a view of its own).
        cx.observe(&e, |_, _, cx| cx.notify()).detach();
        view.azkar_search = Some(e);
    }
    view.azkar_search.as_ref().map(|e| e.read(cx).value().trim().to_string()).unwrap_or_default()
}

fn search_row(search: &Entity<InputState>, p: &Palette) -> AnyElement {
    h_flex()
        .h(px(32.))
        .w_full()
        .px_2()
        .gap_1()
        .items_center()
        .rounded(theme::RADIUS_SM)
        .bg(p.hover)
        .border_1()
        .border_color(p.border)
        .child(Icon::new(L::Search).size(px(14.)).flex_shrink_0().text_color(p.text_secondary))
        .child(crate::text_menu::input(search).appearance(false).cleanable(true))
        .into_any_element()
}

fn header(p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    v_flex()
        .gap_2()
        .child(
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
                        .child(Icon::new(L::Sparkles).size(px(16.)).text_color(p.accent)),
                )
                .child(
                    v_flex()
                        .min_w_0()
                        .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(t!("Azkar")))
                        .child(div().text_xs().text_color(p.text_secondary).truncate().child(t!("Adhkar, tasbih, routines and reminders"))),
                )
                .child(div().flex_1())
                .child(widgets::button("azkar-preview", t!("Test"), false, p).on_click(cx.listener(|_, _, window, cx| {
                    super::azkar_island::preview(window, cx);
                })))
                .child(
                    widgets::button("azkar-settings", t!("Settings"), false, p)
                        .on_click(cx.listener(|v, _, window, cx| v.open_azkar_settings(window, cx))),
                ),
        )
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .child(
                    widgets::button("azkar-new-dhikr", t!("New dhikr"), false, p)
                        .on_click(cx.listener(|v, _, window, cx| v.new_dhikr(Kind::Dhikr, window, cx))),
                )
                .child(
                    widgets::button("azkar-new-tasbih", t!("New tasbih"), false, p)
                        .on_click(cx.listener(|v, _, window, cx| v.new_dhikr(Kind::Tasbih, window, cx))),
                )
                .child(widgets::button("azkar-export", t!("Export"), false, p).on_click(cx.listener(|v, _, _, cx| v.export_dhikrs(cx))))
                .child(widgets::button("azkar-import", t!("Import"), false, p).on_click(cx.listener(|v, _, _, cx| v.import_dhikrs(cx)))),
        )
        .into_any_element()
}

/// Today's progress at the top: how many items reached their target.
fn summary(store: &Store, p: &Palette) -> AnyElement {
    let (done, total) = store.summary();
    let text = t!("{done} of {total} adhkar done today").replace("{done}", &done.to_string()).replace("{total}", &total.to_string());
    h_flex()
        .gap_2()
        .items_center()
        .child(div().text_xs().text_color(p.text_secondary).child(text))
        .child(div().flex_1())
        .child(div().h(px(4.)).w(px(160.)).rounded_full().bg(p.divider).child(
            div().h_full().rounded_full().bg(p.accent).w(relative(if total == 0 { 0. } else { done as f32 / total as f32 })),
        ))
        .into_any_element()
}

/// A section as the app's cards: a title row and its content.
fn card(id: &'static str, icon: L, title: String, end: Option<AnyElement>, body: AnyElement, p: &Palette) -> AnyElement {
    v_flex()
        .id(id)
        .rounded(theme::RADIUS)
        .border_1()
        .border_color(p.border)
        .bg(p.tile_bg)
        .p_4()
        .gap_3()
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(Icon::new(icon).size(px(15.)).text_color(p.accent))
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().flex_1())
                .children(end),
        )
        .child(body)
        .into_any_element()
}

/// The routine being said: its current item, its counter and Next / Stop.
fn routine_card(view: &ServicesView, store: &Store, p: &Palette, cx: &mut Context<ServicesView>) -> Option<AnyElement> {
    let (id, index) = view.current.clone()?;
    let routine = store.routine(&id)?;
    let item = routine.items.get(index)?;
    let dhikr = store.dhikr(item)?;
    let done = store.counters.of(item);
    let reached = done >= dhikr.count;
    let body = v_flex()
        .gap_2()
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(div().text_xs().text_color(p.text_secondary).child(format!(
                    "{} · {} / {}",
                    crate::rtl::display_text(&routine.name),
                    index + 1,
                    routine.items.len()
                )))
                .child(div().flex_1())
                .child(div().text_xs().text_color(if reached { p.accent } else { p.text_secondary }).child(format!("{done} / {}", dhikr.count))),
        )
        .child(div().text_sm().child(crate::rtl::display_text(&dhikr.text)))
        .child(
            h_flex()
                .gap_2()
                .child(
                    widgets::icon_button("azkar-current-plus", L::Plus, t!("Add one"), p)
                        .on_click(cx.listener(|v, _, _, cx| v.bump_current(cx))),
                )
                .child(widgets::button("azkar-current-next", t!("Next"), true, p).on_click(cx.listener(|v, _, _, cx| v.next_routine(cx))))
                .child(widgets::button("azkar-current-stop", t!("Stop"), false, p).on_click(cx.listener(|v, _, _, cx| v.stop_routine(cx)))),
        );
    Some(card("azkar-current", L::Play, t!("Routine").to_string(), None, body.into_any_element(), p))
}

/// One kind of item (adhkar or tasbih): a row each with its count, a bar, a "+" and a reset
/// (and for the user's own, a pencil and an X).
fn dhikr_card(kind: Kind, store: &Store, query: &str, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let (title, icon) = match kind {
        Kind::Dhikr => (t!("Adhkar"), L::Sparkles),
        Kind::Tasbih => (t!("Tasbih"), L::Repeat),
    };
    let mut rows = v_flex().gap_1();
    let items: Vec<&Dhikr> = store.dhikrs.iter().filter(|d| d.kind == kind && matches(&d.text, query)).collect();
    if items.is_empty() {
        rows = rows.child(widgets::empty_state(if query.is_empty() { t!("Nothing here yet.") } else { t!("No matches.") }, p));
    }
    for (i, d) in items.into_iter().enumerate() {
        let done = store.counters.of(&d.id);
        let reached = done >= d.count;
        let plus_id = d.id.clone();
        let reset_id = d.id.clone();
        let edit_id = d.id.clone();
        let delete_id = d.id.clone();
        let own = !d.builtin;
        rows = rows.child(
            v_flex()
                .id(("azkar-item", i))
                .gap_1p5()
                .p_2()
                .rounded(theme::RADIUS_SM)
                .when(reached, |r| r.bg(p.accent.opacity(0.12)))
                .hover(|s| s.bg(p.hover))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().flex_1().min_w_0().text_sm().truncate().child(crate::rtl::display_text(&d.text)))
                        .child(div().flex_shrink_0().text_xs().text_color(if reached { p.accent } else { p.text_secondary }).child(format!("{done} / {}", d.count)))
                        .when(reached, |r| r.child(Icon::new(L::CircleCheck).size(px(14.)).text_color(p.accent)))
                        .child(
                            widgets::icon_button(("azkar-plus", i), L::Plus, t!("Add one"), p)
                                .when(reached, |b| b.opacity(0.45))
                                .on_click(cx.listener(move |v, _, _, cx| v.bump_dhikr(&plus_id, cx))),
                        )
                        .child(
                            widgets::icon_button(("azkar-reset", i), L::RotateCcw, t!("Reset"), p)
                                .on_click(cx.listener(move |v, _, _, cx| v.reset_dhikr(&reset_id, cx))),
                        )
                        .when(own, |r| {
                            r.child(
                                widgets::icon_button(("azkar-edit", i), L::Pencil, t!("Edit"), p)
                                    .on_click(cx.listener(move |v, _, window, cx| v.edit_dhikr(edit_id.clone(), window, cx))),
                            )
                            .child(
                                widgets::icon_button(("azkar-delete", i), L::X, t!("Delete"), p)
                                    .on_click(cx.listener(move |v, _, window, cx| v.delete_dhikr(delete_id.clone(), window, cx))),
                            )
                        }),
                )
                .child(progress(done, d.count, p)),
        );
    }
    let end = (kind == Kind::Dhikr).then(|| {
        widgets::button("azkar-reset-all", t!("Reset counters"), false, p)
            .on_click(cx.listener(|v, _, _, cx| v.reset_all_azkar(cx)))
            .into_any_element()
    });
    card("azkar-dhikrs", icon, title.to_string(), end, rows.into_any_element(), p)
}

/// A row's count against its target, as a thin bar.
fn progress(done: u32, target: u32, p: &Palette) -> impl IntoElement {
    let fraction = (done as f32 / target.max(1) as f32).clamp(0., 1.);
    div()
        .h(px(4.))
        .w_full()
        .rounded_full()
        .bg(p.divider)
        .child(div().h_full().rounded_full().bg(p.accent).w(relative(fraction)))
}

fn routines_card(store: &Store, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let mut rows = v_flex().gap_1();
    if store.routines.is_empty() {
        rows = rows.child(widgets::empty_state(t!("Nothing here yet."), p));
    }
    for (i, routine) in store.routines.iter().enumerate() {
        let id = routine.id.clone();
        rows = rows.child(
            h_flex()
                .id(("azkar-routine", i))
                .gap_2()
                .items_center()
                .p_2()
                .rounded(theme::RADIUS_SM)
                .hover(|s| s.bg(p.hover))
                .child(Icon::new(L::ListChecks).size(px(15.)).text_color(p.text_secondary))
                .child(div().flex_1().min_w_0().text_sm().truncate().child(crate::rtl::display_text(&routine.name)))
                .child(div().text_xs().text_color(p.text_secondary).child(routine.items.len().to_string()))
                .child(
                    widgets::button(("azkar-routine-start", i), t!("Start"), false, p)
                        .on_click(cx.listener(move |v, _, _, cx| v.start_routine(id.clone(), cx))),
                ),
        );
    }
    card("azkar-routines", L::ListChecks, t!("Routines").to_string(), None, rows.into_any_element(), p)
}

fn reminders_card(store: &Store, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let mut rows = v_flex().gap_1();
    if store.reminders.is_empty() {
        rows = rows.child(widgets::empty_state(t!("No reminders yet."), p));
    }
    for (i, reminder) in store.reminders.iter().enumerate() {
        let name = store.target_name(&reminder.target);
        let when = if reminder.every_minutes > 0 {
            t!("Every {n} min").replace("{n}", &reminder.every_minutes.to_string())
        } else if reminder.at.is_empty() {
            t!("No time set").to_string()
        } else {
            format!("{}: {}", t!("At"), reminder.at.join(", "))
        };
        let note = if reminder.enabled { when } else { format!("{} · {when}", t!("Off")) };
        let toggle_id = reminder.id.clone();
        let remove_id = reminder.id.clone();
        let enabled = reminder.enabled;
        rows = rows.child(
            h_flex()
                .id(("azkar-reminder", i))
                .gap_2()
                .items_center()
                .p_2()
                .rounded(theme::RADIUS_SM)
                .hover(|s| s.bg(p.hover))
                .child(Icon::new(if enabled { L::Bell } else { L::BellOff }).size(px(15.)).text_color(if enabled { p.accent } else { p.text_tertiary }))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_sm().truncate().child(crate::rtl::display_text(&name)))
                        .child(div().text_xs().text_color(p.text_secondary).truncate().child(note)),
                )
                .child(
                    widgets::icon_button(("azkar-reminder-toggle", i), if enabled { L::BellOff } else { L::Bell }, if enabled { t!("Disable") } else { t!("Enable") }, p)
                        .on_click(cx.listener(move |v, _, _, cx| v.toggle_reminder(&toggle_id, cx))),
                )
                .child(
                    widgets::icon_button(("azkar-reminder-remove", i), L::X, t!("Remove"), p)
                        .on_click(cx.listener(move |v, _, _, cx| v.remove_reminder(&remove_id, cx))),
                ),
        );
    }
    let end = widgets::button("azkar-reminder-add", t!("Add reminder"), false, p)
        .on_click(cx.listener(|v, _, window, cx| v.add_reminder(window, cx)))
        .into_any_element();
    card("azkar-reminders", L::Bell, t!("Reminders").to_string(), Some(end), rows.into_any_element(), p)
}

/// Whether `text` holds every word of `query` (any case); nothing typed matches all.
fn matches(text: &str, query: &str) -> bool {
    let words: Vec<String> = query.split_whitespace().map(rf_core::entry::fold_case).collect();
    if words.is_empty() {
        return true;
    }
    let hay = rf_core::entry::fold_case(text);
    words.iter().all(|w| hay.contains(w.as_str()))
}

impl ServicesView {
    pub(super) fn refresh_azkar(&mut self) {
        self.azkar_store = self.azkar.store();
    }

    pub(super) fn bump_dhikr(&mut self, id: &str, cx: &mut Context<Self>) {
        self.azkar.bump(id);
        self.refresh_azkar();
        cx.notify();
    }

    pub(super) fn reset_dhikr(&mut self, id: &str, cx: &mut Context<Self>) {
        self.azkar.reset(id);
        self.refresh_azkar();
        cx.notify();
    }

    pub(super) fn reset_all_azkar(&mut self, cx: &mut Context<Self>) {
        self.azkar.reset_all();
        self.refresh_azkar();
        cx.notify();
    }

    /// Counts the item the running routine is on, and moves to the next one when it reached its
    /// target (the "Next when done" setting).
    pub(super) fn bump_current(&mut self, cx: &mut Context<Self>) {
        let Some((id, index)) = self.current.clone() else { return };
        let Some(item) = self.azkar_store.routine(&id).and_then(|r| r.items.get(index)).cloned() else { return };
        let n = self.azkar.bump(&item);
        let target = self.azkar_store.dhikr(&item).map(|d| d.count).unwrap_or(0);
        let next = self.azkar_store.settings.next_when_done;
        self.refresh_azkar();
        // Exactly at the target: one more count (past it) must not jump again.
        if next && target > 0 && n == target {
            self.next_routine(cx);
        }
        cx.notify();
    }

    pub(super) fn start_routine(&mut self, id: String, cx: &mut Context<Self>) {
        if self.azkar_store.routine(&id).is_some_and(|r| !r.items.is_empty()) {
            self.current = Some((id, 0));
        }
        cx.notify();
    }

    /// The next item of the routine (the routine stops after its last one).
    pub(super) fn next_routine(&mut self, cx: &mut Context<Self>) {
        let Some((id, index)) = self.current.clone() else { return };
        let len = self.azkar_store.routine(&id).map(|r| r.items.len()).unwrap_or(0);
        self.current = (index + 1 < len).then(|| (id, index + 1));
        cx.notify();
    }

    pub(super) fn stop_routine(&mut self, cx: &mut Context<Self>) {
        self.current = None;
        cx.notify();
    }

    pub(super) fn toggle_reminder(&mut self, id: &str, cx: &mut Context<Self>) {
        self.azkar.update(|store| {
            if let Some(r) = store.reminders.iter_mut().find(|r| r.id == id) {
                r.enabled = !r.enabled;
            }
        });
        self.refresh_azkar();
        cx.notify();
    }

    pub(super) fn remove_reminder(&mut self, id: &str, cx: &mut Context<Self>) {
        self.azkar.update(|store| store.remove_reminder(id));
        self.refresh_azkar();
        cx.notify();
    }

    /// Keeps a reminder made by the prompts (its target, minutes and times).
    pub(super) fn add_reminder_for(&mut self, target: String, minutes: u32, at: Vec<String>, cx: &mut Context<Self>) {
        self.azkar.update(|store| {
            let id = store.add_reminder(target);
            if let Some(r) = store.reminders.iter_mut().find(|r| r.id == id) {
                r.every_minutes = minutes;
                r.at = at;
            }
        });
        self.refresh_azkar();
        self.notice = Some(t!("Reminder added").to_string());
        cx.notify();
    }

    /// The Azkar settings dialog (the app's own prompt, with our form in it).
    pub(super) fn open_azkar_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        log::info!("services: opening the Azkar settings");
        let settings = self.azkar_store.settings.clone();
        let slot = Rc::new(RefCell::new(None));
        let body = azkar_forms::body(settings, slot.clone());
        let runtime = self.azkar.clone();
        let me = cx.entity().downgrade();
        let save = Button::new(t!("Save"), PromptKind::Primary, move |_, _, cx| {
            let Some(form) = slot.borrow().clone() else { return Ok(()) };
            let settings = form.read(cx).values();
            runtime.save_settings(settings);
            super::azkar_island::apply(cx);
            let _ = me.update(cx, |v, cx| {
                v.azkar_store = v.azkar.store();
                v.notice = Some(t!("Settings saved").to_string());
                v.error = None;
                cx.notify();
            });
            Ok(())
        });
        prompt::show_form(t!("Azkar settings"), None, body, vec![save, Button::cancel()], window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn the_search_keeps_the_rows_that_hold_every_word() {
        assert!(matches("Subhan Allah", ""), "nothing typed: all");
        assert!(matches("Subhan Allah", "subhan"));
        assert!(matches("Subhan Allah", "SUB all"), "any case, every word");
        assert!(!matches("Subhan Allah", "akbar"));
    }
}
