//! The Services page: Web Share's server controls, its shared folders, its QR
//! code and the devices running it on this network. The page is a
//! `Location::Service` tab, drawn by `FolderView` like HyperDownload's page is.
//!
//! The server lives in [`runtime`] (a process-wide static), so this view may
//! come and go without stopping a running server.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::v_flex;
use gpui_kit::*;
use share_core::discovery::DiscoveredServer;

use crate::prompt::{self, Button, Kind};
use crate::t;
use crate::theme::Palette;

use super::runtime::{self, Prefs, ShareRuntime};
use super::{forms, header, link_page, link_runtime, share_page};

pub struct ServicesView {
    pub(super) service: String,
    pub(super) runtime: ShareRuntime,
    pub(super) prefs: Prefs,
    pub(super) devices: Vec<DiscoveredServer>,
    pub(super) scanning: bool,
    pub(super) notice: Option<String>,
    pub(super) error: Option<String>,
    pub(super) stopping: bool,
    /// The URL the QR code stands for, and the code itself.
    pub(super) qr_for: String,
    pub(super) qr: Option<Arc<RenderImage>>,
    /// Shadow Link's runtime, its QR, and what the page last showed of it.
    pub(super) link: link_runtime::LinkRuntime,
    pub(super) link_qr_for: String,
    pub(super) link_qr: Option<Arc<RenderImage>>,
    seen_pending: Option<link_runtime::Pending>,
    seen_trusted: usize,
    _watch: Task<()>,
}

