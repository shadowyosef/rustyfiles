//! "Send to device" on the Shelf: pick a paired Device Sync device, a folder
//! on it and an optional text, then upload every Shelf file and send the text
//! as clipboard, all on the background executor.
//!
//! The Shelf holds file paths only (rf-core's `Shelf`), so its items are
//! files; the text comes from the prompt's own field and goes through
//! `send_clipboard`. Every network call blocks, so nothing here runs on the
//! interface thread except drawing and the small read of the last folder.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::input::InputState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::prompt::{self, Body, Button, Kind};
use crate::services::device_sync_runtime::{self, DeviceSyncRuntime, PairedDevice};
use crate::services::widgets;
use crate::shelf_view::ShelfView;
use crate::t;
use crate::theme::Palette;

/// The file keeping the folder typed last, beside `device-sync.toml`.
const LAST_FOLDER_FILE: &str = "shelf-send-folder.txt";

/// What the Shelf panel shows of a send: it is running, and its last lines.
#[derive(Default)]
pub(crate) struct SendState {
    pub sending: bool,
    pub notice: Option<String>,
    pub errors: Vec<String>,
}

/// What the prompt chose: one paired device, a folder on it and a text.
#[derive(Clone)]
struct SendChoice {
    address: String,
    device: String,
    folder: String,
    text: String,
}

/// What became of one send: how many files went, where, and what failed.
#[derive(Default)]
struct SendOutcome {
    device: String,
    folder: String,
    sent: usize,
    text_sent: bool,
    errors: Vec<String>,
}

impl SendOutcome {
    /// Where the files went, as the notice says it: "Phone / Download".
    fn place(&self) -> String {
        if self.folder.is_empty() { self.device.clone() } else { format!("{} / {}", self.device, self.folder) }
    }

    /// The one line the Shelf keeps after the send.
    fn summary(&self) -> String {
        let place = self.place();
        if self.sent == 0 {
            // (the text may still have gone: "nothing" would be a lie then)
            let line = if self.text_sent { t!("No file was sent to {where}") } else { t!("Nothing was sent to {where}") };
            line.replace("{where}", &place)
        } else if self.sent == 1 {
            t!("One file sent to {where}").replace("{where}", &place)
        } else {
            t!("Sent {n} files to {where}").replace("{n}", &self.sent.to_string()).replace("{where}", &place)
        }
    }

    /// The notice: the summary, the text when it went, then one line per failure.
    fn lines(&self) -> Vec<String> {
        let mut lines = vec![self.summary()];
        if self.text_sent {
            lines.push(t!("Text sent as clipboard").to_string());
        }
        lines.extend(self.errors.iter().cloned());
        lines
    }
}

/// The virtual path a folder name means on a device: empty is its first
/// shared folder, a name starting with a root label is used as typed, and
/// anything else is a folder inside the first root (so "Download" works
/// without knowing the root is called "Downloads").
fn resolve_folder(folder: &str, roots: &[String]) -> String {
    let folder = folder.trim().trim_matches('/');
    let Some(first) = roots.first() else { return folder.to_string() };
    if folder.is_empty() {
        return first.clone();
    }
    let label = folder.split('/').next().unwrap_or_default();
    if roots.iter().any(|root| root == label) { folder.to_string() } else { device_sync_runtime::join_path(first, folder) }
}

