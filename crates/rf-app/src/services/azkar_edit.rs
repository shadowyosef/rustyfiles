//! The Azkar page's dialogs and file moves: a new dhikr or tasbih, changing or
//! deleting one of the user's own items, adding or changing a reminder, and
//! exporting / importing the items as JSON.
//!
//! Every dialog is ONE screen: a form view through `prompt::show_form` (as
//! `system_forms` does), made inside the dialog's own window - an `InputState`
//! made in the page's window hangs the dialog - and handed to its Save button
//! through `Rc<RefCell<Option<Entity<...>>>>`. Save validates and returns
//! `Err(message)`, so the dialog stays open with the reason under the form.
//!
//! The engine holds the data (and its tests); this is only what asks the user
//! and hands the answer to `azkar_runtime`.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::input::InputState;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rf_azkar::{Kind, Reminder};

use crate::prompt::{self, Body, Button, Kind as PromptKind};
use crate::t;
use crate::theme::{self, Palette};

use super::view::ServicesView;
use super::widgets;

impl ServicesView {
    /// "New dhikr" / "New tasbih": the text, the count and the kind, on one screen.
    pub(super) fn new_dhikr(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        self.item_form(None, kind, String::new(), 1, window, cx);
    }

    /// The pencil of one of the user's items: its text, its count and its kind, filled in.
    pub(super) fn edit_dhikr(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.azkar_store.dhikr(&id).cloned() else { return };
        // A builtin comes with the app: it stays as it is.
        if d.builtin {
            return;
        }
        self.item_form(Some(id), d.kind, d.text, d.count, window, cx);
    }

    fn item_form(&mut self, edit: Option<String>, kind: Kind, text: String, count: u32, window: &mut Window, cx: &mut Context<Self>) {
        let title = match (&edit, kind) {
            (Some(_), _) => t!("Edit"),
            (None, Kind::Dhikr) => t!("New dhikr"),
            (None, Kind::Tasbih) => t!("New tasbih"),
        };
        let slot: Rc<RefCell<Option<Entity<ItemForm>>>> = Rc::new(RefCell::new(None));
        let body = item_body(kind, text, count, slot.clone());
        let me = cx.entity().downgrade();
        let save = Button::new(t!("Save"), PromptKind::Primary, move |_, _, cx| {
            let Some(form) = slot.borrow().clone() else { return Ok(()) };
            let (kind, text, count) = form.read(cx).values(cx)?;
            let edit = edit.clone();
            let _ = me.update(cx, |v, cx| v.save_item(edit, kind, text, count, cx));
            Ok(())
        });
        prompt::show_form(title, None, body, vec![save, Button::cancel()], window, cx);
    }

    /// Keeps a new or changed item (the form's answer).
    fn save_item(&mut self, edit: Option<String>, kind: Kind, text: String, count: u32, cx: &mut Context<Self>) {
        match edit {
            Some(id) => {
                self.azkar.update(|store| {
                    store.update_dhikr(&id, text, count, kind);
                });
                self.notice = Some(t!("Dhikr changed").to_string());
            }
            None => {
                self.azkar.update(|store| {
                    store.add_dhikr(text, count, kind);
                });
                self.notice = Some(t!("Dhikr added").to_string());
            }
        }
        self.refresh_azkar();
        cx.notify();
    }

