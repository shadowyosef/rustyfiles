//! Device Sync actions: everything the page asks for (start / stop, pairing,
//! connecting, browsing, downloading, uploading, the clipboard), each blocking
//! call on the background executor and never on the interface thread. They are
//! `ServicesView` methods so the page calls them like its own.

use std::path::PathBuf;

use gpui_kit::*;

use crate::prompt::{self, Button, Kind};
use crate::t;

use super::device_sync_lan::PairingCode;
use super::device_sync_runtime;
use super::device_sync_page::free_path;
use super::view::ServicesView;

impl ServicesView {
    /// Runs `work` on the background executor and `done` back here: every
    /// Device Sync call may wait on a socket or a disk, so none runs on the
    /// interface thread.
    fn run_ds<T: Send + 'static>(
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
                        v.device_sync_ui.loading = false;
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
        if self.device_sync_ui.open.as_deref() == Some(address.as_str()) {
            self.device_sync_ui.close();
        }
        cx.notify();
    }

    pub(super) fn device_sync_forget(&mut self, address: String, cx: &mut Context<Self>) {
        log::info!("device sync: forgetting {address}");
        if self.device_sync_ui.open.as_deref() == Some(address.as_str()) {
            self.device_sync_ui.close();
        }
        let runtime = self.device_sync.clone();
        self.run_ds(cx, move || runtime.forget(&address), |v, _, _cx| v.notice = Some(t!("Device forgotten").to_string()));
    }

    /// Opens (or closes) the browser of one device, connecting first if needed.
    pub(super) fn device_sync_browse(&mut self, address: String, cx: &mut Context<Self>) {
        log::info!("device sync: browsing {address}");
        if self.device_sync_ui.open.as_deref() == Some(address.as_str()) {
            self.device_sync_ui.close();
            cx.notify();
            return;
        }
        self.device_sync_ui.close();
        self.device_sync_ui.open = Some(address.clone());
        self.device_sync_ui.loading = true;
        let runtime = self.device_sync.clone();
        self.run_ds(
            cx,
            move || {
                if !runtime.is_connected(&address) {
                    runtime.connect(&address)?;
                }
                runtime.roots(&address)
            },
            |v, roots, _cx| {
                v.device_sync_ui.loading = false;
                v.device_sync_ui.roots = roots;
            },
        );
    }

    /// One folder in the browser (an empty path is the roots again).
    pub(super) fn device_sync_go(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(address) = self.device_sync_ui.open.clone() else { return };
        if path.is_empty() {
            // The root list: the path stays, so the same root resumes it.
            self.device_sync_ui.at_roots = true;
            self.device_sync_ui.loading = false;
            cx.notify();
            return;
        }
        self.device_sync_ui.at_roots = false;
        self.device_sync_ui.path = path.clone();
        self.device_sync_ui.loading = true;
        let runtime = self.device_sync.clone();
        self.run_ds(cx, move || runtime.list(&address, &path), |v, entries, _cx| {
            v.device_sync_ui.loading = false;
            v.device_sync_ui.entries = entries;
        });
    }

    /// A root row: enters the root, or resumes the path kept when the user
    /// went back to the root list.
    pub(super) fn device_sync_root(&mut self, label: String, cx: &mut Context<Self>) {
        let target = root_target(&label, &self.device_sync_ui.path);
        self.device_sync_go(target, cx);
    }

    /// Downloads one file of the open device into Downloads.
    pub(super) fn device_sync_download(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(address) = self.device_sync_ui.open.clone() else { return };
        let path = device_sync_runtime::join_path(&self.device_sync_ui.path, &name);
        let dir = dirs::download_dir().unwrap_or_else(|| std::path::PathBuf::from("."));
        let dest = free_path(&dir, &name);
        let runtime = self.device_sync.clone();
        self.run_ds(
            cx,
            move || runtime.read_to_file(&address, &path, &dest).map(|_| dest.clone()),
            |v, dest, _cx| v.notice = Some(t!("Downloaded to {path}").replace("{path}", &dest.display().to_string())),
        );
    }

    /// Picks a file and uploads it into the open folder.
    pub(super) fn device_sync_upload(&mut self, cx: &mut Context<Self>) {
        let Some(address) = self.device_sync_ui.open.clone() else { return };
        let folder = self.device_sync_ui.path.clone();
        let runtime = self.device_sync.clone();
        let (tx, rx) = futures::channel::oneshot::channel::<Option<std::path::PathBuf>>();
        rf_win::sta::run(move |owner| {
            let _ = tx.send(rf_win::dialogs::pick(owner, t!("Choose a file to send"), rf_win::dialogs::Pick::File { filters: &[] }));
        });
        cx.spawn(async move |this, cx| {
            let Ok(Some(local)) = rx.await else { return };
            let Some(name) = local.file_name().map(|name| name.to_string_lossy().into_owned()) else { return };
            let target = device_sync_runtime::join_path(&folder, &name);
            let result = cx.background_executor().spawn(async move { runtime.write_file(&address, &target, &local) }).await;
            let _ = this.update(cx, |v, cx| {
                match result {
                    Ok(()) => v.notice = Some(t!("Uploaded").to_string()),
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Puts the clipboard's text on every connected device.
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
        self.run_ds(cx, move || Ok(runtime.send_clipboard(&text)), |v, n, _cx| v.notice = Some(format!("{} ({n})", t!("Clipboard sent"))));
    }

    pub(super) fn device_sync_close(&mut self, cx: &mut Context<Self>) {
        self.device_sync_ui.close();
        cx.notify();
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

/// The path a root row opens: the kept path when it is inside that root (the
/// user went back to the root list), else the root itself.
fn root_target(label: &str, kept: &str) -> String {
    if kept.split('/').next() == Some(label) { kept.to_string() } else { label.to_string() }
}

#[cfg(test)]
mod tests {
    use super::root_target;

    #[test]
    fn a_root_resumes_the_kept_path_only_when_it_is_inside_it() {
        assert_eq!(root_target("Docs", "Docs/a/b"), "Docs/a/b");
        assert_eq!(root_target("Docs", "Other/a"), "Docs");
        assert_eq!(root_target("Docs", ""), "Docs");
        assert_eq!(root_target("Docs", "Docs"), "Docs");
    }
}
