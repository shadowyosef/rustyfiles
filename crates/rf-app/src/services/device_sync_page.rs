//! The Device Sync service page (`Location::Service("device-sync")`): the
//! server's switch and address, the devices, one device's control screen (its
//! card, storage, clipboard) and this device's settings.
//!
//! Everything here draws and asks; `device_sync_runtime` keeps the state and
//! does the blocking calls. The 500 ms poll in `view` calls [`refresh`], so a
//! pairing or a clipboard that arrives from another thread shows by itself.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rf_device_sync::{ClipboardText, PeerInfo, TrustedPeer};

use crate::t;
use crate::theme::{self, Palette};

use super::device_sync_clipboard;
use super::device_sync_control;
use super::device_sync_lan::PairingCode;
use super::device_sync_nearby;
use super::device_sync_runtime::{self, ConnectedDevice, DeviceSyncRuntime, PairedDevice};
use super::device_sync_storage::StorageUi;
use super::view::ServicesView;
use super::widgets;

/// Which part of a device's control screen is open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ControlPanel {
    /// The device card and its services.
    #[default]
    Cards,
    Storage,
    Clipboard,
}

/// What the page shows of Device Sync; the runtime holds the truth and
/// [`refresh`] copies it here.
#[derive(Default)]
pub struct DeviceSyncUi {
    pub running: bool,
    pub address: String,
    pub pin: String,
    pub peers: Vec<PairedDevice>,
    pub connected: Vec<String>,
    /// The connected devices named, for the header's pill.
    pub connected_devices: Vec<ConnectedDevice>,
    /// The devices discovery hears and the ones trust remembers.
    pub nearby: Vec<PeerInfo>,
    pub trusted: Vec<TrustedPeer>,
    /// Trusted devices with a connection kept open.
    pub auto_connected: Vec<String>,
    /// The code waiting for Approve / Reject, and the dialog opened for it.
    pub pairing: Option<PairingCode>,
    pub pairing_dialog: Option<String>,
    /// The device whose control screen is shown (an address or a trusted id).
    pub selected: Option<String>,
    /// A picked device whose connection is not open yet: its screen waits.
    pub pending: Option<String>,
    /// Which part of the control screen is open.
    pub panel: ControlPanel,
    /// The clipboard card's tab: false is this device, true the other one.
    pub clipboard_remote: bool,
    /// The storage dual pane.
    pub storage: StorageUi,
    pub history: Vec<ClipboardText>,
    /// The last text put in (or taken from) the OS clipboard: the once-a-second
    /// poll skips it instead of sending it back.
    pub last_clipboard: Option<String>,
    /// When the clipboard was last read.
    pub last_clip_poll: Option<Instant>,
}

impl DeviceSyncUi {
    /// The page's state from a runtime, on a page being made.
    pub fn read(runtime: &DeviceSyncRuntime) -> Self {
        Self {
            running: runtime.is_running(),
            address: runtime.address(),
            pin: runtime.pin(),
            peers: runtime.peers(),
            connected: runtime.connected(),
            connected_devices: runtime.connected_devices(),
            nearby: runtime.nearby(),
            trusted: runtime.trusted(),
            auto_connected: runtime.auto_connected(),
            pairing: runtime.pairing(),
            ..Self::default()
        }
    }

    /// Leaves the control screen (the pick is dropped too, see `device_sync_back`).
    pub(super) fn close(&mut self) {
        self.selected = None;
        self.pending = None;
        self.panel = ControlPanel::Cards;
        self.storage.close();
    }

    /// The name of one device target, from whichever list knows it.
    pub fn target_name(&self, target: &str) -> String {
        let name = self
            .connected_devices
            .iter()
            .find(|device| device.target == target)
            .map(|device| device.name.clone())
            .or_else(|| self.peers.iter().find(|device| device.address == target).map(|device| device.name.clone()))
            .or_else(|| self.trusted.iter().find(|device| device.device == target).map(|device| device.name.clone()))
            .or_else(|| self.nearby.iter().find(|device| device.device == target).map(|device| device.name.clone()))
            .unwrap_or_default();
        if name.trim().is_empty() { target.to_string() } else { name }
    }
}