impl ServicesView {
    pub fn new(service: String, cx: &mut Context<Self>) -> Self {
        let runtime = runtime::runtime().clone();
        let prefs = runtime.prefs();
        let devices = runtime.devices();
        let scanned = runtime.scanned();
        let link = link_runtime::runtime().clone();
        let seen_pending = link.pending();
        let seen_trusted = link.trusted().len();
        // A pairing request comes from the listener thread (not from a click), so the page
        // looks again a few times a second while it exists, and draws only when something changed.
        let watch = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let Ok(()) = this.update(cx, |v, cx| {
                let pending = v.link.pending();
                let trusted = v.link.trusted().len();
                if pending != v.seen_pending || trusted != v.seen_trusted {
                    v.seen_pending = pending;
                    v.seen_trusted = trusted;
                    v.ensure_link_qr();
                    cx.notify();
                }
            }) else {
                break;
            };
        });
        let mut view = Self {
            service,
            runtime,
            prefs,
            devices,
            scanning: false,
            notice: None,
            error: None,
            stopping: false,
            qr_for: String::new(),
            qr: None,
            link,
            link_qr_for: String::new(),
            link_qr: None,
            seen_pending,
            seen_trusted,
            _watch: watch,
        };
        view.ensure_qr();
        view.ensure_link_qr();
        if !scanned {
            view.scan(cx);
        }
        view
    }

    /// The id of a service as the page's title shows it.
    pub fn display_name(id: &str) -> String {
        match id {
            "web-share" => t!("Web Share").to_string(),
            "link" => t!("Link").to_string(),
            other => other.to_string(),
        }
    }

    /// The service this page is on (`"web-share"` for now).
    pub fn service_id(&self) -> &str {
        &self.service
    }

    /// The QR code of the running server's address (made again when it changes).
    pub(super) fn ensure_qr(&mut self) {
        let Some(url) = self.runtime.url() else {
            self.qr = None;
            self.qr_for.clear();
            return;
        };
        if url != self.qr_for {
            self.qr = super::qr::image(&url);
            self.qr_for = url;
        }
    }

    /// Starts the server, or stops it (stopping runs off the UI thread: it may
    /// wait for an open request).
    pub(super) fn toggle_server(&mut self, cx: &mut Context<Self>) {
        if self.runtime.is_running() {
            let rt = self.runtime.clone();
            self.stopping = true;
            self.notice = Some(t!("Stopping...").to_string());
            cx.spawn(async move |this, cx| {
                cx.background_executor().spawn(async move { rt.stop() }).await;
                let _ = this.update(cx, |v, cx| {
                    v.stopping = false;
                    v.notice = Some(t!("Server stopped").to_string());
                    v.qr = None;
                    v.qr_for.clear();
                    cx.notify();
                });
            })
            .detach();
        } else {
            match self.runtime.start() {
                Ok(()) => {
                    self.error = None;
                    self.notice = Some(t!("Server started").to_string());
                    self.ensure_qr();
                }
                Err(e) => self.error = Some(e),
            }
        }
        cx.notify();
    }

    /// Looks for share servers on the network (the scan is blocking, so it
    /// runs on a background thread).
    pub(super) fn scan(&mut self, cx: &mut Context<Self>) {
        if self.scanning {
            return;
        }
        self.scanning = true;
        let rt = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().spawn(async move { rt.scan_devices(Duration::from_secs(2)) }).await;
            let _ = this.update(cx, |v, cx| {
                v.devices = v.runtime.devices();
                v.scanning = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The settings dialog (the app's own prompt, with our form in it).
    pub(super) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = cx.new(|cx| forms::SettingsForm::new(&self.prefs, window, cx));
        let body = forms::body(
            form.clone(),
            |f, window, cx| f.has_keys(window, cx),
            |f, first, window, cx| f.enter(first, window, cx),
        );
        let runtime = self.runtime.clone();
        let me = cx.entity().downgrade();
        let save = Button::new(t!("Save"), Kind::Primary, move |_, _, cx| {
            let prefs = form.read(cx).values(cx)?;
            runtime.save_prefs(prefs).map_err(|e| e.to_string())?;
            let _ = me.update(cx, |v, cx| {
                v.prefs = v.runtime.prefs();
                v.error = None;
                v.notice = Some(t!("Settings saved").to_string());
                cx.notify();
            });
            Ok(())
        });
        prompt::show_form(
            t!("Web Share settings"),
            Some(t!("Changes apply the next time the server starts.").to_string()),
            body,
            vec![save, Button::cancel()],
            window,
            cx,
        );
    }

    /// Adds one folder to the shared list (the first one leaves the drives out).
    pub(super) fn add_root(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = futures::channel::oneshot::channel::<Option<std::path::PathBuf>>();
        rf_win::sta::run(move |owner| {
            let _ = tx.send(rf_win::dialogs::pick(owner, t!("Choose the folder to share"), rf_win::dialogs::Pick::Folder));
        });
        cx.spawn(async move |this, cx| {
            let Ok(Some(path)) = rx.await else { return };
            let _ = this.update(cx, |v, cx| {
                let mut prefs = v.prefs.clone();
                prefs.add_root(path);
                match v.runtime.save_prefs(prefs) {
                    Ok(()) => {
                        v.prefs = v.runtime.prefs();
                        v.notice = Some(t!("Settings saved").to_string());
                        v.error = None;
                    }
                    Err(e) => v.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Back to the whole computer.
    pub(super) fn reset_roots(&mut self, cx: &mut Context<Self>) {
        let mut prefs = self.prefs.clone();
        prefs.reset_roots();
        self.apply_prefs(prefs, cx);
    }

    /// Takes one folder out of the list (the drives of "whole computer" are
    /// not a list: there is nothing to take out).
    pub(super) fn remove_root(&mut self, index: usize, cx: &mut Context<Self>) {
        let mut prefs = self.prefs.clone();
        if index < prefs.roots.len() {
            prefs.roots.remove(index);
        }
        self.apply_prefs(prefs, cx);
    }

    /// Saves the preferences and reads them back, or shows why not.
    fn apply_prefs(&mut self, prefs: Prefs, cx: &mut Context<Self>) {
        match self.runtime.save_prefs(prefs) {
            Ok(()) => {
                self.prefs = self.runtime.prefs();
                self.notice = Some(t!("Settings saved").to_string());
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        cx.notify();
    }

    /// The address of the running server (for the devices card's button).
    pub(super) fn running_address(&self) -> Option<String> {
        self.runtime.url()
    }

    /// The QR code of Link's pairing text (made again when the code changes).
    pub(super) fn ensure_link_qr(&mut self) {
        if !self.link.is_running() {
            self.link_qr = None;
            self.link_qr_for.clear();
            return;
        }
        let payload = self.link.payload();
        if payload != self.link_qr_for {
            self.link_qr = super::qr::image(&payload);
            self.link_qr_for = payload;
        }
    }

    /// Starts or stops Shadow Link's listener.
    pub(super) fn toggle_link(&mut self, cx: &mut Context<Self>) {
        if self.link.is_running() {
            self.link.stop();
        } else if let Err(e) = self.link.start() {
            self.error = Some(e);
        }
        self.ensure_link_qr();
        cx.notify();
    }

    pub(super) fn new_link_code(&mut self, cx: &mut Context<Self>) {
        self.link.new_code();
        self.ensure_link_qr();
        cx.notify();
    }

    pub(super) fn approve_link(&mut self, approved: bool, cx: &mut Context<Self>) {
        self.link.decide(approved);
        cx.notify();
    }

    pub(super) fn remove_trusted(&mut self, key: &str, cx: &mut Context<Self>) {
        self.link.remove(key);
        self.seen_trusted = self.link.trusted().len();
        cx.notify();
    }
}

impl Render for ServicesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        match self.service.as_str() {
            "link" => {
                self.ensure_link_qr();
                link_page::render(self, &p, cx)
            }
            _ => {
                self.ensure_qr();
                v_flex()
                    .size_full()
                    .text_color(p.text)
                    .child(header::render(self, &p, cx))
                    .child(div().h(px(1.)).bg(p.divider))
                    .child(share_page::render(self, &p, cx))
                    .into_any_element()
            }
        }
    }
}