/// Sends every Shelf item to one device. Blocking (sockets and disks), so the
/// caller runs it on the background executor. One failed file is a line and
/// the next file goes on.
fn send_all(runtime: &DeviceSyncRuntime, choice: &SendChoice, items: &[PathBuf]) -> SendOutcome {
    let mut outcome = SendOutcome { device: choice.device.clone(), folder: choice.folder.trim().to_string(), ..SendOutcome::default() };
    if !runtime.is_connected(&choice.address) {
        if let Err(error) = runtime.connect(&choice.address) {
            outcome.errors.push(format!("{}: {error}", t!("Could not connect to the device")));
            return outcome;
        }
    }
    let roots = match runtime.roots(&choice.address) {
        Ok(roots) => roots.into_iter().map(|root| root.label).collect::<Vec<_>>(),
        Err(error) => {
            outcome.errors.push(error);
            return outcome;
        }
    };
    if roots.is_empty() {
        outcome.errors.push(t!("This device shares no folder.").to_string());
        return outcome;
    }
    outcome.folder = resolve_folder(&choice.folder, &roots);
    let folder = outcome.folder.clone();
    for item in items {
        let name = item.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| item.display().to_string());
        if item.is_dir() {
            outcome.errors.push(format!("{name}: {}", t!("Folders cannot be sent, only files")));
            continue;
        }
        let target = device_sync_runtime::join_path(&folder, &name);
        match runtime.write_file(&choice.address, &target, item) {
            Ok(()) => outcome.sent += 1,
            Err(error) => outcome.errors.push(format!("{name}: {error}")),
        }
    }
    if !choice.text.is_empty() {
        // The runtime sends to every open device and the server's paired ones
        // (the engine's clipboard API); none taking it is a failure.
        if runtime.send_clipboard(&choice.text) == 0 {
            outcome.errors.push(t!("The clipboard text was not taken by the device").to_string());
        } else {
            outcome.text_sent = true;
        }
    }
    outcome
}

/// The prompt's controls: one row per paired device, the folder and the text.
struct ShelfSendForm {
    devices: Vec<PairedDevice>,
    connected: Vec<String>,
    selected: usize,
    folder: Entity<InputState>,
    text: Entity<InputState>,
}

impl ShelfSendForm {
    fn new(devices: Vec<PairedDevice>, connected: Vec<String>, folder: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let folder = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(folder, window, cx);
            input
        });
        let text = cx.new(|cx| InputState::new(window, cx));
        Self { devices, connected, selected: 0, folder, text }
    }

    /// Whether one of the fields has the keyboard (the dialog's keys are then its).
    fn has_keys(&self, window: &Window, cx: &App) -> bool {
        self.folder.read(cx).focus_handle(cx).is_focused(window) || self.text.read(cx).focus_handle(cx).is_focused(window)
    }

    fn enter(&mut self, first: bool, window: &mut Window, cx: &mut App) {
        let input = if first { &self.folder } else { &self.text };
        let handle = input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// What the Send button sends, or why it cannot.
    fn choice(&self, cx: &App) -> Result<SendChoice, String> {
        let device = self.devices.get(self.selected).ok_or_else(|| t!("Choose a device").to_string())?;
        Ok(SendChoice {
            address: device.address.clone(),
            device: if device.name.trim().is_empty() { device.address.clone() } else { device.name.clone() },
            folder: self.folder.read(cx).value().trim().to_string(),
            text: self.text.read(cx).value().trim().to_string(),
        })
    }
}

impl Render for ShelfSendForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let border = |focused: bool| if focused { p.accent } else { p.border };
        let folder_focused = self.folder.read(cx).focus_handle(cx).is_focused(window);
        let text_focused = self.text.read(cx).focus_handle(cx).is_focused(window);
        let mut devices = v_flex().gap_1();
        for (i, device) in self.devices.iter().enumerate() {
            let selected = i == self.selected;
            let connected = self.connected.iter().any(|address| address == &device.address);
            let name = if device.name.trim().is_empty() { device.address.clone() } else { device.name.clone() };
            let end = h_flex()
                .gap_2()
                .items_center()
                .child(div().text_xs().text_color(p.text_secondary).child(if connected { t!("Connected") } else { t!("Not connected") }))
                .child(widgets::check_mark(selected, &p))
                .into_any_element();
            devices = devices.child(
                widgets::list_row(("shelf-send-device", i), L::Monitor, name, Some(device.address.clone()), Some(end), &p)
                    .when(selected, |row| row.bg(p.selection))
                    .on_click(cx.listener(move |form, _, _, cx| {
                        form.selected = i;
                        cx.notify();
                    })),
            );
        }
        v_flex()
            .gap_3()
            .child(devices)
            .child(field(t!("Folder on the device"), prompt::text_box(&self.folder, false, None, border(folder_focused), &p), &p))
            .child(field(t!("Text to send as clipboard (optional)"), prompt::text_box(&self.text, false, None, border(text_focused), &p), &p))
    }
}

