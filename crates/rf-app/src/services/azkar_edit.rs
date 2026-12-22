//! The Azkar page's dialogs and file moves: a new dhikr or tasbih, changing or
//! deleting one of the user's own items, exporting and importing them as JSON,
//! and the reminder's target / minutes / times dialogs.
//!
//! The engine holds the data (and its tests); this is only what asks the user
//! and hands the answer to `azkar_runtime`.

use gpui_kit::*;
use rf_azkar::{Kind, Store};

use crate::prompt::{self, Button, Kind as PromptKind};
use crate::t;

use super::view::ServicesView;

impl ServicesView {
    /// "New dhikr" / "New tasbih": the text first, then its count.
    pub(super) fn new_dhikr(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let title = if kind == Kind::Dhikr { t!("New dhikr") } else { t!("New tasbih") };
        prompt::show(
            title,
            Some(t!("Its text.").to_string()),
            Some((String::new(), t!("Text").to_string())),
            vec![
                Button::new(t!("Next"), PromptKind::Primary, move |text, window, cx| {
                    let text = text.unwrap_or_default().trim().to_string();
                    if text.is_empty() {
                        return Err(t!("A text is needed").to_string());
                    }
                    // After this dialog is closed: a prompt opened inside its button would be the one its press closes.
                    let me = me.clone();
                    window.defer(cx, move |window, cx| ask_item_count(me, kind, text, None, 1, window, cx));
                    Ok(())
                }),
                Button::cancel(),
            ],
            window,
            cx,
        );
    }

    /// The pencil of one of the user's items: its text, then its count.
    pub(super) fn edit_dhikr(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.azkar_store.dhikr(&id).cloned() else { return };
        // A builtin comes with the app: it stays as it is.
        if d.builtin {
            return;
        }
        let me = cx.entity().downgrade();
        let (text, kind, count) = (d.text, d.kind, d.count);
        prompt::show(
            t!("Edit"),
            Some(t!("Its text.").to_string()),
            Some((text, t!("Text").to_string())),
            vec![
                Button::new(t!("Next"), PromptKind::Primary, move |text, window, cx| {
                    let text = text.unwrap_or_default().trim().to_string();
                    if text.is_empty() {
                        return Err(t!("A text is needed").to_string());
                    }
                    // After this dialog is closed (see new_dhikr).
                    let (me, id) = (me.clone(), id.clone());
                    window.defer(cx, move |window, cx| ask_item_count(me, kind, text, Some(id), count, window, cx));
                    Ok(())
                }),
                Button::cancel(),
            ],
            window,
            cx,
        );
    }

    /// The X of one of the user's items, after a question.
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

    /// Keeps a new or changed item (the second dialog's answer).
    fn save_item(&mut self, edit: Option<String>, kind: Kind, text: String, count: u32, cx: &mut Context<Self>) {
        match edit {
            Some(id) => {
                self.azkar.update(|store| {
                    store.update_dhikr(&id, text, count);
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
                    // After this dialog is closed: a prompt opened inside its button would be the one its press closes.
                    let me = me.clone();
                    window.defer(cx, move |window, cx| ask_reminder_minutes(me, target, name, window, cx));
                    Ok(())
                }),
                Button::cancel(),
            ],
            window,
            cx,
        );
    }
}

/// The count of a new item (`edit` is the id when it changes one, `count` what it has now).
fn ask_item_count(me: WeakEntity<ServicesView>, kind: Kind, text: String, edit: Option<String>, count: u32, window: &mut Window, cx: &mut App) {
    prompt::show(
        t!("How many times?"),
        Some(t!("It stops at this count unless the settings allow past it.").to_string()),
        Some((count.to_string(), "33".to_string())),
        vec![
            Button::new(t!("Save"), PromptKind::Primary, move |count, _, cx| {
                let count: u32 = count.unwrap_or_default().trim().parse().map_err(|_| t!("A number is needed").to_string())?;
                if count == 0 {
                    return Err(t!("A count of at least one is needed").to_string());
                }
                let _ = me.update(cx, |v, cx| v.save_item(edit.clone(), kind, text.clone(), count, cx));
                Ok(())
            }),
            Button::cancel(),
        ],
        window,
        cx,
    );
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
                // After this dialog is closed (see add_reminder).
                let me = me2.clone();
                let (target, name) = (target.clone(), name.clone());
                window.defer(cx, move |window, cx| ask_reminder_times(me, target, name, minutes, window, cx));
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
