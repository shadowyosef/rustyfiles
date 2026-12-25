//! Device Sync actions: everything the page asks for (start / stop, pairing,
//! connecting, browsing, downloading, uploading, the clipboard), each blocking
//! call on the background executor and never on the interface thread. They are
//! `ServicesView` methods so the page calls them like its own.

use std::path::PathBuf;

use gpui_kit::*;

use crate::prompt::{self, Button, Kind};
use crate::t;

use super::device_sync_lan::PairingCode;
use super::device_sync_page::{ControlPanel, ListPanel};
use super::device_sync_runtime;
use super::view::ServicesView;

impl ServicesView {
    /// Runs `work` on the background executor and `done` back here: every
    /// Device Sync call may wait on a socket or a disk, so none runs on the
    /// interface thread.
    pub(super) fn run_ds<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { work() }).await;
            let _ = this.update(cx, |v, cx| {
                match result {
                    Ok(value) => done(v, value, cx),
                    Err(e) => {
                        // Nothing is loading any more, whatever it was.
                        v.device_sync_ui.storage.loading = false;
                        v.error = Some(e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn device_sync_toggle(&mut self, cx: &mut Context<Self>) {
        let runtime = self.device_sync.clone();
        log::info!(
            "device sync: the user pressed {}",
            if self.device_sync_ui.running { "stop" } else { "start" }
        );
        if self.device_sync_ui.running {
            // The switch flips now; the poll corrects it if the stop fails.
            self.device_sync_ui.running = false;
            self.run_ds(
                cx,
                move || {
                    runtime.stop_server();
                    Ok(())
                },
                |v, _, _cx| {
                    v.notice = Some(t!("Server stopped").to_string());
                    v.device_sync_ui.pin.clear();
                },
            );
        } else {
            self.device_sync_ui.running = true;
            self.run_ds(cx, move || runtime.start_server().map(|_| ()), |v, _, _cx| {
                v.notice = Some(t!("Server started").to_string());
                v.device_sync_ui.pin = v.device_sync.pin();
                v.device_sync_ui.address = v.device_sync.address();
            });
            // Other devices reach the server only through Windows' firewall: ask for its
            // permission now (the prompt is Windows' own; it cannot be skipped, only asked).
            #[cfg(windows)]
            if !rf_elevate::win::is_elevated() {
                self.request_firewall(cx);
            }
        }
        cx.notify();
    }

    pub(super) fn device_sync_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut settings = self.device_sync.settings();
        // The dialog shows what the page shows: the home-folder default too.
        settings.roots = self.device_sync.shared_roots();
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let body = super::device_sync_forms::body(settings, slot.clone());
        let runtime = self.device_sync.clone();
        let me = cx.entity().downgrade();
        let save = Button::new(t!("Save"), Kind::Primary, move |_, _, cx| {
            let Some(form) = slot.borrow().clone() else { return Ok(()) };
            let settings = form.read(cx).values(cx)?;
            runtime.save_settings(settings).map_err(|e| e.to_string())?;
            let _ = me.update(cx, |v, cx| {
                v.notice = Some(t!("Settings saved").to_string());
                v.error = None;
                cx.notify();
            });
            Ok(())
        });
        prompt::show_form(
            t!("Device Sync settings"),
            Some(t!("Changes apply the next time the server starts.").to_string()),
            body,
            vec![save, Button::cancel()],
            window,
            cx,
        );
    }

    /// Adds one shared folder with the native picker, right from the page.
    /// The running server keeps the list it started with.
    pub(super) fn device_sync_add_root(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = futures::channel::oneshot::channel::<Option<PathBuf>>();
        rf_win::sta::run(move |owner| {
            let _ = tx.send(rf_win::dialogs::pick(owner, t!("Choose the folder to share"), rf_win::dialogs::Pick::Folder));
        });
        cx.spawn(async move |this, cx| {
            let Ok(Some(path)) = rx.await else { return };
            let _ = this.update(cx, |v, cx| {
                v.device_sync_edit_roots(cx, |roots| {
                    if !roots.iter().any(|root| device_sync_runtime::same_folder(root, &path)) {
                        roots.push(path);
                    }
                });
            });
        })
        .detach();
    }

    pub(super) fn device_sync_remove_root(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.device_sync_edit_roots(cx, |roots| roots.retain(|root| !device_sync_runtime::same_folder(root, &path)));
    }

    /// Saves an edit of the shared folders. It starts from what the page
    /// shows (the home-folder default may not be in the file) and marks the
    /// list as the user's, so an emptied one stays empty.
    fn device_sync_edit_roots(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Vec<PathBuf>)) {
        let mut settings = self.device_sync.settings();
        let mut roots = self.device_sync.shared_roots();
        change(&mut roots);
        settings.roots = roots;
        settings.roots_edited = true;
        match self.device_sync.save_settings(settings) {
            Ok(()) => {
                self.notice = Some(if self.device_sync_ui.running {
                    t!("Saved: it applies the next time the server starts.").to_string()
                } else {
                    t!("Settings saved").to_string()
                });
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }

    pub(super) fn device_sync_toggle_allow_write(&mut self, cx: &mut Context<Self>) {
        self.device_sync_toggle_permission(cx, |settings| settings.allow_write = !settings.allow_write);
    }

    pub(super) fn device_sync_toggle_allow_clipboard(&mut self, cx: &mut Context<Self>) {
        self.device_sync_toggle_permission(cx, |settings| settings.allow_clipboard = !settings.allow_clipboard);
    }

    /// Flips one permission switch and saves it: the running server keeps what
    /// it started with (the page says so), the next start enforces the new one.
    fn device_sync_toggle_permission(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut rf_device_sync::Settings)) {
        let runtime = self.device_sync.clone();
        let mut settings = runtime.settings();
        change(&mut settings);
        log::info!("device sync: write {} clipboard {}", settings.allow_write, settings.allow_clipboard);
        match runtime.save_settings(settings) {
            Ok(()) => {
                self.notice = Some(if self.device_sync_ui.running {
                    t!("Saved: it applies the next time the server starts.").to_string()
                } else {
                    t!("Settings saved").to_string()
                });
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }

    /// Asks for a device's address, then its PIN (two prompts, one after the other).
    pub(super) fn device_sync_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        prompt::show(
            t!("Add device"),
            Some(t!("The address the other device shows, as ip:port.").to_string()),
            Some((String::new(), "192.168.1.100:45800".to_string())),
            vec![
                Button::new(t!("Next"), Kind::Primary, move |text, window, cx| {
                    let address = text.unwrap_or_default();
                    // (checked here, so a typo is told before the PIN is asked)
                    device_sync_runtime::normalize_address(&address)?;
                    let me = me.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = me.update(cx, |v, cx| v.device_sync_ask_pin(address, window, cx));
                    });
                    Ok(())
                }),
                Button::cancel(),
            ],
            window,
            cx,
        );
    }

    /// The PIN prompt of "Add device", after the address one closed.
    fn device_sync_ask_pin(&mut self, address: String, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        prompt::show(
            t!("Pair"),
            Some(format!("{} {address}", t!("The six digits the other device shows for"))),
            Some((String::new(), "123456".to_string())),
            vec![
                Button::new(t!("Pair"), Kind::Primary, move |text, _, cx| {
                    let pin = text.unwrap_or_default().trim().to_string();
                    if pin.is_empty() {
                        return Err(t!("The PIN is needed").to_string());
                    }
                    let address = address.clone();
                    let _ = me.update(cx, |v, cx| v.device_sync_pair(address, pin, cx));
                    Ok(())
                }),
                Button::cancel(),
            ],
            window,
            cx,
        );
    }

    fn device_sync_pair(&mut self, address: String, pin: String, cx: &mut Context<Self>) {
        let runtime = self.device_sync.clone();
        log::info!("device sync: pairing with {address} by PIN");
        self.run_ds(
            cx,
            move || runtime.pair(&address, &pin),
            |v, device, _cx| {
                v.notice = Some(format!("{} {}", t!("Paired with"), device.name));
                v.error = None;
            },
        );
    }

    pub(super) fn device_sync_connect(&mut self, address: String, cx: &mut Context<Self>) {
        let runtime = self.device_sync.clone();
        log::info!("device sync: connecting to {address}");
        self.run_ds(cx, move || runtime.connect(&address), |v, _, _cx| v.notice = Some(t!("Connected").to_string()));
    }

    pub(super) fn device_sync_disconnect(&mut self, address: String, cx: &mut Context<Self>) {
        log::info!("device sync: disconnecting from {address}");
        self.device_sync.disconnect(&address);
        if self.device_sync_ui.selected.as_deref() == Some(address.as_str()) {
            self.device_sync_ui.panel = ControlPanel::Cards;
            self.device_sync_ui.storage_full = false;
            self.device_sync_ui.storage.close();
        }
        cx.notify();
    }

    pub(super) fn device_sync_disconnect_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(target) = self.device_sync_ui.selected.clone() {
            self.device_sync_disconnect(target, cx);
        }
    }

    pub(super) fn device_sync_connect_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(target) = self.device_sync_ui.selected.clone() {
            self.device_sync_connect(target, cx);
        }
    }

    pub(super) fn device_sync_forget(&mut self, address: String, cx: &mut Context<Self>) {
        log::info!("device sync: forgetting {address}");
        if self.device_sync_ui.selected.as_deref() == Some(address.as_str()) {
            self.device_sync_ui.panel = ControlPanel::Cards;
            self.device_sync_ui.storage_full = false;
            self.device_sync_ui.storage.close();
        }
        let runtime = self.device_sync.clone();
        self.run_ds(cx, move || runtime.forget(&address), |v, _, _cx| v.notice = Some(t!("Device forgotten").to_string()));
    }

    /// Opens one device's storage screen (the Browse button).
    pub(super) fn device_sync_browse(&mut self, address: String, cx: &mut Context<Self>) {
        self.device_sync_open_screen(address, cx);
        self.device_sync_ui.storage_full = false;
        self.device_sync_ui.panel = ControlPanel::Storage;
        if self.device_sync_ui.pending.is_none() {
            self.storage_open(cx);
        }
    }

    /// Picks one device and shows its control screen: the same pick the
    /// sidebar makes, followed at once.
    pub(super) fn device_sync_open_screen(&mut self, target: String, cx: &mut Context<Self>) {
        self.device_sync.select(&target);
        self.device_sync_follow_selection(cx);
    }

    /// Reads the pick once and shows its screen; a device that is not
    /// connected yet is waited for (its row says so).
    pub(super) fn device_sync_follow_selection(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.device_sync.take_selected() else { return };
        log::info!("device sync: opening {target}");
        self.device_sync_ui.close();
        let connected = self.device_sync.is_connected(&target);
        self.device_sync_ui.pending = (!connected).then(|| target.clone());
        self.device_sync_ui.selected = Some(target);
        if connected && self.device_sync_ui.panel == ControlPanel::Storage {
            self.storage_open(cx);
        } else {
            cx.notify();
        }
    }

    /// Back to the device list (the remembered pick is dropped too).
    pub(super) fn device_sync_back(&mut self, cx: &mut Context<Self>) {
        self.device_sync_ui.close();
        self.device_sync.clear_selected();
        cx.notify();
    }

    /// Enters the storage pane of the selected device; its chip again closes it.
    pub(super) fn device_sync_storage_panel(&mut self, cx: &mut Context<Self>) {
        if self.device_sync_ui.panel == ControlPanel::Storage {
            self.device_sync_close(cx);
            return;
        }
        self.device_sync_ui.storage_full = false;
        self.device_sync_ui.panel = ControlPanel::Storage;
        self.storage_open(cx);
    }

    /// Enters the clipboard pane of the selected device; its chip again closes it.
    pub(super) fn device_sync_clipboard_panel(&mut self, cx: &mut Context<Self>) {
        if self.device_sync_ui.panel == ControlPanel::Clipboard {
            self.device_sync_close(cx);
            return;
        }
        self.device_sync_ui.panel = ControlPanel::Clipboard;
        cx.notify();
    }

    /// Enters the photos gallery pane of the selected device and requests albums + All list.
    pub(super) fn device_sync_photos_panel(&mut self, cx: &mut Context<Self>) {
        if self.device_sync_ui.panel == ControlPanel::Photos {
            self.device_sync_close(cx);
            return;
        }
        self.device_sync_ui.panel = ControlPanel::Photos;
        if let Some(target) = self.device_sync_ui.selected.clone() {
            let runtime = self.device_sync.clone();
            self.run_ds(
                cx,
                move || {
                    let _ = runtime.send_module_sync(&target, "photos", "albums_req", serde_json::json!({}));
                    runtime.send_module_sync(
                        &target,
                        "photos",
                        "list_req",
                        serde_json::json!({ "album": "All", "limit": 120 }),
                    )
                },
                |v, _, _cx| v.notice = Some("Loading photos from phone...".to_string()),
            );
        } else {
            cx.notify();
        }
    }

    /// Enters the notifications pane of the selected device.
    pub(super) fn device_sync_notifications_panel(&mut self, cx: &mut Context<Self>) {
        if self.device_sync_ui.panel == ControlPanel::Notifications {
            self.device_sync_close(cx);
            return;
        }
        self.device_sync_ui.panel = ControlPanel::Notifications;
        cx.notify();
    }

    /// Enters the activity log pane.
    pub(super) fn device_sync_activity_panel(&mut self, cx: &mut Context<Self>) {
        if self.device_sync_ui.panel == ControlPanel::Activity {
            self.device_sync_close(cx);
            return;
        }
        self.device_sync_ui.panel = ControlPanel::Activity;
        cx.notify();
    }

    /// Enters the installed apps pane and requests the list from the phone.
    pub(super) fn device_sync_apps_panel(&mut self, cx: &mut Context<Self>) {
        if self.device_sync_ui.panel == ControlPanel::Apps {
            self.device_sync_close(cx);
            return;
        }
        self.device_sync_ui.panel = ControlPanel::Apps;
        if let Some(target) = self.device_sync_ui.selected.clone() {
            let runtime = self.device_sync.clone();
            self.run_ds(
                cx,
                move || runtime.send_module_sync(&target, "apps", "list_req", serde_json::json!({})),
                |_, _, _| {},
            );
        } else {
            cx.notify();
        }
    }

    /// Enters the Messages & Calls pane.
    pub(super) fn device_sync_messages_panel(&mut self, cx: &mut Context<Self>) {
        if self.device_sync_ui.panel == ControlPanel::Messages {
            self.device_sync_close(cx);
            return;
        }
        self.device_sync_ui.panel = ControlPanel::Messages;
        cx.notify();
    }

    /// Enters the Screen Mirroring pane.
    pub(super) fn device_sync_screen_panel(&mut self, cx: &mut Context<Self>) {
        if self.device_sync_ui.panel == ControlPanel::Screen {
            self.device_sync_close(cx);
            return;
        }
        self.device_sync_ui.panel = ControlPanel::Screen;
        cx.notify();
    }

    /// Leaves the storage pane, back to the device's cards.
    pub(super) fn device_sync_close(&mut self, cx: &mut Context<Self>) {
        self.device_sync_ui.storage.close();
        self.device_sync_ui.storage_full = false;
        self.device_sync_ui.panel = ControlPanel::Cards;
        cx.notify();
    }

    /// The storage pane takes the whole page, or gives it back.
    pub(super) fn device_sync_storage_full(&mut self, cx: &mut Context<Self>) {
        self.device_sync_ui.storage_full = !self.device_sync_ui.storage_full;
        cx.notify();
    }

    /// Switches the device list (no device open) to one section.
    pub(super) fn device_sync_list_panel(&mut self, panel: ListPanel, cx: &mut Context<Self>) {
        self.device_sync_ui.list_panel = panel;
        cx.notify();
    }

    /// Asks the selected device to ring (a module message the device app
    /// answers; nothing rings on this PC).
    pub(super) fn device_sync_ring(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.device_sync_ui.selected.clone() else { return };
        let runtime = self.device_sync.clone();
        self.run_ds(cx, move || runtime.send_ring(&target), |v, _, _cx| v.notice = Some(t!("Ring sent").to_string()));
    }

    /// Puts the clipboard's text on the selected device (or on every
    /// connected one when no device is selected).
    pub(super) fn device_sync_send_clipboard(&mut self, cx: &mut Context<Self>) {
        log::info!("device sync: sending the clipboard");
        let text = cx.read_from_clipboard().and_then(|item| item.text().map(|text| text.to_string()));
        let Some(text) = text else {
            self.error = Some(t!("The clipboard has no text").to_string());
            cx.notify();
            return;
        };
        // The poll sees this text in the clipboard next: it must not send it again.
        self.device_sync_ui.last_clipboard = Some(text.clone());
        let runtime = self.device_sync.clone();
        let target = self.device_sync_ui.selected.clone();
        self.run_ds(
            cx,
            move || {
                Ok(match target {
                    Some(target) => runtime.send_clipboard_to(&target, &text),
                    None => runtime.send_clipboard(&text),
                })
            },
            |v, n, _cx| v.notice = Some(format!("{} ({n})", t!("Clipboard sent"))),
        );
    }

    /// What opening the page does, in the background: discovery on and the
    /// server up when its setting says so (never in the middle of a draw).
    pub(super) fn device_sync_open(&mut self, cx: &mut Context<Self>) {
        log::info!("device sync: the page opened");
        let runtime = self.device_sync.clone();
        cx.spawn(async move |this, cx| {
            let started = cx.background_executor().spawn(async move { runtime.open_page() }).await;
            let _ = this.update(cx, |v, cx| {
                if started {
                    v.device_sync_ui.running = true;
                    v.device_sync_ui.pin = v.device_sync.pin();
                    v.device_sync_ui.address = v.device_sync.address();
                    v.notice = Some(t!("Server started").to_string());
                }
                if let Some(error) = v.device_sync.take_error() {
                    v.error = Some(error);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Pairs with a nearby device: the code appears in a dialog (opened
    /// after the draw that sees it) and the pairing thread waits for it.
    ///
    /// When the pairing switch is off, one prompt turns it on first: being
    /// off is not a pairing error.
    pub(super) fn device_sync_pair_nearby(&mut self, device: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.device_sync_ui.pairing.is_some() {
            return;
        }
        if !self.device_sync.pairing_enabled() {
            self.device_sync_confirm_pairing(device, window, cx);
            return;
        }
        self.device_sync_start_pairing(device, cx);
    }

    /// One clear step: mutual approval is off, so ask whether to turn it on
    /// and pair (instead of starting a pairing that ends in a red error).
    fn device_sync_confirm_pairing(&mut self, device: String, window: &mut Window, cx: &mut Context<Self>) {
        let runtime = self.device_sync.clone();
        let me = cx.entity().downgrade();
        prompt::show(
            t!("Mutual approval is off"),
            Some(t!("Mutual approval is off; turn it on and pair?").to_string()),
            None,
            vec![
                Button::new(t!("Turn on and pair"), Kind::Primary, move |_, window, cx| {
                    let runtime = runtime.clone();
                    runtime.set_pairing_enabled(true)?;
                    let device = device.clone();
                    let me = me.clone();
                    window.defer(cx, move |_window, cx| {
                        let _ = me.update(cx, |v, cx| v.device_sync_start_pairing(device, cx));
                    });
                    Ok(())
                }),
                Button::cancel(),
            ],
            window,
            cx,
        );
    }

    fn device_sync_start_pairing(&mut self, device: String, cx: &mut Context<Self>) {
        let runtime = self.device_sync.clone();
        log::info!("device sync: pairing with nearby {device}");
        self.run_ds(cx, move || runtime.pair_nearby(&device), |v, trusted, _cx| {
            let name = if trusted.name.is_empty() { trusted.fingerprint } else { trusted.name };
            v.notice = Some(format!("{} {name}", t!("Paired with")));
            v.error = None;
        });
    }

    /// The dialog's Approve (`true`) or Reject (`false`).
    pub(super) fn device_sync_pair_answer(&mut self, approve: bool, cx: &mut Context<Self>) {
        log::info!("device sync: the user answered the pairing approve={approve}");
        // Approving an ask that came in while the switch was off is the
        // consent to turn it on for the pairing.
        let approval_off = self
            .device_sync_ui
            .pairing
            .as_ref()
            .is_some_and(|pair| pair.approval_off);
        if approve && approval_off {
            if let Err(error) = self.device_sync.set_pairing_enabled(true) {
                self.error = Some(error);
            }
        }
        // The opened-dialog marker stays until the pairing is over: clearing
        // it now would open the same dialog again on the next draw.
        if !self.device_sync.answer_pairing(approve) && approve {
            self.notice = Some(t!("The pairing is no longer waiting").to_string());
        }
        cx.notify();
    }

    /// Opens the code's prompt: called after a draw, never from inside one.
    pub(super) fn device_sync_pair_dialog(&mut self, pair: PairingCode, window: &mut Window, cx: &mut Context<Self>) {
        super::device_sync_nearby::open_pairing_code(pair, window, cx);
    }

    /// Forgets a trusted device here and on the other side when it is reachable.
    pub(super) fn device_sync_forget_trusted(&mut self, device: String, cx: &mut Context<Self>) {
        log::info!("device sync: forgetting trusted {device}");
        let runtime = self.device_sync.clone();
        self.run_ds(cx, move || runtime.unpair_trusted(&device), |v, _, _cx| {
            v.notice = Some(t!("Device forgotten").to_string());
            v.error = None;
        });
    }
}