fn field(label: impl Into<SharedString>, control: impl IntoElement, p: &Palette) -> impl IntoElement {
    v_flex().gap_1().child(div().text_xs().text_color(p.text_secondary).child(label.into())).child(control)
}

/// The [`Body`] `prompt::show_form` takes: the form is made inside the
/// dialog's window (its inputs belong there) and handed back in `slot`.
fn send_form(
    devices: Vec<PairedDevice>,
    connected: Vec<String>,
    folder: String,
    slot: Rc<RefCell<Option<Entity<ShelfSendForm>>>>,
) -> crate::prompt::MakeBody {
    Box::new(move |_submit, window, cx| {
        let form = cx.new(|cx| ShelfSendForm::new(devices, connected, folder, window, cx));
        *slot.borrow_mut() = Some(form.clone());
        let keys_form = form.clone();
        let enter_form = form.clone();
        let keys: Rc<dyn Fn(&Window, &App) -> bool> = Rc::new(move |window, cx| keys_form.read(cx).has_keys(window, cx));
        let enter: Rc<dyn Fn(bool, &mut Window, &mut App)> = Rc::new(move |first, window, cx| {
            let _ = enter_form.update(cx, |form, cx| form.enter(first, window, cx));
        });
        Body { view: form.into(), has_keys: keys, enter }
    })
}