/// Reads the runtime into the page and applies what arrived (the clipboard).
/// Returns whether anything changed, so the poll repaints only then.
pub(super) fn refresh(view: &mut ServicesView, cx: &mut Context<ServicesView>) -> bool {
    // A device picked outside the page (the sidebar) opens its screen first.
    view.device_sync_follow_selection(cx);
    let runtime = view.device_sync.clone();
    let settings = runtime.settings();
    let running = runtime.is_running();
    let address = runtime.address();
    let pin = runtime.pin();
    let peers = runtime.peers();
    let connected = runtime.connected();
    let connected_devices = runtime.connected_devices();
    let nearby = runtime.nearby();
    let trusted = runtime.trusted();
    let auto_connected = runtime.auto_connected();
    let pairing = runtime.pairing();
    // What an idle connection received (the clipboard) is read first: the
    // history below queues it for the page.
    runtime.poll_clients();
    // (the history first: reading the clients' rings may queue new texts)
    let history = runtime.clipboard_history();
    let incoming = runtime.take_incoming();
    let event = runtime.take_event();
    let error = runtime.take_error();
    let lan_changed = runtime.tick_lan();
    // Trusted devices heard nearby connect by themselves, every five
    // seconds and off this thread (a connection may wait on the network).
    if runtime.auto_connect_due() {
        cx.spawn(async move |this, cx| {
            cx.background_executor().spawn(async move { runtime.auto_connect() }).await;
            let _ = this.update(cx, |v, cx| {
                if let Some(error) = v.device_sync.take_error() {
                    v.error = Some(error);
                }
                cx.notify();
            });
        })
        .detach();
    }

    let mut changed = lan_changed;
    let mut apply: Vec<String> = Vec::new();
    let mut poll_now = false;
    {
        let ui = &mut view.device_sync_ui;
        // With clipboard exchange on, both ways run by themselves: a text
        // received is put in the clipboard, and a text copied here is sent.
        if settings.allow_clipboard {
            apply = incoming.into_iter().map(|item| item.text).collect();
            // One read a second while the page runs: the OS clipboard has no
            // change event to wait on.
            poll_now = ui.last_clip_poll.is_none_or(|last| last.elapsed() >= Duration::from_secs(1));
        } else {
            // Turned off and on again: the next read is a baseline again.
            ui.last_clip_poll = None;
        }
        changed |= set(&mut ui.running, running);
        changed |= set(&mut ui.address, address);
        changed |= set(&mut ui.pin, pin);
        changed |= set(&mut ui.peers, peers);
        changed |= set(&mut ui.connected, connected);
        changed |= set(&mut ui.connected_devices, connected_devices);
        changed |= set(&mut ui.history, history);
        changed |= set(&mut ui.nearby, nearby);
        changed |= set(&mut ui.trusted, trusted);
        changed |= set(&mut ui.auto_connected, auto_connected);
        changed |= set(&mut ui.pairing, pairing);
        // The next code (or the same one again) opens its dialog again.
        if ui.pairing.is_none() {
            ui.pairing_dialog = None;
        }
    }
    // A picked device that has connected since opens from waiting.
    if let Some(pending) = view.device_sync_ui.pending.clone()
        && view.device_sync.is_connected(&pending)
    {
        view.device_sync_ui.pending = None;
        changed = true;
    }
    for text in apply {
        // The received text is the clipboard now: the poll must not send it back.
        view.device_sync_ui.last_clipboard = Some(text.clone());
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
    if poll_now {
        let first = view.device_sync_ui.last_clip_poll.is_none();
        view.device_sync_ui.last_clip_poll = Some(Instant::now());
        let text = cx.read_from_clipboard().and_then(|item| item.text().map(|text| text.to_string()));
        if first {
            // The first read is only the baseline: opening the page never
            // sends what was copied before it.
            view.device_sync_ui.last_clipboard = text;
        } else if let Some(text) = text {
            let new = clipboard_is_new(view.device_sync_ui.last_clipboard.as_deref(), &text);
            if new {
                view.device_sync_ui.last_clipboard = Some(text.clone());
                let runtime = view.device_sync.clone();
                // One device picked is the target; none, every device.
                let target = view.device_sync_ui.selected.clone();
                cx.spawn(async move |_this, cx| {
                    cx.background_executor()
                        .spawn(async move {
                            match target {
                                Some(target) => {
                                    runtime.send_clipboard_to(&target, &text);
                                }
                                None => {
                                    runtime.send_clipboard(&text);
                                }
                            }
                        })
                        .await;
                })
                .detach();
            }
        }
    }
    if let Some(event) = event {
        view.notice = Some(event);
        changed = true;
    }
    if let Some(error) = error {
        view.error = Some(error);
        changed = true;
    }
    changed
}

/// Copies `new` into `slot`; whether it was different.
fn set<T: PartialEq + Clone>(slot: &mut T, new: T) -> bool {
    if *slot == new {
        return false;
    }
    *slot = new;
    true
}

/// Whether a clipboard text is worth sending: it has text and is not the one
/// applied (or sent) last, which would only echo it back.
fn clipboard_is_new(last: Option<&str>, text: &str) -> bool {
    !text.is_empty() && last != Some(text)
}

pub fn render(view: &mut ServicesView, p: &Palette, window: &mut Window, cx: &mut Context<ServicesView>) -> AnyElement {
    let mut body = v_flex().id("svc-device-sync").flex_1().min_h_0().overflow_y_scroll().px_5().py_4().gap_3();
    body = body.child(header(view, p, cx));
    if let Some(error) = view.error.clone() {
        body = body.child(div().text_xs().text_color(p.danger).child(error));
    }
    if let Some(notice) = view.notice.clone() {
        body = body.child(div().text_xs().text_color(p.text_secondary).child(notice));
    }
    if let Some(target) = view.device_sync_ui.selected.clone() {
        body = body.child(device_sync_control::render(view, &target, p, cx));
    } else {
        body = body.child(connect_empty(view, p, cx));
        body = body.child(this_device(view, p, cx));
        body = body.child(device_sync_nearby::nearby(view, p, cx));
        body = body.child(device_sync_nearby::trusted(view, p, cx));
        body = body.child(devices(view, p, cx));
        body = body.child(device_sync_clipboard::render(view, p, cx));
    }
    open_pairing_dialog(view, window, cx);
    body.into_any_element()
}

/// What a page with nothing connected offers: the one way in.
fn connect_empty(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    if !view.device_sync_ui.connected.is_empty() {
        return div().into_any_element();
    }
    v_flex()
        .gap_2()
        .items_start()
        .child(div().text_sm().text_color(p.text_secondary).child(t!("No device is connected.")))
        .child(widgets::button("ds-connect-device", t!("Connect a device"), true, p).on_click(cx.listener(|v, _, window, cx| {
            v.device_sync_add(window, cx)
        })))
        .into_any_element()
}

/// A code that arrived from a background thread opens its prompt after this
/// frame: a dialog is a window change, which a draw must not make in the
/// middle of drawing. The control screen's banner answers it instead.
fn open_pairing_dialog(view: &mut ServicesView, window: &mut Window, cx: &mut Context<ServicesView>) {
    if view.device_sync_ui.selected.is_some() {
        return;
    }
    let Some(pair) = view.device_sync_ui.pairing.clone().filter(|pair| !pair.code.is_empty()) else {
        return;
    };
    let key = format!("{}:{}", pair.device, pair.code);
    if view.device_sync_ui.pairing_dialog.as_deref() == Some(key.as_str()) {
        return;
    }
    view.device_sync_ui.pairing_dialog = Some(key);
    let me = cx.entity().downgrade();
    window.defer(cx, move |window, cx| {
        if let Some(me) = me.upgrade() {
            me.update(cx, |v, cx| v.device_sync_pair_dialog(pair, window, cx));
        }
    });
}

fn header(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let running = view.device_sync_ui.running;
    let connected = view.device_sync_ui.connected_devices.first().map(|device| device.name.clone());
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
                .child(Icon::new(L::Monitor).size(px(16.)).text_color(p.accent)),
        )
        .child(
            v_flex()
                .min_w_0()
                .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(t!("Device Sync")))
                .child(div().text_xs().text_color(p.text_secondary).truncate().child(t!("Files and the clipboard between your devices"))),
        )
        .child(div().flex_1())
        // A connected device is what the page is for: name it, not just "Running".
        .child(match connected {
            Some(name) => widgets::connected_status(&name, p).into_any_element(),
            None => widgets::status(running, p).into_any_element(),
        })
        .child(
            widgets::button("ds-toggle", if running { t!("Stop Server") } else { t!("Start Server") }, !running, p)
                .on_click(cx.listener(|v, _, _, cx| v.device_sync_toggle(cx))),
        )
        .child(widgets::button("ds-settings", t!("Settings"), false, p).on_click(cx.listener(|v, _, window, cx| v.device_sync_settings(window, cx))))
        .into_any_element()
}