    /// The X of one of the user's items, after a question (one prompt is one screen already).
    pub(super) fn delete_dhikr(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.azkar_store.dhikr(&id).cloned() else { return };
        if d.builtin {
            return;
        }
        let me = cx.entity().downgrade();
        let name: String = d.text.chars().take(40).collect();
        prompt::show(
            format!("{}: {name}", t!("Delete")),
            Some(t!("It is removed with its reminders and from the routines.").to_string()),
            None,
            vec![
                Button::new(t!("Delete"), PromptKind::Danger, move |_, _, cx| {
                    let _ = me.update(cx, |v, cx| {
                        v.azkar.update(|store| {
                            store.remove_dhikr(&id);
                        });
                        v.refresh_azkar();
                        v.notice = Some(t!("Dhikr removed").to_string());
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

    /// "Export": the user's items (not the builtins, they come with the app) to a JSON file.
    pub(super) fn export_dhikrs(&mut self, cx: &mut Context<Self>) {
        let text = self.azkar_store.export_dhikrs();
        let (tx, rx) = futures::channel::oneshot::channel::<Option<std::path::PathBuf>>();
        rf_win::sta::run(move |owner| {
            let pick = rf_win::dialogs::Pick::Save { filters: &[("Azkar", "*.json")], default_name: "azkar-items.json" };
            let _ = tx.send(rf_win::dialogs::pick(owner, t!("Export the items"), pick));
        });
        cx.spawn(async move |this, cx| {
            let Ok(Some(path)) = rx.await else { return };
            let shown = path.display().to_string();
            let written = cx.background_executor().spawn(async move { std::fs::write(&path, text.as_bytes()) }).await;
            let _ = this.update(cx, |v, cx| {
                match written {
                    Ok(()) => v.notice = Some(format!("{} {shown}", t!("Exported to"))),
                    Err(e) => v.error = Some(format!("{}: {e}", t!("Export failed"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// "Import": adds the items of an exported JSON file (read on a background thread).
    pub(super) fn import_dhikrs(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = futures::channel::oneshot::channel::<Option<std::path::PathBuf>>();
        rf_win::sta::run(move |owner| {
            let pick = rf_win::dialogs::Pick::File { filters: &[("Azkar", "*.json")] };
            let _ = tx.send(rf_win::dialogs::pick(owner, t!("Import the items"), pick));
        });
        cx.spawn(async move |this, cx| {
            let Ok(Some(path)) = rx.await else { return };
            let text = cx.background_executor().spawn(async move { std::fs::read_to_string(&path) }).await;
            let _ = this.update(cx, |v, cx| {
                match text {
                    Ok(text) => {
                        let mut result = Ok(0);
                        v.azkar.update(|store| result = store.import_dhikrs(&text));
                        v.refresh_azkar();
                        match result {
                            Ok(n) => v.notice = Some(format!("{} ({n})", t!("Imported"))),
                            Err(e) => v.error = Some(format!("{}: {e}", t!("Import failed"))),
                        }
                    }
                    Err(e) => v.error = Some(format!("{}: {e}", t!("Import failed"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// "Add reminder": the target, the minutes, the times, the timer and the switch, on one screen.
    pub(super) fn add_reminder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reminder_form(None, window, cx);
    }

    /// The pencil of a reminder: the same form, filled in.
    pub(super) fn edit_reminder(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.reminder_form(Some(id), window, cx);
    }

    fn reminder_form(&mut self, edit: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let current = edit.as_ref().and_then(|id| self.azkar_store.reminders.iter().find(|r| &r.id == id).cloned());
        let targets: Vec<(String, String)> = self
            .azkar_store
            .dhikrs
            .iter()
            .map(|d| (d.id.clone(), d.text.clone()))
            .chain(self.azkar_store.routines.iter().map(|r| (r.id.clone(), r.name.clone())))
            .collect();
        let title = if current.is_some() { t!("Edit reminder") } else { t!("Add reminder") };
        let slot: Rc<RefCell<Option<Entity<ReminderForm>>>> = Rc::new(RefCell::new(None));
        let body = reminder_body(current, targets, slot.clone());
        let me = cx.entity().downgrade();
        let save = Button::new(t!("Save"), PromptKind::Primary, move |_, _, cx| {
            let Some(form) = slot.borrow().clone() else { return Ok(()) };
            let (target, minutes, at, timer, enabled) = form.read(cx).values(cx)?;
            let edit = edit.clone();
            let _ = me.update(cx, |v, cx| v.save_reminder(edit, target, minutes, at, timer, enabled, cx));
            Ok(())
        });
        prompt::show_form(title, None, body, vec![save, Button::cancel()], window, cx);
    }

    /// Keeps a new or changed reminder (the form's answer).
    fn save_reminder(&mut self, edit: Option<String>, target: String, minutes: u32, at: Vec<String>, timer: u32, enabled: bool, cx: &mut Context<Self>) {
        self.azkar.update(|store| match edit {
            Some(id) => {
                if let Some(r) = store.reminders.iter_mut().find(|r| r.id == id) {
                    r.target = target;
                    r.every_minutes = minutes;
                    r.at = at;
                    r.timer_minutes = timer;
                    r.enabled = enabled;
                }
            }
            None => {
                let id = store.add_reminder(target);
                if let Some(r) = store.reminders.iter_mut().find(|r| r.id == id) {
                    r.every_minutes = minutes;
                    r.at = at;
                    r.timer_minutes = timer;
                    r.enabled = enabled;
                }
            }
        });
        self.refresh_azkar();
        self.notice = Some(t!("Reminder saved").to_string());
        cx.notify();
    }
}

// ---------------------------------------------------------------- the item form

/// The one-screen form of a new or changed dhikr / tasbih.
pub struct ItemForm {
    text: Entity<InputState>,
    count: Entity<InputState>,
    kind: Kind,
}

impl ItemForm {
    fn new(kind: Kind, text: &str, count: u32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let value = |window: &mut Window, cx: &mut Context<Self>, initial: &str, placeholder: &'static str| {
            let initial = initial.to_string();
            cx.new(|cx| {
                let mut s = InputState::new(window, cx).placeholder(placeholder);
                s.set_value(initial, window, cx);
                s
            })
        };
        Self {
            text: value(window, cx, text, t!("Text")),
            count: value(window, cx, &count.to_string(), "33"),
            kind,
        }
    }

    /// What the fields hold, or why they cannot be saved.
    fn values(&self, cx: &App) -> Result<(Kind, String, u32), String> {
        let text = self.text.read(cx).value().trim().to_string();
        if text.is_empty() {
            return Err(t!("A text is needed").to_string());
        }
        let count: u32 = self.count.read(cx).value().trim().parse().map_err(|_| t!("A number is needed").to_string())?;
        if count < 1 {
            return Err(t!("A count of at least one is needed").to_string());
        }
        Ok((self.kind, text, count))
    }

    fn has_keys(&self, window: &Window, cx: &App) -> bool {
        [&self.text, &self.count].iter().any(|i| i.read(cx).focus_handle(cx).is_focused(window))
    }

    fn enter(&mut self, first: bool, window: &mut Window, cx: &mut App) {
        let target = if first { &self.text } else { &self.count };
        let handle = target.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }
}

impl Render for ItemForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let border = |focused: bool| if focused { p.accent } else { p.border };
        let focused = |i: &Entity<InputState>, cx: &App| i.read(cx).focus_handle(cx).is_focused(window);
        v_flex()
            .gap_3()
            .child(field(t!("Text"), prompt::text_box(&self.text, false, None, border(focused(&self.text, cx)), &p), &p))
            .child(field(t!("Count"), prompt::text_box(&self.count, false, None, border(focused(&self.count, cx)), &p), &p))
            .child(field(
                t!("Kind"),
                h_flex()
                    .gap_2()
                    .child(kind_chip("azkar-kind-dhikr", t!("Dhikr"), self.kind == Kind::Dhikr, &p).on_click(cx.listener(|f, _, _, cx| {
                        f.kind = Kind::Dhikr;
                        cx.notify();
                    })))
                    .child(kind_chip("azkar-kind-tasbih", t!("Tasbih"), self.kind == Kind::Tasbih, &p).on_click(cx.listener(|f, _, _, cx| {
                        f.kind = Kind::Tasbih;
                        cx.notify();
                    }))),
                &p,
            ))
    }
}

/// The [`Body`] `prompt::show_form` takes for an item: the form is made inside the
/// dialog's own window and handed back through `slot`.
fn item_body(kind: Kind, text: String, count: u32, slot: Rc<RefCell<Option<Entity<ItemForm>>>>) -> prompt::MakeBody {
    Box::new(move |_submit, window, cx| {
        let form = cx.new(|cx| ItemForm::new(kind, &text, count, window, cx));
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

// ---------------------------------------------------------------- the reminder form

/// The one-screen form of a new or changed reminder: its target picked from the
/// list, the minutes, the times, the timer and the switch.
pub struct ReminderForm {
    targets: Vec<(String, String)>,
    selected: Option<String>,
    every: Entity<InputState>,
    times: Entity<InputState>,
    timer: Entity<InputState>,
    enabled: bool,
}

impl ReminderForm {
    fn new(current: Option<Reminder>, targets: Vec<(String, String)>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let value = |window: &mut Window, cx: &mut Context<Self>, initial: String| {
            cx.new(|cx| {
                let mut s = InputState::new(window, cx);
                s.set_value(initial, window, cx);
                s
            })
        };
        let (every, times, timer, enabled) = match &current {
            Some(r) => (r.every_minutes, r.at.join(", "), r.timer_minutes, r.enabled),
            None => (30, String::new(), 0, true),
        };
        Self {
            selected: current.map(|r| r.target),
            targets,
            every: value(window, cx, every.to_string()),
            times: value(window, cx, times),
            timer: value(window, cx, timer.to_string()),
            enabled,
        }
    }

    /// What the fields hold, or why they cannot be saved.
    fn values(&self, cx: &App) -> Result<(String, u32, Vec<String>, u32, bool), String> {
        let Some(target) = self.selected.clone() else { return Err(t!("A target is needed").to_string()) };
        let minutes = number(&self.every.read(cx).value())?;
        let at = parse_times(&self.times.read(cx).value())?;
        let timer = number(&self.timer.read(cx).value())?;
        Ok((target, minutes, at, timer, self.enabled))
    }

    fn has_keys(&self, window: &Window, cx: &App) -> bool {
        [&self.every, &self.times, &self.timer].iter().any(|i| i.read(cx).focus_handle(cx).is_focused(window))
    }

    fn enter(&mut self, first: bool, window: &mut Window, cx: &mut App) {
        let target = if first { &self.every } else { &self.timer };
        let handle = target.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }
}

impl Render for ReminderForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let border = |focused: bool| if focused { p.accent } else { p.border };
        let focused = |i: &Entity<InputState>, cx: &App| i.read(cx).focus_handle(cx).is_focused(window);
        let boxed = |i: &Entity<InputState>, cx: &App, p: &Palette| prompt::text_box(i, false, None, border(focused(i, cx)), p);
        v_flex()
            .gap_3()
            .child(field(t!("Target"), target_list(&self.targets, self.selected.as_deref(), &p, cx), &p))
            .child(field(t!("Every (minutes, 0 = only at the times)"), boxed(&self.every, cx, &p), &p))
            .child(field(t!("Times (for example 08:00, 20:00; empty = none)"), boxed(&self.times, cx, &p), &p))
            .child(field(t!("Timer (minutes, 0 = none)"), boxed(&self.timer, cx, &p), &p))
            .child(
                widgets::switch_row("azkar-reminder-enabled", self.enabled, t!("Enabled").to_string(), &p).on_click(cx.listener(|f, _, _, cx| {
                    f.enabled = !f.enabled;
                    cx.notify();
                })),
            )
    }
}

/// The dhikrs and routines to remind of, one marked; the list scrolls when long.
fn target_list(targets: &[(String, String)], selected: Option<&str>, p: &Palette, cx: &mut Context<ReminderForm>) -> AnyElement {
    let mut list = v_flex()
        .id("azkar-reminder-targets")
        .max_h(px(180.))
        .overflow_y_scroll()
        .rounded(theme::RADIUS_SM)
        .border_1()
        .border_color(p.border)
        .bg(p.content_bg)
        .p_1()
        .gap_1();
    if targets.is_empty() {
        list = list.child(div().p_2().text_sm().text_color(p.text_secondary).child(t!("Nothing here yet.")));
    }
    for (i, (id, name)) in targets.iter().enumerate() {
        let on = selected == Some(id.as_str());
        let id = id.clone();
        list = list.child(
            h_flex()
                .id(("azkar-target", i))
                .h(px(30.))
                .px_2()
                .gap_2()
                .items_center()
                .flex_shrink_0()
                .rounded(px(4.))
                .when(on, |r| r.bg(p.accent.opacity(0.12)))
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .child(mark(on, p))
                .child(div().flex_1().min_w_0().text_sm().truncate().child(crate::rtl::display_text(name)))
                .on_click(cx.listener(move |f, _, _, cx| {
                    f.selected = Some(id.clone());
                    cx.notify();
                })),
        );
    }
    list.into_any_element()
}

/// The [`Body`] `prompt::show_form` takes for a reminder (see [`item_body`]).
fn reminder_body(current: Option<Reminder>, targets: Vec<(String, String)>, slot: Rc<RefCell<Option<Entity<ReminderForm>>>>) -> prompt::MakeBody {
    Box::new(move |_submit, window, cx| {
        let form = cx.new(|cx| ReminderForm::new(current.clone(), targets.clone(), window, cx));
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

// ---------------------------------------------------------------- small pieces

fn field(label: impl Into<SharedString>, control: impl IntoElement, p: &Palette) -> impl IntoElement {
    v_flex().gap_1().child(div().text_xs().text_color(p.text_secondary).child(label.into())).child(control)
}

/// A chip with a mark and its name, for the kind row.
fn kind_chip(id: &'static str, label: &'static str, on: bool, p: &Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h(px(30.))
        .px_3()
        .gap_2()
        .items_center()
        .rounded(theme::RADIUS_SM)
        .cursor_pointer()
        .border_1()
        .border_color(if on { p.accent } else { p.border })
        .when(on, |d| d.bg(p.accent.opacity(0.12)))
        .hover(|s| s.bg(p.hover))
        .child(mark(on, p))
        .child(div().text_sm().child(label))
}

/// The check mark of a selected row.
fn mark(on: bool, p: &Palette) -> Div {
    let d = div().size(px(16.)).flex_shrink_0().rounded(px(4.)).border_1().border_color(if on { p.accent } else { p.border });
    if on {
        d.bg(p.accent)
            .flex()
            .items_center()
            .justify_center()
            .child(Icon::new(gpui_kit::assets::IconName::Check).size(px(12.)).text_color(p.accent_text))
    } else {
        d
    }
}

/// A number box: empty is `0` (the minutes of a reminder are optional).
fn number(text: &str) -> Result<u32, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(0);
    }
    text.parse().map_err(|_| t!("A number is needed").to_string())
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

#[cfg(test)]
mod tests {
    use super::{number, parse_times};

    #[test]
    fn times_are_read_and_written_strictly() {
        assert_eq!(parse_times("08:00, 20:00").unwrap(), vec!["08:00".to_string(), "20:00".to_string()]);
        assert_eq!(parse_times(" 8:5 ").unwrap(), vec!["08:05".to_string()]);
        assert!(parse_times("").unwrap().is_empty());
        assert!(parse_times("noon").is_err());
        assert!(parse_times("08:00, 25:00").is_err());
    }

    #[test]
    fn an_empty_number_box_is_zero_and_words_are_refused() {
        assert_eq!(number(""), Ok(0));
        assert_eq!(number(" 30 "), Ok(30));
        assert!(number("thirty").is_err());
    }
}
