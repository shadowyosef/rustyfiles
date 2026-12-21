//! The Azkar service page: the adhkar and the tasbih with their counters,
//! the routines that go through a list of them, and the reminders. The data
//! lives in `azkar_runtime` on top of the `rf_azkar` engine.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rf_azkar::{Dhikr, Kind, Store};

use crate::prompt::{self, Button, Kind as PromptKind};
use crate::t;
use crate::theme::{self, Palette};

use super::view::ServicesView;
use super::{azkar_forms, widgets};

pub fn render(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let store = view.azkar_store.clone();
    let mut col = v_flex().id("svc-azkar").flex_1().min_h_0().overflow_y_scroll().px_5().py_4().gap_3();
    col = col.child(header(p, cx));
    if let Some(card) = routine_card(view, &store, p, cx) {
        col = col.child(card);
    }
    col = col.child(dhikr_card(Kind::Dhikr, &store, p, cx));
    col = col.child(dhikr_card(Kind::Tasbih, &store, p, cx));
    col = col.child(routines_card(&store, p, cx));
    col = col.child(reminders_card(&store, p, cx));
    col.into_any_element()
}

fn header(p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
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
        .child(
            widgets::button("azkar-settings", t!("Settings"), false, p)
                .on_click(cx.listener(|v, _, window, cx| v.open_azkar_settings(window, cx))),
        )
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

/// One kind of item (adhkar or tasbih): a row each, with its count, a "+" and a reset.
fn dhikr_card(kind: Kind, store: &Store, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let (title, icon) = match kind {
        Kind::Dhikr => (t!("Adhkar"), L::Sparkles),
        Kind::Tasbih => (t!("Tasbih"), L::Repeat),
    };
    let mut rows = v_flex().gap_1();
    let items: Vec<&Dhikr> = store.dhikrs.iter().filter(|d| d.kind == kind).collect();
    if items.is_empty() {
        rows = rows.child(widgets::empty_state(t!("Nothing here yet."), p));
    }
    for (i, d) in items.into_iter().enumerate() {
        let done = store.counters.of(&d.id);
        let reached = done >= d.count;
        let plus_id = d.id.clone();
        let reset_id = d.id.clone();
        rows = rows.child(
            h_flex()
                .id(("azkar-item", i))
                .gap_2()
                .items_center()
                .p_2()
                .rounded(theme::RADIUS_SM)
                .when(reached, |r| r.bg(p.accent.opacity(0.12)))
                .hover(|s| s.bg(p.hover))
                .child(div().flex_1().min_w_0().text_sm().truncate().child(crate::rtl::display_text(&d.text)))
                .child(div().flex_shrink_0().text_xs().text_color(if reached { p.accent } else { p.text_secondary }).child(format!("{done} / {}", d.count)))
                .when(reached, |r| r.child(Icon::new(L::CircleCheck).size(px(14.)).text_color(p.accent)))
                .child(
                    widgets::icon_button(("azkar-plus", i), L::Plus, t!("Add one"), p)
                        .on_click(cx.listener(move |v, _, _, cx| v.bump_dhikr(&plus_id, cx))),
                )
                .child(
                    widgets::icon_button(("azkar-reset", i), L::RotateCcw, t!("Reset"), p)
                        .on_click(cx.listener(move |v, _, _, cx| v.reset_dhikr(&reset_id, cx))),
                ),
        );
    }
    let end = (kind == Kind::Dhikr).then(|| {
        widgets::button("azkar-reset-all", t!("Reset counters"), false, p)
            .on_click(cx.listener(|v, _, _, cx| v.reset_all_azkar(cx)))
            .into_any_element()
    });
    card("azkar-dhikrs", icon, title.to_string(), end, rows.into_any_element(), p)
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

/// The id of the first dhikr or routine whose name holds `text`.
fn find_target(store: &Store, text: &str) -> Option<String> {
    let q = text.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    store
        .dhikrs
        .iter()
        .map(|d| (&d.id, &d.text))
        .chain(store.routines.iter().map(|r| (&r.id, &r.name)))
        .find(|(_, name)| name.to_lowercase().contains(&q))
        .map(|(id, _)| id.clone())
}

/// "08:00, 20:00" as the reminder's times ("HH:MM"), or why not.
fn parse_times(text: &str) -> Result<Vec<String>, String> {
    text.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            rf_azkar::minutes_of(s)
                .map(|m| format!("{:02}:{:02}", m / 60, m % 60))
                .ok_or_else(|| format!("{}: {s}", t!("Times are HH:MM, comma between")))
        })
        .collect()
}