pub(super) fn this_device(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let settings = view.device_sync.settings();
    let address = view.device_sync_ui.address.clone();
    let pin = view.device_sync_ui.pin.clone();
    let running = view.device_sync_ui.running;
    let allow_write = settings.allow_write;
    let allow_clipboard = settings.allow_clipboard;
    // What the server would share: the file's list, or the home folder.
    let folders = view.device_sync.shared_roots().len();
    let copy = address.clone();
    let body = v_flex()
        .gap_2()
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(address))
                .child(widgets::icon_button("ds-copy", L::Copy, "Copy address", p).on_click(cx.listener(move |v, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                    v.notice = Some(t!("Address copied").to_string());
                    cx.notify();
                }))),
        )
        .child(
            h_flex()
                .gap_4()
                .text_xs()
                .text_color(p.text_secondary)
                .child(format!("{}: {folders}", t!("Shared folders")))
                .when(running && !pin.is_empty(), |row| row.child(format!("{}: {pin}", t!("PIN")))),
        )
        .child(shared_folders(view, p, cx))
        .child(
            widgets::switch_row("ds-allow-write", allow_write, t!("Let paired devices write into the shared folders").to_string(), p)
                .on_click(cx.listener(|v, _, _, cx| v.device_sync_toggle_allow_write(cx))),
        )
        .child(
            widgets::switch_row("ds-allow-clip", allow_clipboard, t!("Let paired devices exchange clipboard text with me").to_string(), p)
                .on_click(cx.listener(|v, _, _, cx| v.device_sync_toggle_allow_clipboard(cx))),
        )
        .when(running, |col| col.child(div().text_xs().text_color(p.text_tertiary).child(t!("A changed setting applies the next time the server starts."))))
        .into_any_element();
    card(L::Monitor, t!("This device").to_string(), None, body, p)
}

