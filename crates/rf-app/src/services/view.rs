//! The Services page: Web Share's server controls, the devices running it on
//! this network, and browsing one of them. The page is a `Location::Service`
//! tab, drawn by `FolderView` like HyperDownload's page is.
//!
//! The server and the discovery live in [`runtime`] (a global), so this view
//! may come and go without stopping a running server.

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::component::v_flex;
use gpui_kit::*;
use rf_services::Device;
use rf_services::client::RemoteClient;
use rf_services::fs::Entry;

use crate::prompt::{self, Button, Kind};
use crate::t;
use crate::theme::Palette;

use super::{devices, forms, header, remote, runtime};

/// One device being browsed, and what its server said.
pub struct RemoteSession {
    pub client: RemoteClient,
    pub device: Device,
    /// Path on the device, `/`-separated, empty for its root.
    pub path: String,
    pub entries: Vec<Entry>,
    pub loading: bool,
    pub error: Option<String>,
}

pub struct ServicesView {
    pub(super) service: String,
    pub(super) runtime: runtime::ServicesRuntime,
    pub(super) devices: Vec<Device>,
    /// Signed-in devices of this app run (in memory only).
    pub(super) sessions: HashMap<String, (String, String)>,
    pub(super) remote: Option<RemoteSession>,
    pub(super) notice: Option<String>,
    pub(super) error: Option<String>,
    pub(super) stopping: bool,
    _tick: Task<()>,
}