impl ServicesView {
    fn refresh_azkar(&mut self) {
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

    /// Counts the item the running routine is on.
    pub(super) fn bump_current(&mut self, cx: &mut Context<Self>) {
        let Some((id, index)) = self.current.clone() else { return };
        let Some(item) = self.azkar_store.routine(&id).and_then(|r| r.items.get(index)).cloned() else { return };
        self.azkar.bump(&item);
        self.refresh_azkar();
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

    /// The reminder dialogs: the target's name, then its minutes and its times.
    pub(super) fn add_reminder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        prompt::show(
            t!("Add reminder"),
            Some(t!("The dhikr or routine to remind you of (its name or part of it).").to_string()),
            Some((String::new(), t!("Name").to_string())),
            vec![
                Button::new(t!("Next"), PromptKind::Primary, move |text, window, cx| {
                    let text = text.unwrap_or_default();
                    let found = me.update(cx, |v, _| {
                        let store = &v.azkar_store;
                        find_target(store, &text).map(|id| {
                            let name = store.target_name(&id);
                            (id, name)
                        })
                    }).ok().flatten();
                    let Some((target, name)) = found else {
                        return Err(t!("No dhikr or routine has that name").to_string());
                    };
                    ask_reminder_minutes(me.clone(), target, name, window, cx);
                    Ok(())
                }),
                Button::cancel(),
            ],
            window,
            cx,
        );
    }

    /// The Azkar settings dialog (the app's own prompt, with our form in it).
    pub(super) fn open_azkar_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

/// The minutes and the times of a new reminder (the second and third dialogs).
fn ask_reminder_minutes(me: WeakEntity<ServicesView>, target: String, name: String, window: &mut Window, cx: &mut App) {
    let me2 = me.clone();
    prompt::show(
        format!("{}: {name}", t!("Reminder")),
        Some(t!("Every how many minutes? (0 = only at the times)").to_string()),
        Some(("30".to_string(), "30".to_string())),
        vec![
            Button::new(t!("Next"), PromptKind::Primary, move |text, window, cx| {
                let minutes: u32 = text
                    .unwrap_or_default()
                    .trim()
                    .parse()
                    .map_err(|_| t!("A number of minutes is needed").to_string())?;
                ask_reminder_times(me2.clone(), target.clone(), name.clone(), minutes, window, cx);
                Ok(())
            }),
            Button::cancel(),
        ],
        window,
        cx,
    );
}

fn ask_reminder_times(me: WeakEntity<ServicesView>, target: String, name: String, minutes: u32, window: &mut Window, cx: &mut App) {
    prompt::show(
        format!("{}: {name}", t!("Reminder")),
        Some(t!("Times (for example 08:00, 20:00; empty = none)").to_string()),
        Some((String::new(), "08:00, 20:00".to_string())),
        vec![
            Button::new(t!("Save"), PromptKind::Primary, move |text, _, cx| {
                let at = parse_times(&text.unwrap_or_default())?;
                let target = target.clone();
                let _ = me.update(cx, |v, cx| v.add_reminder_for(target, minutes, at, cx));
                Ok(())
            }),
            Button::cancel(),
        ],
        window,
        cx,
    );
}

#[cfg(test)]
mod tests {
    use rf_azkar::{Kind, Store};

    use super::{find_target, parse_times};

    #[test]
    fn times_are_read_and_written_strictly() {
        assert_eq!(parse_times("08:00, 20:00").unwrap(), vec!["08:00".to_string(), "20:00".to_string()]);
        assert_eq!(parse_times(" 8:5 ").unwrap(), vec!["08:05".to_string()]);
        assert!(parse_times("").unwrap().is_empty());
        assert!(parse_times("noon").is_err());
        assert!(parse_times("08:00, 25:00").is_err());
    }

    #[test]
    fn the_target_is_found_by_part_of_its_name() {
        let mut store = Store::default();
        let id = store.add_dhikr("Subhan Allah".into(), 33, Kind::Tasbih);
        assert_eq!(find_target(&store, "subhan"), Some(id));
        assert_eq!(find_target(&store, "   "), None);
    }
}