/// The shared folders, each with its state and an X, and the Add folder
/// button (the native picker): the server reads the list at its start.
fn shared_folders(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let roots = view.device_sync.shared_roots();
    let server_roots = view.device_sync.server_roots();
    let running = view.device_sync_ui.running;
    let mut rows = v_flex().gap_1();
    if roots.is_empty() {
        rows = rows.child(widgets::empty_state(t!("No folder shared yet: paired devices see nothing."), p));
    }
    for (i, path) in roots.iter().enumerate() {
        let (state, color) = root_state(path, running, &server_roots, p);
        let removed = path.clone();
        rows = rows.child(
            h_flex()
                .id(("ds-root", i))
                .min_h(px(36.))
                .gap_2()
                .items_center()
                .px_3()
                .py_1()
                .rounded(theme::RADIUS_SM)
                .bg(p.hover)
                .child(Icon::new(L::Folder).size(px(14.)).flex_shrink_0().text_color(p.text_secondary))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_xs().truncate().child(path.display().to_string()))
                        .child(div().text_xs().text_color(color).truncate().child(state)),
                )
                .child(
                    widgets::icon_button(("ds-root-x", i), L::X, "Remove", p)
                        .on_click(cx.listener(move |v, _, _, cx| v.device_sync_remove_root(removed.clone(), cx))),
                ),
        );
    }
    rows = rows.child(
        h_flex()
            .gap_2()
            .items_center()
            .flex_wrap()
            .child(widgets::button("ds-root-add", t!("Add folder"), false, p).on_click(cx.listener(|v, _, _, cx| v.device_sync_add_root(cx))))
            .when(running, |row| {
                row.child(div().text_xs().text_color(p.text_tertiary).child(t!("A changed folder list applies the next time the server starts.")))
            }),
    );
    v_flex()
        .gap_2()
        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(t!("Shared folders")))
        .child(rows)
        .into_any_element()
}

/// What a shared folder's row says: whether the folder is there and whether
/// the running server already shares it.
fn root_state(path: &Path, running: bool, server_roots: &[PathBuf], p: &Palette) -> (String, Hsla) {
    if !path.exists() {
        return (t!("Folder not found").to_string(), p.danger);
    }
    if !path.is_dir() {
        return (t!("Not a folder").to_string(), p.danger);
    }
    if !running {
        return (t!("Shared when the server starts").to_string(), p.text_secondary);
    }
    if server_roots.iter().any(|root| device_sync_runtime::same_folder(root, path)) {
        (t!("Shared now").to_string(), widgets::running_green())
    } else {
        (t!("Restart the server to share it").to_string(), p.text_secondary)
    }
}