impl ServicesView {
    pub fn new(service: String, cx: &mut Context<Self>) -> Self {
        let runtime = runtime::runtime().clone();
        let devices = runtime.devices();
        let tick = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let Ok(()) = this.update(cx, |v, cx| {
                let now = v.runtime.devices();
                if now != v.devices {
                    v.devices = now;
                    cx.notify();
                }
            }) else {
                break;
            };
        });
        Self {
            service,
            runtime,
            devices,
            sessions: HashMap::new(),
            remote: None,
            notice: None,
            error: None,
            stopping: false,
            _tick: tick,
        }
    }

    /// The id of a service as the page's title shows it.
    pub fn display_name(id: &str) -> String {
        match id {
            "web-share" => t!("Web Share").to_string(),
            other => other.to_string(),
        }
    }

    /// The service this page is on (`"web-share"` for now).
    pub fn service_id(&self) -> &str {
        &self.service
    }

    /// Starts the server, or stops it (stopping runs off the UI thread: it may
    /// wait for an open download).
    pub(super) fn toggle_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.runtime.is_running() {
            let rt = self.runtime.clone();
            self.stopping = true;
            self.notice = Some(t!("Stopping...").to_string());
            cx.spawn(async move |this, cx| {
                cx.background_executor().spawn(async move { rt.stop() }).await;
                let _ = this.update(cx, |v, cx| {
                    v.stopping = false;
                    v.notice = Some(t!("Server stopped").to_string());
                    cx.notify();
                });
            })
            .detach();
        } else if self.runtime.config().ready().is_err() {
            self.open_settings(window, cx);
        } else {
            match self.runtime.start() {
                Ok(()) => {
                    self.error = None;
                    self.notice = Some(t!("Server started").to_string());
                }
                Err(e) => self.error = Some(e.to_string()),
            }
        }
        cx.notify();
    }

    /// The settings dialog (the app's own prompt, with our form in it).
    pub(super) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let config = self.runtime.config();
        let form = cx.new(|cx| forms::SettingsForm::new(&config, window, cx));
        let body = forms::body(
            form.clone(),
            |f, window, cx| f.has_keys(window, cx),
            |f, first, window, cx| f.enter(first, window, cx),
        );
        let runtime = self.runtime.clone();
        let me = cx.entity().downgrade();
        let save = Button::new(t!("Save"), Kind::Primary, move |_, _, cx| {
            let config = form.read(cx).config(cx)?;
            runtime.save_config(config).map_err(|e| e.to_string())?;
            let _ = me.update(cx, |v, cx| {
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

    /// A device row was clicked: straight in when it is open, the sign-in first when it is protected.
    pub(super) fn connect(&mut self, device: Device, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((user, password)) = self.sessions.get(&device.id).cloned() {
            self.open_device(device, Some((user, password)), cx);
        } else if device.auth {
            self.ask_auth(device, window, cx);
        } else {
            self.open_device(device, None, cx);
        }
    }

    fn ask_auth(&mut self, device: Device, window: &mut Window, cx: &mut Context<Self>) {
        let form = cx.new(|cx| forms::AuthForm::new(&device.name, window, cx));
        let body = forms::body(
            form.clone(),
            |f, window, cx| f.has_keys(window, cx),
            |f, first, window, cx| f.enter(first, window, cx),
        );
        let me = cx.entity().downgrade();
        let target = device.clone();
        let ok = Button::new(t!("Sign in"), Kind::Primary, move |_, _, cx| {
            let (user, password) = form.read(cx).values(cx);
            if user.is_empty() || password.is_empty() {
                return Err(t!("A user name and a password are needed").to_string());
            }
            let _ = me.update(cx, |v, cx| {
                v.sessions.insert(target.id.clone(), (user, password));
                let auth = v.sessions.get(&target.id).cloned();
                v.open_device(target.clone(), auth, cx);
                cx.notify();
            });
            Ok(())
        });
        prompt::show_form(
            format!("{}: {}", t!("Sign in"), device.name),
            Some(t!("{device} asks for a user name and password.").replace("{device}", &device.name)),
            body,
            vec![ok, Button::cancel()],
            window,
            cx,
        );
    }

    fn open_device(&mut self, device: Device, auth: Option<(String, String)>, cx: &mut Context<Self>) {
        let Some(base) = device.http_base() else {
            self.error = Some(t!("This device has no address").to_string());
            return;
        };
        let mut client = RemoteClient::new(base);
        if let Some((user, password)) = auth {
            client = client.with_auth(user, password);
        }
        self.remote = Some(RemoteSession { client, device, path: String::new(), entries: Vec::new(), loading: true, error: None });
        self.notice = None;
        self.error = None;
        self.load_remote(cx);
    }

    pub(super) fn load_remote(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.remote.as_ref() else { return };
        let (client, path) = (session.client.clone(), session.path.clone());
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { client.list(&path) }).await;
            let _ = this.update(cx, |v, cx| {
                if let Some(session) = &mut v.remote {
                    session.loading = false;
                    match result {
                        Ok(rows) => {
                            session.entries = rows;
                            session.error = None;
                        }
                        Err(e) => session.error = Some(e.to_string()),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Goes into one folder of the open device.
    pub(super) fn go_remote(&mut self, path: String, cx: &mut Context<Self>) {
        if let Some(session) = &mut self.remote {
            session.path = path;
            session.loading = true;
            session.error = None;
        }
        self.load_remote(cx);
    }

    /// Downloads one file of the open device into the Downloads folder.
    pub(super) fn download(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(session) = self.remote.as_ref() else { return };
        let path = if session.path.is_empty() { name } else { format!("{}/{}", session.path, name) };
        let client = session.client.clone();
        let dir = dirs::download_dir().unwrap_or_else(|| std::path::PathBuf::from("."));
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { client.download(&path, &dir) }).await;
            let _ = this.update(cx, |v, cx| {
                match result {
                    Ok(path) => v.notice = Some(t!("Downloaded to {path}").replace("{path}", &path.display().to_string())),
                    Err(e) => v.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks for one file and sends it into the folder open on the device.
    pub(super) fn upload(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.remote.as_ref() else { return };
        let (client, dir) = (session.client.clone(), session.path.clone());
        let (tx, rx) = futures::channel::oneshot::channel::<Option<std::path::PathBuf>>();
        rf_win::sta::run(move |owner| {
            let _ = tx.send(rf_win::dialogs::pick(owner, t!("Choose a file to upload"), rf_win::dialogs::Pick::File { filters: &[] }));
        });
        cx.spawn(async move |this, cx| {
            let Ok(Some(file)) = rx.await else { return };
            let result = cx.background_executor().spawn(async move { client.upload(&dir, &file) }).await;
            let _ = this.update(cx, |v, cx| {
                match result {
                    Ok(path) => {
                        v.notice = Some(t!("Uploaded to {path}").replace("{path}", &path));
                        v.error = None;
                    }
                    Err(e) => v.error = Some(e.to_string()),
                }
                v.load_remote(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Back to the devices list (and forget the sign-in of that device).
    pub(super) fn sign_out(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = &self.remote {
            self.sessions.remove(&session.device.id);
        }
        self.remote = None;
        cx.notify();
    }

    pub(super) fn back_to_devices(&mut self, cx: &mut Context<Self>) {
        self.remote = None;
        cx.notify();
    }
}

impl Render for ServicesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let body = if self.remote.is_some() { remote::render(self, &p, cx) } else { devices::render(self, &p, cx) };
        v_flex().size_full().text_color(p.text).child(header::render(self, &p, cx)).child(div().h(px(1.)).bg(p.divider)).child(body)
    }
}
