//! The Services page: Web Share's server controls, its shared folders, its QR
//! code and the devices running it on this network. The page is a
//! `Location::Service` tab, drawn by `FolderView` like HyperDownload's page is.
//!
//! The server lives in [`runtime`] (a process-wide static), so this view may
//! come and go without stopping a running server.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::input::InputState;
use gpui_kit::component::v_flex;
use gpui_kit::*;
use share_core::discovery::DiscoveredServer;

use crate::prompt::{self, Button, Kind};
use crate::t;
use crate::theme::Palette;

use super::remote_page::RemoteShare;
use super::runtime::{self, Prefs, ShareRuntime};
use super::share_client::ShareClient;
use super::{
    azkar_island, azkar_page, azkar_runtime, device_sync_page, device_sync_runtime, docfetcher_page, forms, header, mount, remote_page, share_page, sync, sync_page,
    sync_runtime, system_forms, system_page, system_runtime,
};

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
    seen_approvals: usize,
    /// The device being browsed from inside the app, and the sign-ins of this run.
    pub(super) remote: Option<RemoteShare>,
    share_sessions: HashMap<String, String>,
    /// The folder syncs set up (sync.toml), and the one running now.
    pub(super) sync_setups: Vec<sync::SyncSetup>,
    pub(super) syncing: Option<String>,
    /// The System service: its runtime and the reading the page draws.
    pub(super) system: system_runtime::SystemRuntime,
    pub(super) system_snap: rf_sysmon::Snapshot,
    /// What the last "programs on the network" scan found.
    pub(super) system_apps: Vec<rf_sysmon::apps::AppConn>,
    pub(super) apps_scanning: bool,
    /// The Azkar service: its runtime, the store the page draws, and the routine
    /// running now (its id and the index of its item).
    pub(super) azkar: azkar_runtime::AzkarRuntime,
    pub(super) azkar_store: rf_azkar::Store,
    pub(super) current: Option<(String, usize)>,
    /// The Azkar page's search box (made on its first draw: an input needs a window).
    pub(super) azkar_search: Option<Entity<InputState>>,
    /// DocFetcher free text inputs (search query, size filter, path filter).
    pub(super) df_search: Option<Entity<InputState>>,
    pub(super) df_size: Option<Entity<InputState>>,
    pub(super) df_path: Option<Entity<InputState>>,
    /// The folder-sync service: its runtime, the jobs and states the page
    /// draws, and the job whose log is open.
    pub(super) sync: sync_runtime::SyncRuntime,
    pub(super) sync_jobs: Vec<rf_sync::Job>,
    pub(super) sync_states: HashMap<String, sync_runtime::RunState>,
    pub(super) sync_log_open: Option<String>,
    /// Device Sync: its runtime and what the page last read from it.
    pub(super) device_sync: device_sync_runtime::DeviceSyncRuntime,
    pub(super) device_sync_ui: device_sync_page::DeviceSyncUi,
    _watch: Task<()>,
}