fn devices(view: &mut ServicesView, p: &Palette, cx: &mut Context<ServicesView>) -> AnyElement {
    let peers = view.device_sync_ui.peers.clone();
    let connected = view.device_sync_ui.connected.clone();
    let mut rows = v_flex().gap_1();
    if peers.is_empty() {
        rows = rows.child(widgets::empty_state(t!("No paired devices yet. Add one with its address and the PIN it shows."), p));
    }
    for (i, device) in peers.into_iter().enumerate() {
        let on = connected.contains(&device.address);
        let (connect, forget, browse, open) = (device.address.clone(), device.address.clone(), device.address.clone(), device.address.clone());
        let end = h_flex()
            .gap_1()
            .child(
                widgets::button(("ds-connect", i), if on { t!("Disconnect") } else { t!("Connect") }, false, p).on_click(cx.listener(
                    move |v, _, _, cx| if on { v.device_sync_disconnect(connect.clone(), cx) } else { v.device_sync_connect(connect.clone(), cx) },
                )),
            )
            .child(
                widgets::button(("ds-browse", i), t!("Browse"), false, p)
                    .on_click(cx.listener(move |v, _, _, cx| v.device_sync_browse(browse.clone(), cx))),
            )
            .child(widgets::icon_button(("ds-forget", i), L::X, "Forget", p).on_click(cx.listener(move |v, _, _, cx| v.device_sync_forget(forget.clone(), cx))))
            .into_any_element();
        let note = format!("{} · {}", device.address, if on { t!("Connected") } else { t!("Not connected") });
        let info = if on { view.device_sync.client_info(&device.address) } else { None };
        let mut row = v_flex().gap_1().child(
            widgets::list_row(("ds-peer", i), L::Monitor, device.name, Some(note), Some(end), p)
                .on_click(cx.listener(move |v, _, _, cx| v.device_sync_open_screen(open.clone(), cx))),
        );
        if let Some(info) = info {
            row = row.child(super::device_sync_info::block(&info, p));
        }
        rows = rows.child(row);
    }
    let add = widgets::button("ds-add", t!("Add device"), false, p).on_click(cx.listener(|v, _, window, cx| v.device_sync_add(window, cx)));
    card(L::Monitor, t!("Devices").to_string(), Some(add.into_any_element()), rows.into_any_element(), p)
}

pub(super) fn card(icon: L, title: String, end: Option<AnyElement>, body: AnyElement, p: &Palette) -> AnyElement {
    v_flex()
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

/// A free file name in `dir`: `a.txt`, `a (2).txt`, ... so a download never
/// overwrites an older one.
pub(super) fn free_path(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let name = std::path::Path::new(name).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".to_string());
    let first = dir.join(&name);
    if !first.exists() {
        return first;
    }
    let path = std::path::Path::new(&name);
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| name.clone());
    let extension = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    for n in 2..1000 {
        let candidate = dir.join(format!("{stem} ({n}){extension}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    first
}

#[cfg(test)]
mod tests {
    use super::{clipboard_is_new, free_path, set};
    use crate::services::device_sync_page::DeviceSyncUi;

    #[test]
    fn a_change_is_reported_once() {
        let mut slot = 1;
        assert!(!set(&mut slot, 1));
        assert!(set(&mut slot, 2));
        assert_eq!(slot, 2);
    }

    #[test]
    fn only_a_new_clipboard_text_is_sent() {
        assert!(clipboard_is_new(None, "hello"));
        assert!(!clipboard_is_new(Some("hello"), "hello"), "the last applied text is not sent back");
        assert!(clipboard_is_new(Some("hello"), "other"));
        assert!(!clipboard_is_new(None, ""), "an empty clipboard has nothing to send");
    }

    #[test]
    fn a_download_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("rf-device-sync-free-{}", std::process::id()));
        // A run that crashed may have left the folder behind: start clean.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), b"old").unwrap();
        assert_eq!(free_path(&dir, "a.txt").file_name().unwrap(), "a (2).txt");
        assert_eq!(free_path(&dir, "b.txt").file_name().unwrap(), "b.txt");
        // A path is not a name: only its last part is used.
        assert_eq!(free_path(&dir, "x/c.txt").file_name().unwrap(), "c.txt");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_target_is_named_by_whatever_list_knows_it() {
        let mut ui = DeviceSyncUi::default();
        ui.peers.push(super::PairedDevice { name: "Phone".into(), address: "10.0.0.2:45800".into(), token: String::new() });
        ui.trusted.push(super::TrustedPeer {
            device: "abcdef".into(),
            name: "Laptop".into(),
            token: String::new(),
            fingerprint: String::new(),
        });
        assert_eq!(ui.target_name("10.0.0.2:45800"), "Phone");
        assert_eq!(ui.target_name("abcdef"), "Laptop");
        assert_eq!(ui.target_name("unknown"), "unknown");
    }
}