impl ShelfView {
    /// The "Send to device" button: the prompt, or a notice when no device is paired.
    pub(crate) fn open_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.send.sending {
            return;
        }
        let runtime = device_sync_runtime::runtime();
        let devices = runtime.peers();
        if devices.is_empty() {
            prompt::notice(t!("Send to device"), t!("Pair a device first in Services → Device Sync.").to_string(), window, cx);
            return;
        }
        let connected = runtime.connected();
        let slot = Rc::new(RefCell::new(None));
        let body = send_form(devices, connected, last_folder(), slot.clone());
        let me = cx.entity().downgrade();
        let send = Button::new(t!("Send"), Kind::Primary, move |_, window, cx| {
            let Some(form) = slot.borrow().clone() else { return Ok(()) };
            let choice = form.read(cx).choice(cx)?;
            let _ = me.update(cx, |view, cx| view.start_send(choice, window, cx));
            Ok(())
        });
        prompt::show_form(
            t!("Send to device"),
            Some(t!("Choose a device and a folder on it. An empty folder sends to its first shared folder.").to_string()),
            body,
            vec![send, Button::cancel()],
            window,
            cx,
        );
    }

    /// Runs the send off the interface thread and reports it when it ends.
    fn start_send(&mut self, choice: SendChoice, window: &mut Window, cx: &mut Context<Self>) {
        if self.send.sending {
            return;
        }
        let items = self.items();
        if items.is_empty() {
            return;
        }
        self.send = SendState { sending: true, notice: Some(t!("Sending to {device}…").replace("{device}", &choice.device)), errors: Vec::new() };
        cx.notify();
        let runtime = device_sync_runtime::runtime().clone();
        let work = cx.background_spawn(async move {
            save_last_folder(&choice.folder);
            send_all(&runtime, &choice, &items)
        });
        cx.spawn_in(window, async move |this, cx| {
            let outcome = work.await;
            let notice = outcome.summary();
            let errors = outcome.errors.clone();
            let lines = outcome.lines();
            let _ = this.update_in(cx, |view, window, cx| {
                view.send = SendState { sending: false, notice: Some(notice), errors };
                // Another dialog may have opened while the files went: its question is not replaced.
                if prompt::current(window, cx).is_none() {
                    prompt::notice(t!("Send to device"), lines.join("\n"), window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// The folder typed last (empty is the device's first shared folder).
fn last_folder() -> String {
    last_folder_in(&crate::services::runtime::data_dir())
}

fn last_folder_in(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(LAST_FOLDER_FILE)).map(|text| text.trim().to_string()).unwrap_or_default()
}

fn save_last_folder(folder: &str) {
    if let Err(error) = save_last_folder_in(&crate::services::runtime::data_dir(), folder) {
        log::warn!("shelf send: cannot keep the last folder: {error}");
    }
}

fn save_last_folder_in(dir: &Path, folder: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    // Plain UTF-8, no BOM, like every config file this program writes.
    std::fs::write(dir.join(LAST_FOLDER_FILE), folder.trim())
}

#[cfg(test)]
mod tests {
    // Not `use super::*`: that would bring gpui_kit's `test` macro in and the built-in `#[test]` would resolve to it.
    use super::{SendOutcome, resolve_folder, last_folder_in, save_last_folder_in, LAST_FOLDER_FILE};

    /// Every text the prompt can show, so the Arabic table is checked with them.
    const SEND_TEXTS: &[&str] = &[
        "Send to device",
        "Send",
        "Choose a device and a folder on it. An empty folder sends to its first shared folder.",
        "Folder on the device",
        "Text to send as clipboard (optional)",
        "Pair a device first in Services → Device Sync.",
        "Folders cannot be sent, only files",
        "Could not connect to the device",
        "One file sent to {where}",
        "Sent {n} files to {where}",
        "Nothing was sent to {where}",
        "No file was sent to {where}",
        "Sending to {device}…",
        "Text sent as clipboard",
        "The clipboard text was not taken by the device",
        "Choose a device",
        "Connected",
        "Not connected",
        "This device shares no folder.",
    ];

    /// The SEND_TEXTS with no Arabic line, as "id  text".
    fn missing_arabic(table: &str) -> Vec<String> {
        let mut missing = Vec::new();
        for key in SEND_TEXTS {
            let id = format!("{:08x}", crate::i18n::key_id(key));
            if !table.contains(&format!("\"{id}\"")) {
                missing.push(format!("{id}  {key}"));
            }
        }
        missing
    }

    /// A t! key is the FNV-1a of its text: a missing Arabic entry falls back silently.
    #[test]
    fn every_send_text_has_arabic() {
        let table = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/locales/ar.json")).expect("ar.json is in the repository");
        let missing = missing_arabic(&table);
        assert!(missing.is_empty(), "no Arabic for:\n{}", missing.join("\n"));
    }

    #[test]
    fn the_folder_lands_under_a_root() {
        let roots = vec!["Downloads".to_string(), "Docs".to_string()];
        assert_eq!(resolve_folder("", &roots), "Downloads");
        assert_eq!(resolve_folder("  ", &roots), "Downloads");
        assert_eq!(resolve_folder("Docs/a", &roots), "Docs/a");
        assert_eq!(resolve_folder("/Docs/", &roots), "Docs");
        assert_eq!(resolve_folder("Photos", &roots), "Downloads/Photos");
        assert_eq!(resolve_folder("x", &[]), "x");
    }

    #[test]
    fn a_send_counts_its_files_and_keeps_the_failures() {
        let mut outcome = SendOutcome { device: "Phone".into(), folder: "Download".into(), sent: 2, ..SendOutcome::default() };
        assert!(outcome.summary().contains("Phone / Download"));
        outcome.errors.push("locked.txt: in use".to_string());
        outcome.text_sent = true;
        let lines = outcome.lines();
        assert_eq!(lines.len(), 3, "summary, the text, and the failed file");
        assert_eq!(lines.last().unwrap(), "locked.txt: in use");
        let failed = SendOutcome { device: "Phone".into(), folder: "Download".into(), sent: 0, ..SendOutcome::default() };
        assert!(failed.summary().contains("Phone / Download"));
    }

    #[test]
    fn the_last_folder_survives_a_round_trip() {
        let dir = std::env::temp_dir().join(format!("rf-shelf-send-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(last_folder_in(&dir), "");
        save_last_folder_in(&dir, " Phone/Download ").unwrap();
        assert_eq!(last_folder_in(&dir), "Phone/Download");
        let bytes = std::fs::read(dir.join(LAST_FOLDER_FILE)).unwrap();
        assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]), "no BOM");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