impl ServicesView {
    pub fn new(service: String, cx: &mut Context<Self>) -> Self {
        let runtime = runtime::runtime().clone();
        let prefs = runtime.prefs();
        let devices = runtime.devices();
        let scanned = runtime.scanned();
        let seen_approvals = runtime.pending_devices().len();
        // A pairing request comes from the listener thread (not from a click), so the page
        // looks again a few times a second while it exists, and draws only when something changed.
        let watch = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let Ok(()) = this.update(cx, |v, cx| {
                let mut changed = false;
                let approvals = v.runtime.pending_devices().len();
                if v.service == "system" {
                    let snap = v.system.sample();
                    if snap != v.system_snap {
                        v.system_snap = snap;
                        changed = true;
                    }
                }
                // The sync runs happen on the runtime's threads: this reads what changed twice a second.
                if v.service == "sync" {
                    let jobs = v.sync.jobs();
                    let states = v.sync.states();
                    if jobs != v.sync_jobs || states != v.sync_states {
                        v.sync_jobs = jobs;
                        v.sync_states = states;
                        changed = true;
                    }
                }
                // Device Sync's server, pairings and clipboard arrive on their
                // own threads: this reads them twice a second, and puts a
                // received text in the clipboard when the page's switch is on.
                if v.service == "device-sync" && device_sync_page::refresh(v, cx) {
                    changed = true;
                }
                // (with the reminder island running it shows the due ones: this notice would mark them fired first and take them from it)
                if v.service == "azkar" && !azkar_island::started(cx) {
                    let now = azkar_runtime::now_minutes();
                    for (target, name) in v.azkar.due(now) {
                        v.azkar.mark_fired(&target, now);
                        v.notice = Some(format!("{}: {name}", t!("Reminder")));
                        changed = true;
                    }
                }
                if approvals != v.seen_approvals {
                    v.seen_approvals = approvals;
                    changed = true;
                }
                if changed {
                    cx.notify();
                }
            }) else {
                break;
            };
        });
        let azkar = azkar_runtime::runtime().clone();
        let azkar_store = azkar.store();
        // Making the runtime starts the sync scheduler (once for the app run).
        let sync = sync_runtime::runtime().clone();
        let sync_jobs = sync.jobs();
        let sync_states = sync.states();
        // Device Sync keeps its server and connections for the whole app run too.
        let device_sync = device_sync_runtime::runtime().clone();
        let device_sync_ui = device_sync_page::DeviceSyncUi::read(&device_sync);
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
            seen_approvals,
            remote: None,
            share_sessions: HashMap::new(),
            sync_setups: sync::load_setups(),
            syncing: None,
            system: system_runtime::runtime().clone(),
            system_snap: system_runtime::runtime().snapshot(),
            system_apps: Vec::new(),
            apps_scanning: false,
            azkar,
            azkar_store,
            current: None,
            azkar_search: None,
            df_search: None,
            df_size: None,
            df_path: None,
            sync,
            sync_jobs,
            sync_states,
            sync_log_open: None,
            device_sync,
            device_sync_ui,
            _watch: watch,
        };
        // Opening Device Sync starts its discovery and, when the setting says
        // so, its server: from a task, never in the middle of a draw.
        if view.service == "device-sync" {
            view.device_sync_open(cx);
            // A device picked before this page existed (the sidebar, or the
            // last run) opens its screen now.
            view.device_sync_follow_selection(cx);
        }
        view.ensure_qr();
        if !scanned {
            view.scan(cx);
        }
        view
    }

    /// The id of a service as the page's title shows it.
    pub fn display_name(id: &str) -> String {
        match id {
            "web-share" => t!("Web Share").to_string(),
            "system" => t!("System").to_string(),
            "azkar" => t!("Azkar").to_string(),
            "sync" => t!("Sync").to_string(),
            "device-sync" => t!("Device Sync").to_string(),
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
        log::info!("services: opening the Web Share settings");
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let body = forms::body(self.prefs.clone(), slot.clone());
        let runtime = self.runtime.clone();
        let me = cx.entity().downgrade();
        let save = Button::new(t!("Save"), Kind::Primary, move |_, _, cx| {
            let Some(form) = slot.borrow().clone() else { return Ok(()) };
            let (prefs, start_windows) = {
                let form = form.read(cx);
                (form.values(cx)?, form.start_with_windows())
            };
            runtime.save_prefs(prefs).map_err(|e| e.to_string())?;
            // The Windows start-up entry is the one Settings shows: written off this thread (it runs schtasks).
            if start_windows != rf_win::dialogs::starts_with_windows() {
                match std::env::current_exe().map(|e| rf_win::package::launch_path(&e)) {
                    Ok(exe) => {
                        std::thread::spawn(move || {
                            if let Err(e) = rf_win::dialogs::set_start_with_windows(&exe, start_windows) {
                                log::warn!("web share: start with Windows: {e}");
                            }
                        });
                    }
                    Err(e) => log::warn!("web share: the app's path: {e}"),
                }
            }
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

    /// Asks for a device's address and opens it (the "Add device" button).
    pub(super) fn add_device_by_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        prompt::show(
            t!("Connect to a device"),
            Some(t!("The address the other device shows (for example 192.168.1.100:8080).").to_string()),
            Some((String::new(), "192.168.1.100:8080".to_string())),
            vec![
                Button::new(t!("Connect"), Kind::Primary, move |text, _, cx| {
                    let device = super::share_client::parse_address(&text.unwrap_or_default())?;
                    let _ = me.update(cx, |v, cx| v.open_device(device, cx));
                    Ok(())
                }),
                Button::cancel(),
            ],
            window,
            cx,
        );
    }

    /// Maps the running server as a Windows drive over WebDAV (every file
    /// operation then works on it), off the UI thread.
    pub(super) fn mount_drive(&mut self, cx: &mut Context<Self>) {
        let Some(url) = self.runtime.url() else { return };
        let password = (!self.prefs.password.is_empty()).then(|| self.prefs.password.clone());
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { mount::mount(&url, password.as_deref().map(|_| "rustyfiles"), password.as_deref()) }).await;
            let _ = this.update(cx, |v, cx| {
                match result {
                    Ok(drive) => {
                        v.notice = Some(format!("{} {drive}", t!("Mounted as")));
                        v.error = None;
                        crate::workspace::refresh_places_everywhere(cx);
                    }
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Removes the mapped drive.
    pub(super) fn unmount_drive(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { mount::unmount() }).await;
            let _ = this.update(cx, |v, cx| {
                match result {
                    Ok(()) => {
                        v.notice = Some(t!("Drive unmounted").to_string());
                        v.error = None;
                        crate::workspace::refresh_places_everywhere(cx);
                    }
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Signs one device out of the running server.
    pub(super) fn revoke_session(&mut self, id: String, cx: &mut Context<Self>) {
        self.runtime.revoke_session(&id);
        cx.notify();
    }

    pub(super) fn clear_sessions(&mut self, cx: &mut Context<Self>) {
        let n = self.runtime.clear_sessions();
        self.notice = Some(format!("{} ({n})", t!("Signed out")));
        cx.notify();
    }

    pub(super) fn clear_audit(&mut self, cx: &mut Context<Self>) {
        self.runtime.clear_audit();
        cx.notify();
    }

    /// Lets a waiting device in (the approval mode).
    pub(super) fn approve_device(&mut self, id: String, cx: &mut Context<Self>) {
        self.runtime.approve_device(&id);
        cx.notify();
    }

    pub(super) fn deny_device(&mut self, id: String, cx: &mut Context<Self>) {
        self.runtime.deny_device(&id);
        cx.notify();
    }

    /// Forgets a device the approval mode trusted.
    pub(super) fn revoke_device(&mut self, id: String, cx: &mut Context<Self>) {
        self.runtime.revoke_device(&id);
        cx.notify();
    }

    /// The options of a new sync (from the remote page), then the local folder.
    pub(super) fn new_sync_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let direction = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let conflict = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let delete = std::rc::Rc::new(std::cell::Cell::new(false));
        let (d, c, del) = (direction.clone(), conflict.clone(), delete.clone());
        let me = cx.entity().downgrade();
        prompt::show_with_checks(
            t!("New sync"),
            Some(t!("The local folder is asked for next.").to_string()),
            vec![
                prompt::Choice { label: t!("Direction").into(), options: vec![t!("Both").into(), t!("Push").into(), t!("Pull").into()], selected: d },
                prompt::Choice { label: t!("On a conflict").into(), options: vec![t!("The newer wins").into(), t!("Skip").into()], selected: c },
            ],
            vec![prompt::Check { label: t!("Delete files missing on one side").into(), note: "".into(), on: del }],
            vec![
                Button::new(t!("Create"), Kind::Primary, move |_, _, cx| {
                    let direction = match direction.get() {
                        1 => sync::Direction::Push,
                        2 => sync::Direction::Pull,
                        _ => sync::Direction::Both,
                    };
                    let conflict = if conflict.get() == 1 { sync::Conflict::Skip } else { sync::Conflict::NewerWins };
                    let delete_missing = delete.get();
                    let _ = me.update(cx, |v, cx| v.create_sync(direction, conflict, delete_missing, cx));
                    Ok(())
                }),
                Button::cancel(),
            ],
            None,
            window,
            cx,
        );
    }

    /// Asks for the local folder (the native dialog) and saves the setup.
    fn create_sync(&mut self, direction: sync::Direction, conflict: sync::Conflict, delete_missing: bool, cx: &mut Context<Self>) {
        let Some(session) = self.remote.as_ref() else { return };
        let (remote_base, remote_root, remote_path) = (session.client.base().to_string(), session.root.clone(), session.path.clone());
        let (tx, rx) = futures::channel::oneshot::channel::<Option<std::path::PathBuf>>();
        rf_win::sta::run(move |owner| {
            let _ = tx.send(rf_win::dialogs::pick(owner, t!("Choose the folder to sync"), rf_win::dialogs::Pick::Folder));
        });
        cx.spawn(async move |this, cx| {
            let Ok(Some(local)) = rx.await else { return };
            let setup = sync::SyncSetup {
                local,
                remote_base,
                remote_root,
                remote_path,
                direction,
                conflict,
                delete_missing,
                exclusions: sync::default_exclusions(),
            };
            let _ = this.update(cx, |v, cx| {
                let mut setups = v.sync_setups.clone();
                setups.push(setup);
                match sync::save_setups(&setups) {
                    Ok(()) => {
                        v.sync_setups = setups;
                        v.notice = Some(t!("Sync saved").to_string());
                        v.error = None;
                    }
                    Err(e) => v.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Runs one saved sync in the background (its plan is read from both sides first).
    pub(super) fn run_sync(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(setup) = self.sync_setups.get(index).cloned() else { return };
        let label = setup.label();
        self.syncing = Some(label.clone());
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move {
                let client = ShareClient::new(&setup.remote_base);
                let local = sync::scan_local(&setup.local, &setup.exclusions, 20000)?;
                let remote = sync::scan_remote(&client, &setup.remote_root, &setup.remote_path, &setup.exclusions, 20000)?;
                let plan = sync::plan(&local, &remote, &setup);
                let n = plan.actions.len();
                let report = if plan.is_empty() {
                    sync::Report { conflicts: plan.conflicts.clone(), ..Default::default() }
                } else {
                    sync::run(&client, &setup, &plan, |_| {})
                };
                Ok::<_, String>((n, report))
            }).await;
            let _ = this.update(cx, |v, cx| {
                match result {
                    Ok((n, report)) => v.notice = Some(format!("{label}: {n} {} · {}", t!("actions"), report.summary())),
                    Err(e) => v.error = Some(format!("{label}: {e}")),
                }
                v.syncing = None;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Removes one saved sync.
    pub(super) fn remove_sync(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.sync_setups.len() {
            self.sync_setups.remove(index);
            if let Err(e) = sync::save_setups(&self.sync_setups) {
                self.error = Some(e.to_string());
            }
        }
        cx.notify();
    }

    /// Asks Windows for the network permission of this exe (a UAC prompt): the
    /// Share page calls it when another device cannot connect.
    pub(super) fn request_firewall(&mut self, cx: &mut Context<Self>) {
        let exe = std::env::current_exe().unwrap_or_default();
        match super::firewall::request(&exe) {
            Ok(()) => self.notice = Some(t!("Windows asked for permission: allow it in its window.").to_string()),
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }

    /// The System service's settings dialog.
    pub(super) fn open_system_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prefs = self.system.prefs();
        let interfaces = self.system.interfaces();
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let body = system_forms::body(prefs, interfaces, slot.clone());
        let runtime = self.system.clone();
        let me = cx.entity().downgrade();
        let save = Button::new(t!("Save"), Kind::Primary, move |_, _, cx| {
            let Some(form) = slot.borrow().clone() else { return Ok(()) };
            let prefs = form.read(cx).values(cx)?;
            runtime.save_prefs(prefs).map_err(|e| e.to_string())?;
            let _ = me.update(cx, |v, cx| {
                v.notice = Some(t!("Settings saved").to_string());
                v.error = None;
                cx.notify();
            });
            Ok(())
        });
        prompt::show_form(t!("System settings"), None, body, vec![save, Button::cancel()], window, cx);
    }

    /// Starts the month's quota counters over.
    pub(super) fn reset_system_usage(&mut self, cx: &mut Context<Self>) {
        self.system.reset_usage();
        self.notice = Some(t!("Quota reset").to_string());
        cx.notify();
    }

    /// Lists the programs with open connections (off the UI thread).
    pub(super) fn scan_apps(&mut self, cx: &mut Context<Self>) {
        if self.apps_scanning {
            return;
        }
        self.apps_scanning = true;
        cx.spawn(async move |this, cx| {
            let apps = cx.background_executor().spawn(async { rf_sysmon::apps::connections() }).await;
            let _ = this.update(cx, |v, cx| {
                v.system_apps = apps;
                v.apps_scanning = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Puts the live strip on the taskbar, or takes it away.
    pub(super) fn toggle_system_widget(&mut self, cx: &mut Context<Self>) {
        let mut prefs = self.system.prefs();
        prefs.widget = !prefs.widget;
        let _ = self.system.save_prefs(prefs.clone());
        if prefs.widget {
            super::system_widget::SystemWidget::open(cx);
        } else {
            super::system_widget::SystemWidget::close(cx);
        }
        cx.notify();
    }

    /// Adds the tray icon (it stays until the app closes: Windows has no text there, only the hover tip).
    pub(super) fn show_system_tray(&mut self, cx: &mut Context<Self>) {
        let mut prefs = self.system.prefs();
        prefs.tray = true;
        let _ = self.system.save_prefs(prefs);
        super::system_tray::start();
        cx.notify();
    }

    /// The "limit a program" dialog: a rate first, then the program.
    pub(super) fn limit_program(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        prompt::show(
            t!("Network limit per program"),
            Some(t!("KB/s outbound (an administrator is needed)").to_string()),
            Some((String::new(), "1024".to_string())),
            vec![
                Button::new(t!("Apply"), Kind::Primary, move |text, _, cx| {
                    let kbps: u64 = text.unwrap_or_default().trim().parse().map_err(|_| t!("A number of KB/s is needed").to_string())?;
                    let _ = me.update(cx, |v, cx| v.pick_program(kbps, cx));
                    Ok(())
                }),
                Button::cancel(),
            ],
            window,
            cx,
        );
    }

    /// Picks the program and applies (or, without an administrator, copies) the QoS
    /// policy that throttles what it sends.
    fn pick_program(&mut self, kbps: u64, cx: &mut Context<Self>) {
        let (tx, rx) = futures::channel::oneshot::channel::<Option<std::path::PathBuf>>();
        rf_win::sta::run(move |owner| {
            let _ = tx.send(rf_win::dialogs::pick(owner, t!("Choose the program"), rf_win::dialogs::Pick::File { filters: &[] }));
        });
        cx.spawn(async move |this, cx| {
            let Ok(Some(exe)) = rx.await else { return };
            let command = rf_sysmon::limit::apply_command(&exe, kbps);
            if !elevated() {
                let _ = this.update(cx, |v, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
                    v.notice = Some(t!("Copied to the clipboard: run it in an administrator PowerShell.").to_string());
                    v.error = None;
                    cx.notify();
                });
                return;
            }
            let output = cx.background_executor().spawn(async move { run_powershell(&command) }).await;
            let _ = this.update(cx, |v, cx| {
                match output {
                    Ok(text) => v.notice = Some(if text.trim().is_empty() { t!("Done").to_string() } else { text.trim().to_string() }),
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The root the remote browser is on (the breadcrumb's first crumb).
    pub(super) fn remote_root(&self) -> String {
        self.remote.as_ref().map(|s| s.root.clone()).unwrap_or_default()
    }

    /// Opens one discovered device in the app (its page is read through `share_client`).
    pub(super) fn open_device(&mut self, device: DiscoveredServer, cx: &mut Context<Self>) {
        let client = ShareClient::new(&device.url());
        self.remote = Some(RemoteShare {
            client,
            device,
            info: Default::default(),
            roots: Vec::new(),
            root: String::new(),
            path: String::new(),
            at_roots: true,
            entries: Vec::new(),
            loading: true,
            error: None,
        });
        self.load_remote_info(cx);
    }

    fn load_remote_info(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.remote.as_ref().map(|s| s.client.clone()) else { return };
        cx.spawn(async move |this, cx| {
            let (client, info) = cx.background_executor().spawn(async move {
                let mut client = client;
                let info = client.probe();
                (client, info)
            }).await;
            let _ = this.update(cx, |v, cx| {
                if let Some(s) = &mut v.remote {
                    s.client = client;
                }
                let device = v.remote.as_ref().map(|s| s.device.name.clone()).unwrap_or_default();
                let cached = v.share_sessions.get(&device).cloned();
                match info {
                    Ok(info) => {
                        let needs_sign_in = !info.open;
                        if let Some(s) = &mut v.remote {
                            s.info = info;
                            s.loading = false;
                        }
                        if needs_sign_in {
                            if let Some(password) = cached {
                                v.remote_login(password, cx);
                            }
                        } else {
                            v.load_remote_roots(cx);
                        }
                    }
                    Err(e) => {
                        if let Some(s) = &mut v.remote {
                            s.loading = false;
                            s.error = Some(e);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The password dialog of a device that asks for one.
    pub(super) fn ask_share_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(device) = self.remote.as_ref().map(|s| s.device.name.clone()) else { return };
        let me = cx.entity().downgrade();
        prompt::show_secret(
            format!("{}: {device}", t!("Password")),
            Some(t!("This device asks for its password.").to_string()),
            t!("Password").to_string(),
            vec![
                Button::new(t!("Sign in"), Kind::Primary, move |text, _, cx| {
                    let password = text.unwrap_or_default();
                    if password.is_empty() {
                        return Err(t!("A password is needed").to_string());
                    }
                    let _ = me.update(cx, |v, cx| {
                        let name = v.remote.as_ref().map(|s| s.device.name.clone()).unwrap_or_default();
                        v.share_sessions.insert(name, password.clone());
                        v.remote_login(password, cx);
                    });
                    Ok(())
                }),
                Button::cancel(),
            ],
            window,
            cx,
        );
    }

    fn remote_login(&mut self, password: String, cx: &mut Context<Self>) {
        let Some(client) = self.remote.as_ref().map(|s| s.client.clone()) else { return };
        if let Some(s) = &mut self.remote {
            s.loading = true;
            s.error = None;
        }
        cx.spawn(async move |this, cx| {
            let (client, result) = cx.background_executor().spawn(async move {
                let mut client = client;
                let result = client.login(&password);
                (client, result)
            }).await;
            let _ = this.update(cx, |v, cx| {
                if let Some(s) = &mut v.remote {
                    s.client = client;
                    s.loading = false;
                    s.error = result.err();
                }
                if v.remote.as_ref().is_some_and(|s| s.error.is_none()) {
                    v.load_remote_roots(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_remote_roots(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.remote.as_ref().map(|s| s.client.clone()) else { return };
        if let Some(s) = &mut self.remote {
            s.loading = true;
        }
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { client.roots() }).await;
            let _ = this.update(cx, |v, cx| {
                if let Some(s) = &mut v.remote {
                    s.loading = false;
                    match result {
                        Ok(roots) => {
                            s.roots = roots;
                            // Never enter the first root by itself: the root list is the way in.
                            if s.root.is_empty() {
                                s.entries.clear();
                            }
                        }
                        Err(e) => s.error = Some(e),
                    }
                }
                let (root, path, at_roots) = v.remote.as_ref().map(|s| (s.root.clone(), s.path.clone(), s.at_roots)).unwrap_or_default();
                if root.is_empty() || at_roots {
                    cx.notify();
                } else {
                    v.remote_refresh(root, path, cx);
                }
            });
        })
        .detach();
    }

    /// One folder of the open device.
    pub(super) fn remote_go(&mut self, root: String, path: String, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.remote {
            s.root = root.clone();
            s.path = path.clone();
            s.at_roots = false;
        }
        self.remote_refresh(root, path, cx);
    }

    /// Back to the device's root list: the root and the path stay, so entering
    /// that root again resumes where the user was.
    pub(super) fn remote_roots(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.remote {
            s.at_roots = true;
        }
        cx.notify();
    }

    /// A root chip: enters it, or resumes the kept path of the same root.
    pub(super) fn remote_enter_root(&mut self, id: String, cx: &mut Context<Self>) {
        let path = match &self.remote {
            Some(s) if s.root == id => s.path.clone(),
            _ => String::new(),
        };
        self.remote_go(id, path, cx);
    }

    fn remote_refresh(&mut self, root: String, path: String, cx: &mut Context<Self>) {
        let Some(client) = self.remote.as_ref().map(|s| s.client.clone()) else { return };
        if let Some(s) = &mut self.remote {
            s.loading = true;
            s.error = None;
        }
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { client.list(&root, &path) }).await;
            let _ = this.update(cx, |v, cx| {
                if let Some(s) = &mut v.remote {
                    s.loading = false;
                    match result {
                        Ok(entries) => s.entries = entries,
                        Err(e) => s.error = Some(e),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Downloads one file of the open device into Downloads.
    pub(super) fn remote_download(&mut self, path: String, name: String, cx: &mut Context<Self>) {
        let Some((client, root)) = self.remote.as_ref().map(|s| (s.client.clone(), s.root.clone())) else { return };
        let dir = dirs::download_dir().unwrap_or_else(|| std::path::PathBuf::from("."));
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { client.download(&root, &path, &dir, &name) }).await;
            let _ = this.update(cx, |v, cx| {
                match result {
                    Ok(path) => v.notice = Some(t!("Downloaded to {path}").replace("{path}", &path.display().to_string())),
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Forgets the sign-in of the open device and goes back to the devices.
    pub(super) fn remote_sign_out(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = &mut self.remote {
            self.share_sessions.remove(&session.device.name);
            session.client.sign_out();
        }
        self.remote = None;
        cx.notify();
    }

    pub(super) fn remote_back(&mut self, cx: &mut Context<Self>) {
        // Back goes to the root list first (keeping where the user was), then
        // out to the devices.
        if self.remote.as_ref().is_some_and(|s| !s.at_roots) {
            self.remote_roots(cx);
            return;
        }
        self.remote = None;
        cx.notify();
    }

    /// A change asked from the remote page (made on the other device).
    fn run_remote_op(&mut self, op: RemoteOp, cx: &mut Context<Self>) {
        let Some((client, root)) = self.remote.as_ref().map(|s| (s.client.clone(), s.root.clone())) else { return };
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move {
                match op {
                    RemoteOp::Mkdir(path) => client.mkdir(&root, &path),
                    RemoteOp::Delete(path) => client.delete(&root, &path),
                    RemoteOp::Rename { from, to } => client.rename(&root, &from, &to),
                }
            }).await;
            let _ = this.update(cx, |v, cx| {
                match result {
                    Ok(()) => {
                        v.notice = Some(t!("Done").to_string());
                        v.remote_refresh_current(cx);
                    }
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn remote_refresh_current(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = &self.remote {
            let (root, path) = (s.root.clone(), s.path.clone());
            self.remote_refresh(root, path, cx);
        }
    }

    /// "New folder" on the open device: the name in a small dialog.
    pub(super) fn remote_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(base) = self.remote.as_ref().map(|s| s.path.clone()) else { return };
        let me = cx.entity().downgrade();
        prompt::show(
            t!("New folder"),
            Some(t!("Its name, in the folder open on the device.").to_string()),
            Some((String::new(), t!("Folder name").to_string())),
            vec![
                Button::new(t!("Create"), Kind::Primary, move |text, _, cx| {
                    let name = text.unwrap_or_default().trim().to_string();
                    if name.is_empty() {
                        return Err(t!("A name is needed").to_string());
                    }
                    let path = if base.is_empty() { name } else { format!("{base}/{name}") };
                    let _ = me.update(cx, |v, cx| v.run_remote_op(RemoteOp::Mkdir(path), cx));
                    Ok(())
                }),
                Button::cancel(),
            ],
            window,
            cx,
        );
    }

    /// Deletes one item on the open device, after a confirmation.
    pub(super) fn remote_delete(&mut self, path: String, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        prompt::show(
            format!("{}: {name}", t!("Delete")),
            Some(t!("It is removed from the other device, not to its Recycle Bin.").to_string()),
            None,
            vec![
                Button::new(t!("Delete"), Kind::Danger, move |_, _, cx| {
                    let path = path.clone();
                    let _ = me.update(cx, |v, cx| v.run_remote_op(RemoteOp::Delete(path), cx));
                    Ok(())
                }),
                Button::cancel(),
            ],
            window,
            cx,
        );
    }

    /// Renames one item on the open device.
    pub(super) fn remote_rename(&mut self, path: String, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        prompt::show(
            format!("{}: {name}", t!("Rename")),
            None,
            Some((name.clone(), t!("New name").to_string())),
            vec![
                Button::new(t!("Rename"), Kind::Primary, move |text, _, cx| {
                    let to = text.unwrap_or_default().trim().to_string();
                    if to.is_empty() || to == name {
                        return Ok(());
                    }
                    let parent = path.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
                    let new_path = if parent.is_empty() { to } else { format!("{parent}/{to}") };
                    let from = path.clone();
                    let _ = me.update(cx, |v, cx| v.run_remote_op(RemoteOp::Rename { from, to: new_path }, cx));
                    Ok(())
                }),
                Button::cancel(),
            ],
            window,
            cx,
        );
    }
}

/// The changes the remote page asks for.
enum RemoteOp {
    Mkdir(String),
    Delete(String),
    Rename { from: String, to: String },
}

/// Whether this process is an administrator (for the per-program QoS policy).
fn elevated() -> bool {
    #[cfg(windows)]
    {
        rf_elevate::win::is_elevated()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Runs one PowerShell command and gives its output (Windows only).
fn run_powershell(command: &str) -> Result<String, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", command])
            .creation_flags(0x0800_0000)
            .output()
            .map_err(|e| e.to_string())?;
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        if out.status.success() { Ok(text) } else { Err(text.trim().to_string()) }
    }
    #[cfg(not(windows))]
    {
        let _ = command;
        Err("PowerShell is Windows only".into())
    }
}

impl Render for ServicesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        match self.service.as_str() {
            "system" => system_page::render(self, &p, cx),
            "azkar" => azkar_page::render(self, &p, window, cx),
            "sync" => sync_page::render(self, &p, cx),
            "docfetcher" => docfetcher_page::render(self, &p, window, cx),
            "device-sync" => device_sync_page::render(self, &p, window, cx),
            _ => {
                self.ensure_qr();
                let body = if self.remote.is_some() { remote_page::render(self, &p, cx) } else { share_page::render(self, &p, cx) };
                v_flex()
                    .size_full()
                    .text_color(p.text)
                    .child(header::render(self, &p, cx))
                    .child(div().h(px(1.)).bg(p.divider))
                    .child(body)
                    .into_any_element()
            }
        }
    }
}
