//! Device Sync in the Services page: the settings (`device-sync.toml`), the
//! running server, the paired devices (`peers.toml`: name, address, token),
//! one open client per device, and the clipboard ring the page shows.
//!
//! One runtime for the whole app run (the `system_runtime` / `azkar_runtime`
//! pattern): leaving the page must not stop the server or drop a connection.
//! Every network call blocks, so the page runs them on
//! `cx.background_executor()`; this file holds the state and the calls, and
//! never waits on anything while the interface thread holds the lock.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use rf_device_sync::trust::TrustedPeer;
use rf_device_sync::{Client, ClipboardText, DeviceInfo, Entry, Event, PeerInfo, Root, Server, ServerHandle, Settings};

use crate::t;

use super::device_sync_lan::{DeviceSyncLan, PairingCode};
use super::runtime::data_dir;

// The paired devices and the address text live in their own file; the page
// and the shelf still reach them through this module.
pub use super::device_sync_peers::{clear_selected, join_path, load_peers, load_selected, normalize_address, save_peers, save_selected, PairedDevice};

/// How many clipboard texts are kept (the engine's own ring keeps 20 too).
const HISTORY: usize = 20;

/// The folder shared when the settings name none: the user's home folder, so
/// a fresh install has something the phone can browse.
pub fn default_root() -> Option<PathBuf> {
    dirs::home_dir().filter(|home| home.is_dir())
}

/// The folders shared when the settings name none: the visible drives on
/// This PC, so a fresh install lets the phone browse all drives.
pub fn default_roots() -> Vec<PathBuf> {
    let drives: Vec<PathBuf> = rf_win::drives::visible_drives().into_iter().map(|d| d.root).collect();
    if drives.is_empty() {
        default_root().into_iter().collect()
    } else {
        drives
    }
}

/// Whether two paths name the same folder (Windows ignores case and a
/// trailing separator; a path that is not there is compared as written).
pub fn same_folder(a: &Path, b: &Path) -> bool {
    let clean = |path: &Path| {
        path.canonicalize()
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_string()
    };
    let (a, b) = (clean(a), clean(b));
    if cfg!(windows) { a.eq_ignore_ascii_case(&b) } else { a == b }
}

struct Inner {
    settings: Settings,
    server: Option<ServerHandle>,
    /// A start is between the lock and `Server::start`: the callbacks lock
    /// this same state, so the lock is never held across that call.
    starting: bool,
    /// The user stopped the server in this run: opening the page again must
    /// not start it behind their back (`server_auto_start` is the default).
    stopped: bool,
    /// The running server's PIN (fresh each start when the settings have none).
    pin: String,
    /// The bound port while running, the settings' one otherwise.
    port: u16,
    /// The folders the running server shares, as it read them at its start:
    /// a change in the settings applies at the next start.
    server_roots: Vec<PathBuf>,
    peers: Vec<PairedDevice>,
    clients: HashMap<String, Client>,
    history: Vec<ClipboardText>,
    /// Texts received but not yet applied to the OS clipboard by the page.
    incoming: Vec<ClipboardText>,
    /// A code the server is waiting on (another device asked to pair).
    pairing_ask: Option<PairingCode>,
    error: Option<String>,
    event: Option<String>,
    /// The device the user picked (the sidebar or a row in the page): the
    /// page reads it once and opens that device's screen. View state only;
    /// the connection it opens is the runtime's own. Kept in a file so the
    /// next run starts on the same device.
    selected: Option<String>,
}

/// One device connected now, as the page's header and the sidebar name it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectedDevice {
    pub name: String,
    /// The device's own words for its system ("Android 15"), empty when it
    /// announced none.
    pub platform: String,
    /// What the page opens for it: a paired device's address, or a trusted
    /// device's id (its kept-open connection).
    pub target: String,
}

/// The one Device Sync runtime of this app run (cheap to clone: shared state).
#[derive(Clone)]
pub struct DeviceSyncRuntime {
    state: Arc<Mutex<Inner>>,
    /// Discovery, the trusted devices and auto-connect, kept beside it.
    lan: DeviceSyncLan,
    /// The config folder (the selected device is remembered there).
    dir: PathBuf,
}

static RUNTIME: OnceLock<DeviceSyncRuntime> = OnceLock::new();

/// Shared Windows folder so RustyFiles and Shadow Notch Desktop share the same
/// Device Sync identity and trusted devices automatically; each still runs
/// standalone when the other is not installed.
fn sync_data_dir() -> PathBuf {
    #[cfg(windows)]
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let dir = PathBuf::from(appdata).join("ShadowSync");
        if std::fs::create_dir_all(&dir).is_ok() {
            return dir;
        }
    }
    data_dir()
}

/// The process-wide runtime, made on first use: it reads `device-sync.toml`,
/// `peers.toml` and the device picked last once.
pub fn runtime() -> &'static DeviceSyncRuntime {
    RUNTIME.get_or_init(|| DeviceSyncRuntime::open(&sync_data_dir()))
}

impl DeviceSyncRuntime {
    /// A runtime reading `dir`: the app's config folder, or a test's own.
    fn open(dir: &Path) -> Self {
        let (settings, error) = match Settings::load(dir) {
            Ok(settings) => (settings, None),
            Err(error) => (Settings::default(), Some(error)),
        };
        Self {
            state: Arc::new(Mutex::new(Inner {
                port: settings.port,
                settings,
                server: None,
                starting: false,
                stopped: false,
                pin: String::new(),
                server_roots: Vec::new(),
                peers: load_peers(dir),
                clients: HashMap::new(),
                history: load_clipboard_history(dir),
                incoming: Vec::new(),
                pairing_ask: None,
                error,
                event: None,
                selected: load_selected(dir),
            })),
            lan: DeviceSyncLan::new(dir),
            dir: dir.to_path_buf(),
        }
    }
}

fn lock(state: &Arc<Mutex<Inner>>) -> MutexGuard<'_, Inner> {
    state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl DeviceSyncRuntime {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        lock(&self.state)
    }

    /// Picks a device for the page to open (a sidebar row or a row in it).
    /// Kept for the next run too, so a restart starts on the same device.
    pub fn select(&self, target: &str) {
        self.inner().selected = Some(target.to_string());
        if let Err(error) = save_selected(&self.dir, target) {
            log::warn!("device sync selected: {error}");
        }
    }

    /// The device picked for the page, once: the page opens it and it is
    /// consumed, so closing the screen does not reopen it on the next poll.
    pub fn take_selected(&self) -> Option<String> {
        self.inner().selected.take()
    }

    /// Drops the pick (the page went back to the device list), in memory and
    /// in the file the next run reads.
    pub fn clear_selected(&self) {
        self.inner().selected = None;
        clear_selected(&self.dir);
    }

    pub fn settings(&self) -> Settings {
        self.inner().settings.clone()
    }

    /// Saves `device-sync.toml`; a running server keeps the settings it
    /// started with, except the pairing switch, which applies at once.
    pub fn save_settings(&self, settings: Settings) -> Result<(), String> {
        settings.save(&data_dir())?;
        let mut inner = self.inner();
        inner.port = settings.port;
        if let Some(server) = &inner.server {
            server.set_pairing_enabled(settings.pairing_enabled);
        }
        inner.settings = settings;
        Ok(())
    }

    pub fn is_running(&self) -> bool {
        self.inner().server.is_some()
    }

    /// Whether mutual-code pairing is on right now: the running server's
    /// live switch, else the saved setting.
    pub fn pairing_enabled(&self) -> bool {
        let inner = self.inner();
        match &inner.server {
            Some(server) => server.pairing_enabled(),
            None => inner.settings.pairing_enabled,
        }
    }

    /// Turns mutual-code pairing on or off: saved, and applied to the
    /// running server at once (no restart needed).
    pub fn set_pairing_enabled(&self, enabled: bool) -> Result<(), String> {
        let mut settings = self.settings();
        settings.pairing_enabled = enabled;
        self.save_settings(settings)?;
        log::info!(
            "device sync: pairing switch {}",
            if enabled { "on" } else { "off" }
        );
        Ok(())
    }

    /// The address another device types: `ip:port`. The engine's `url()` says
    /// `device-sync://ip:port`; a TCP client never types that scheme.
    pub fn address(&self) -> String {
        let inner = self.inner();
        if let Some(server) = &inner.server {
            return server.url().trim_start_matches("device-sync://").to_string();
        }
        let ip = share_core::server::lan_ip().map(|ip| ip.to_string()).unwrap_or_else(|| "127.0.0.1".to_string());
        format!("{ip}:{}", inner.port)
    }

    /// The PIN the other device types (empty while the server is stopped).
    pub fn pin(&self) -> String {
        self.inner().pin.clone()
    }

    /// The last error from a callback (a rejected pairing, a dead connection)
    /// or a LAN call: taken once by the page so it is shown once.
    pub fn take_error(&self) -> Option<String> {
        let error = self.inner().error.take();
        error.or_else(|| self.lan.take_error())
    }

    /// The last server event worth a line, once.
    pub fn take_event(&self) -> Option<String> {
        self.inner().event.take()
    }

    /// Starts the server with the saved settings; true when it started now.
    pub fn start_server(&self) -> Result<bool, String> {
        self.start(false)
    }

    /// Starts the server when the page opens and its setting says so (the
    /// engine's `Server::start_if_enabled`); true when it started now.
    /// Blocking (the bind and the beacon).
    pub fn start_if_enabled(&self) -> Result<bool, String> {
        self.start(true)
    }

    /// The one place both starts keep their server: `auto` goes through
    /// `Server::start_if_enabled`, a manual press starts whichever the
    /// settings say.
    fn start(&self, auto: bool) -> Result<bool, String> {
        {
            let mut inner = self.inner();
            if inner.server.is_some() || inner.starting || (auto && (inner.stopped || !inner.settings.server_auto_start)) {
                return Ok(false);
            }
            // A manual press is the user asking again: a later page open may
            // auto-start as the setting says.
            if !auto {
                inner.stopped = false;
            }
            inner.starting = true;
        }
        let settings = {
            let mut settings = self.settings();
            // The greeting announces the machine as it is now, and the
            // switches this start enforces.
            settings.info = super::device_sync_this::info(&settings);
            // A fresh install shares the home folder: a server with no roots
            // gives the other device nothing to browse. The file stays the
            // truth once the user edits the list.
            if settings.roots.is_empty() && !settings.roots_edited {
                settings.roots = default_roots();
            }
            settings
        };
        let started_roots = settings.roots.clone();
        // The same trust store the LAN side reads, so a pairing saved by
        // either thread is accepted by the server at once.
        let trust = self.lan.trust();
        let events = Arc::clone(&self.state);
        let clips = Arc::clone(&self.state);
        let lan = self.lan.clone();
        let on_event: Box<dyn Fn(Event) + Send + Sync> = Box::new(move |event| on_event(&events, &lan, event));
        let on_clipboard: Box<dyn Fn(ClipboardText) + Send + Sync> = Box::new(move |item| on_clipboard(&clips, item));
        let on_module: Box<dyn Fn(rf_device_sync::ModuleState) + Send + Sync> = Box::new(|msg| {
            match msg.module.as_str() {
                "photos" => super::device_sync_photos::handle_module_sync(&msg.kind, msg.payload),
                "notifications" => super::device_sync_notifications::handle_module_sync(&msg.kind, msg.payload),
                "deck" => super::device_sync_deck::handle_module_sync(&msg.kind, msg.payload),
                "apps" => super::device_sync_apps::handle_module_sync(&msg.kind, msg.payload),
                "remote" => super::device_sync_remote::handle_module_sync(&msg.kind, msg.payload),
                "messages" | "calls" | "chat" => super::device_sync_messages::handle_module_sync(&msg.module, &msg.kind, msg.payload),
                _ => {}
            }
        });
        let result = if auto {
            Server::start_if_enabled(settings, trust, on_event, on_clipboard, on_module)
        } else {
            Server::start_with_trust(settings, trust, on_event, on_clipboard, on_module).map(Some)
        };
        let mut inner = self.inner();
        inner.starting = false;
        match result {
            Ok(Some(server)) => {
                log::info!(
                    "device sync server started on port {} (mutual pairing {})",
                    server.port(),
                    if server.pairing_enabled() { "on" } else { "off" }
                );
                inner.pin = server.pin().to_string();
                inner.port = server.port();
                inner.server_roots = started_roots;
                inner.server = Some(server);
                inner.error = None;
                Ok(true)
            }
            Ok(None) => Ok(false),
            Err(error) => {
                log::warn!("device sync server did not start: {error}");
                inner.error = Some(error.clone());
                Err(error)
            }
        }
    }

    /// What the page does when it opens, from a background task: discovery
    /// on, then the server when its setting says so. True when it started.
    pub fn open_page(&self) -> bool {
        if let Err(error) = self.lan.start_discovery() {
            log::warn!("device sync: discovery: {error}");
            self.lan.report(error);
        }
        matches!(self.start_if_enabled(), Ok(true))
    }

    /// Stops the server; it waits for the listener to end, so the page calls it
    /// in the background. Open client connections stay (they are outgoing).
    pub fn stop_server(&self) {
        let server = {
            let mut inner = self.inner();
            inner.pin.clear();
            // Its ask cannot be answered once the server is gone.
            inner.pairing_ask = None;
            // A later page open keeps it off unless the user starts it again.
            inner.stopped = true;
            inner.server_roots.clear();
            inner.server.take()
        };
        if let Some(mut server) = server {
            log::info!("device sync server stopping");
            server.stop();
        }
    }

    pub fn peers(&self) -> Vec<PairedDevice> {
        self.inner().peers.clone()
    }

    /// Everything with a connection open now: the paired devices (by
    /// address) and the trusted ones discovery keeps connected (by device
    /// id).
    pub fn connected(&self) -> Vec<String> {
        let mut connected: Vec<String> = self.inner().clients.keys().cloned().collect();
        connected.extend(self.lan.connected());
        connected.sort();
        connected.dedup();
        connected
    }

    /// Whether `target` (an address or a trusted device id) has a connection.
    pub fn is_connected(&self, target: &str) -> bool {
        self.inner().clients.contains_key(target) || self.lan.is_connected(target)
    }

    /// The devices connected now: the paired ones with an open client and the
    /// trusted ones discovery keeps connected. Read from the state already in
    /// memory (nothing is sampled on the network), so the sidebar can ask
    /// while it draws.
    pub fn connected_devices(&self) -> Vec<ConnectedDevice> {
        let mut devices = Vec::new();
        {
            let inner = self.inner();
            for (address, client) in &inner.clients {
                let name = inner
                    .peers
                    .iter()
                    .find(|saved| saved.address == *address)
                    .map(|saved| saved.name.clone())
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| client.peer().name.clone());
                let name = if name.trim().is_empty() { address.clone() } else { name };
                let os = &client.peer_info().os;
                let platform = if os.trim().is_empty() { client.peer().platform.clone() } else { os.clone() };
                add_device(&mut devices, name, platform, address.clone());
            }
        }
        let trusted = self.lan.trusted();
        for device in self.lan.connected() {
            let name = trusted
                .iter()
                .find(|peer| peer.device == device)
                .map(|peer| peer.name.clone())
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| device.chars().take(8).collect());
            let platform = self.lan.peer_info(&device).map(|info| info.os).unwrap_or_default();
            add_device(&mut devices, name, platform, device);
        }
        devices.sort_by_key(|device| device.name.to_lowercase());
        devices
    }

    /// The folders this device shares: the settings' list, or the home folder
    /// when the user never set one. Once the list is edited the file is the
    /// truth, an empty list included.
    pub fn shared_roots(&self) -> Vec<PathBuf> {
        let settings = self.settings();
        if settings.roots.is_empty() && !settings.roots_edited {
            default_roots()
        } else {
            settings.roots
        }
    }

    /// The folders the running server shares (read at its start).
    pub fn server_roots(&self) -> Vec<PathBuf> {
        self.inner().server_roots.clone()
    }

    /// What the open connection to `target` announced about that device.
    pub fn client_info(&self, target: &str) -> Option<DeviceInfo> {
        self.inner()
            .clients
            .get(target)
            .map(|client| client.peer_info().clone())
            .or_else(|| self.lan.peer_info(target))
    }

    /// What a trusted device announced about itself: from the connection kept
    /// open to it, or from the server it connected to. Keyed by device id.
    pub fn peer_info(&self, device: &str) -> Option<DeviceInfo> {
        self.lan
            .peer_info(device)
            .or_else(|| self.inner().server.as_ref().and_then(|server| server.peer_info(device)))
    }

    /// The devices discovery hears now.
    pub fn nearby(&self) -> Vec<PeerInfo> {
        self.lan.nearby()
    }

    /// The trusted devices (mutual pairing keeps them in `device-sync-trusted.json`).
    pub fn trusted(&self) -> Vec<TrustedPeer> {
        self.lan.trusted()
    }

    /// The trusted devices with a connection kept open.
    pub fn auto_connected(&self) -> Vec<String> {
        self.lan.connected()
    }

    /// One second of the LAN poll: new nearby devices, a changed trust list.
    pub fn tick_lan(&self) -> bool {
        // The running server's id is the one its beacon carries (the settings'
        // may have been made in memory when the file could not be read).
        let device = {
            let inner = self.inner();
            inner
                .server
                .as_ref()
                .map(|server| server.device().to_string())
                .unwrap_or_else(|| inner.settings.device.clone())
        };
        self.lan.tick(&device)
    }

    /// Whether the 5-second auto-connect is due (the page then runs it in the background).
    pub fn auto_connect_due(&self) -> bool {
        self.lan.auto_connect_due()
    }

    /// Connects to trusted devices found nearby; blocking.
    pub fn auto_connect(&self) {
        self.lan.auto_connect(&super::device_sync_this::peer(&self.settings()))
    }

    /// The code waiting for the user, from this device's pairing or one the
    /// server asked.
    pub fn pairing(&self) -> Option<PairingCode> {
        self.lan.pairing().or_else(|| self.inner().pairing_ask.clone())
    }

    /// The dialog's answer, for whichever side waits.
    pub fn answer_pairing(&self, approve: bool) -> bool {
        if self.lan.answer_pairing(approve) {
            return true;
        }
        let ask = self.inner().pairing_ask.take();
        let Some(ask) = ask else { return false };
        let answered = {
            let inner = self.inner();
            inner.server.as_ref().is_some_and(|server| server.answer_pairing(&ask.device, approve))
        };
        if !answered {
            self.inner().error = Some(t!("The pairing is no longer waiting").to_string());
        }
        answered
    }

    /// Pairs with a nearby device by the code both screens show; blocking.
    ///
    /// On success the device is also kept in `peers.toml` (with this device's
    /// own token, which the other side now trusts), so the browser and a later
    /// run still reach it.
    pub fn pair_nearby(&self, device: &str) -> Result<TrustedPeer, String> {
        let mut settings = self.settings();
        let local = settings.ensure_device()?;
        let address = self
            .lan
            .nearby()
            .iter()
            .find(|info| info.device == device)
            .map(|info| info.socket_addr().to_string());
        let trusted = self.lan.pair(device, &local, &super::device_sync_this::peer(&settings)).map_err(|error| {
            if error == "the user rejected" {
                t!("Pairing rejected").to_string()
            } else {
                error
            }
        })?;
        if let Some(address) = address {
            let own = rf_device_sync::trust::own_token(&self.lan.trust());
            let peers = {
                let mut inner = self.inner();
                inner.peers.retain(|saved| saved.address != address);
                inner.peers.push(PairedDevice {
                    name: trusted.name.clone(),
                    address,
                    token: own,
                });
                inner.peers.clone()
            };
            // The pairing itself succeeded: a file error is worth a log, not
            // an error that hides it.
            if let Err(error) = save_peers(&data_dir(), &peers) {
                log::warn!("device sync peers: {error}");
            }
        }
        Ok(trusted)
    }

    /// Forgets a trusted device here and on the other side; blocking.
    pub fn unpair_trusted(&self, device: &str) -> Result<bool, String> {
        let mut settings = self.settings();
        let local = settings.ensure_device()?;
        self.lan.unpair(device, &local, &super::device_sync_this::peer(&settings))
    }

    /// Connects, pairs with the PIN the other device shows, and keeps the
    /// device in `peers.toml` with its client open. Blocking: run it in the
    /// background.
    pub fn pair(&self, address: &str, pin: &str) -> Result<PairedDevice, String> {
        let address = normalize_address(address)?;
        let pin = pin.trim();
        if pin.is_empty() {
            return Err(t!("The PIN is needed").to_string());
        }
        let settings = self.settings();
        let mut client = Client::connect(address.as_str(), super::device_sync_this::peer(&settings))?;
        let peer = client.pair(pin)?;
        let token = client.token().ok_or_else(|| t!("The pairing gave no token").to_string())?.to_string();
        let device = PairedDevice { name: peer.name, address: address.clone(), token };
        let peers = {
            let mut inner = self.inner();
            // Pairing the same address again replaces the old token.
            inner.peers.retain(|saved| saved.address != address);
            inner.peers.push(device.clone());
            // The paired connection is already authorized: it is the open one.
            inner.clients.insert(address, client);
            inner.peers.clone()
        };
        save_peers(&data_dir(), &peers)?;
        Ok(device)
    }

    /// Opens a connection to a paired device with its saved token. Blocking.
    pub fn connect(&self, address: &str) -> Result<(), String> {
        let (device, settings) = {
            let inner = self.inner();
            let device = inner.peers.iter().find(|saved| saved.address == address).cloned().ok_or_else(|| t!("Unknown device").to_string())?;
            (device, inner.settings.clone())
        };
        let mut client = Client::connect(device.address.as_str(), super::device_sync_this::peer(&settings))?;
        client.auth(&device.token)?;
        // A pairing in the same run may have left another client: replace it.
        self.inner().clients.insert(device.address, client);
        Ok(())
    }

    pub fn disconnect(&self, address: &str) {
        self.inner().clients.remove(address);
    }

    /// Forgets a device: its connection, its token and its row.
    pub fn forget(&self, address: &str) -> Result<(), String> {
        let peers = {
            let mut inner = self.inner();
            inner.clients.remove(address);
            inner.peers.retain(|saved| saved.address != address);
            inner.peers.clone()
        };
        save_peers(&data_dir(), &peers)
    }

    /// Runs `work` on one device's open client with no lock held (the call may
    /// wait on the network for as long as the other device takes). A trusted
    /// device's kept-open connection serves it when no paired one does.
    fn with_client<T>(&self, target: &str, work: impl FnOnce(&mut Client) -> Result<T, String>) -> Result<T, String> {
        let Some(mut client) = self.inner().clients.remove(target) else {
            return self.lan.with_client(target, work);
        };
        let result = work(&mut client);
        self.inner().clients.insert(target.to_string(), client);
        result
    }

    /// The other device's shared folders. Blocking.
    pub fn roots(&self, address: &str) -> Result<Vec<Root>, String> {
        self.with_client(address, |client| client.roots())
    }

    /// One folder of the other device, addressed as `label/relative/path`. Blocking.
    pub fn list(&self, address: &str, path: &str) -> Result<Vec<Entry>, String> {
        self.with_client(address, |client| client.list(path))
    }

    /// Downloads one file into `dest`. Blocking.
    pub fn read_to_file(&self, address: &str, path: &str, dest: &Path) -> Result<u64, String> {
        self.with_client(address, |client| client.read_to_file(path, dest))
    }

    /// Reads a byte range from `path` on the other device. Blocking.
    pub fn read_range(&self, address: &str, path: &str, offset: u64, length: u64) -> Result<(Vec<u8>, u64), String> {
        self.with_client(address, |client| client.read_range(path, offset, length))
    }

    /// Uploads one file to `path` on the other device (it must allow writes). Blocking.
    pub fn write_file(&self, address: &str, path: &str, local: &Path) -> Result<(), String> {
        self.with_client(address, |client| client.write_file(path, local))
    }

    /// Makes one folder on the other device (it must allow writes). Blocking.
    pub fn mkdir(&self, target: &str, path: &str) -> Result<(), String> {
        self.with_client(target, |client| client.mkdir(path))
    }

    /// Renames one entry on the other device (it must allow writes). Blocking.
    pub fn rename(&self, target: &str, from: &str, to: &str) -> Result<(), String> {
        self.with_client(target, |client| client.rename(from, to))
    }

    /// Deletes one entry on the other device (it must allow writes). Blocking.
    pub fn delete(&self, target: &str, path: &str) -> Result<(), String> {
        self.with_client(target, |client| client.delete(path))
    }

    /// Sends a generic module sync message to one connected device.
    pub fn send_module_sync(&self, target: &str, module: &str, kind: &str, payload: serde_json::Value) -> Result<(), String> {
        self.with_client(target, |client| client.send_module_sync(module, kind, payload))
    }

    /// Asks one device to ring: a module message its app answers.
    pub fn send_ring(&self, target: &str) -> Result<(), String> {
        super::device_sync_activity::record("ring", "Ring sent", target);
        self.with_client(target, |client| client.send_module_sync("ring", "ring", serde_json::json!({})))
    }

    /// Sends clipboard text to one device only; 0 when it took none.
    /// Blocking (it waits for the echo): run it off the interface thread.
    pub fn send_clipboard_to(&self, target: &str, text: &str) -> usize {
        if !text.is_empty() {
            let mut inner = self.inner();
            if merge_history(&mut inner.history, ClipboardText { text: text.to_string(), sensitive: false }) {
                save_clipboard_history(&self.dir, &inner.history);
            }
        }
        let Some(mut client) = self.inner().clients.remove(target) else {
            return self.lan.send_clipboard_to(target, text);
        };
        let sent = usize::from(client.send_clipboard(text).is_ok());
        self.inner().clients.insert(target.to_string(), client);
        sent
    }

    /// Sends clipboard text to every paired connection of the server and to
    /// every open device; returns how many took it. The clients wait for
    /// their echo, so this is blocking and belongs in the background.
    pub fn send_clipboard(&self, text: &str) -> usize {
        if !text.is_empty() {
            let mut inner = self.inner();
            if merge_history(&mut inner.history, ClipboardText { text: text.to_string(), sensitive: false }) {
                save_clipboard_history(&self.dir, &inner.history);
            }
        }
        let mut sent = {
            let inner = self.inner();
            inner.server.as_ref().map(|server| server.send_clipboard(text)).unwrap_or(0)
        };
        // The connections kept open by discovery and pairing are the other
        // direction, and are as much a paired device as the ones opened here.
        sent += self.lan.send_clipboard(text);
        let clients: Vec<(String, Client)> = self.inner().clients.drain().collect();
        for (address, mut client) in clients {
            if client.send_clipboard(text).is_ok() {
                sent += 1;
            }
            self.inner().clients.insert(address, client);
        }
        sent
    }

    /// Texts received since the last call (the page puts them in the OS
    /// clipboard when its switch is on).
    pub fn take_incoming(&self) -> Vec<ClipboardText> {
        std::mem::take(&mut self.inner().incoming)
    }

    /// Reads what the idle connections already received (a clipboard push
    /// arrives while this side is idle), without blocking. The page does it
    /// before reading the history, which queues what is new.
    pub fn poll_clients(&self) {
        {
            let mut inner = self.inner();
            for client in inner.clients.values_mut() {
                let _ = client.poll();
            }
        }
        self.lan.poll_clients();
    }

    /// The last 20 clipboard texts, newest first, including what the open
    /// clients received (their rings are read here, a short lock each). A text
    /// new to the ring is queued for the page too, so the clipboard switch
    /// reaches what a client received as well as what the server did.
    pub fn clipboard_history(&self) -> Vec<ClipboardText> {
        let mut rings: Vec<Vec<ClipboardText>> = self.lan.clipboard_rings();
        let mut inner = self.inner();
        if let Some(server) = &inner.server {
            rings.push(server.clipboard_history());
        }
        for client in inner.clients.values() {
            rings.push(client.clipboard_history());
        }
        for ring in rings {
            // Oldest first, so the newest text ends in front of the older ones.
            for item in ring.into_iter().rev() {
                let queued = item.clone();
                if merge_history(&mut inner.history, item) {
                    inner.incoming.push(queued);
                }
            }
        }
        while inner.incoming.len() > HISTORY {
            inner.incoming.remove(0);
        }
        inner.history.clone()
    }
}

/// Adds one connected device, folding a second connection to the same device
/// (the same name) into the first.
fn add_device(devices: &mut Vec<ConnectedDevice>, name: String, platform: String, target: String) {
    let name = name.trim().to_string();
    let platform = platform.trim().to_string();
    if let Some(seen) = devices.iter_mut().find(|device| device.name.eq_ignore_ascii_case(&name)) {
        if seen.platform.is_empty() {
            seen.platform = platform;
        }
        if seen.target.is_empty() {
            seen.target = target;
        }
        return;
    }
    devices.push(ConnectedDevice { name, platform, target });
}

/// Keeps one text in the ring, newest first, without duplicates; returns
/// whether it was new.
fn merge_history(history: &mut Vec<ClipboardText>, item: ClipboardText) -> bool {
    if history.iter().any(|seen| seen.text == item.text && seen.sensitive == item.sensitive) {
        return false;
    }
    history.insert(0, item);
    history.truncate(HISTORY);
    true
}

const CLIPBOARD_HISTORY_FILE: &str = "device-sync-clipboard.json";

fn load_clipboard_history(dir: &Path) -> Vec<ClipboardText> {
    let path = dir.join(CLIPBOARD_HISTORY_FILE);
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut items: Vec<ClipboardText> = serde_json::from_str(&raw).unwrap_or_default();
    items.retain(|item| !item.sensitive);
    items.truncate(HISTORY);
    items
}

fn save_clipboard_history(dir: &Path, history: &[ClipboardText]) {
    let kept: Vec<&ClipboardText> = history.iter().filter(|item| !item.sensitive).collect();
    let Ok(json) = serde_json::to_string_pretty(&kept) else {
        return;
    };
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join(CLIPBOARD_HISTORY_FILE), json);
}

/// The server's events, kept for the page (and the error line), and logged.
fn on_event(shared: &Arc<Mutex<Inner>>, lan: &DeviceSyncLan, event: Event) {
    log::info!("device sync event: {event:?}");
    let mut forgotten = None;
    let mut paired = false;
    {
        let mut inner = lock(shared);
        match event {
            Event::Started { port, pin } => {
                inner.port = port;
                inner.pin = pin;
            }
            Event::PairingRequest { peer, addr } => {
                inner.event = Some(format!("{} {} ({addr})", t!("Pairing request from"), peer.name));
            }
            Event::PairingAsk { peer, code, device, approval_off, .. } => {
                // The page shows the code and answers with `answer_pairing`;
                // an ask that came in while the switch was off says so, and
                // its approval turns the switch on.
                inner.pairing_ask = Some(PairingCode {
                    device,
                    name: peer.name,
                    code,
                    we_asked: false,
                    approval_off,
                });
            }
            Event::Paired { peer, addr } => {
                inner.pairing_ask = None;
                inner.event = Some(format!("{} {} ({addr})", t!("Paired with"), peer.name));
                paired = true;
            }
            Event::PairRejected { addr, reason } => {
                inner.error = Some(format!("{addr}: {reason}"));
            }
            Event::Unpaired { device, name } => {
                inner.event = Some(format!("{} {name}", t!("Device forgotten")));
                forgotten = Some(device);
            }
            Event::Error { message } => {
                inner.error = Some(message);
            }
        }
    }
    // Outside the lock: the LAN state has its own, and the page reads it.
    if let Some(device) = forgotten {
        lan.forget_local(&device);
    }
    if paired {
        lan.refresh_trusted();
    }
}

/// Clipboard text the server received: into the ring and the queue.
fn on_clipboard(shared: &Arc<Mutex<Inner>>, item: ClipboardText) {
    let mut inner = lock(shared);
    merge_history(&mut inner.history, item.clone());
    inner.incoming.push(item);
    // The page may be closed for a long time: the queue stays bounded.
    while inner.incoming.len() > HISTORY {
        inner.incoming.remove(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_connected_twice_is_one_row() {
        let mut devices = Vec::new();
        add_device(&mut devices, "Galaxy A52".into(), String::new(), "10.0.0.2:45800".into());
        add_device(&mut devices, " galaxy a52 ".into(), "Android 15".into(), "0123456789abcdef".into());
        assert_eq!(
            devices,
            vec![ConnectedDevice {
                name: "Galaxy A52".into(),
                platform: "Android 15".into(),
                target: "10.0.0.2:45800".into(),
            }]
        );
    }

    #[test]
    fn a_picked_device_is_opened_once_and_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("rf-ds-selected-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let runtime = DeviceSyncRuntime::open(&dir);
        assert_eq!(runtime.take_selected(), None);
        runtime.select("10.0.0.2:45800");
        assert_eq!(runtime.take_selected().as_deref(), Some("10.0.0.2:45800"));
        assert_eq!(runtime.take_selected(), None, "the page opens it once");
        // A new runtime is the next run: it starts on the same device.
        let restarted = DeviceSyncRuntime::open(&dir);
        assert_eq!(restarted.take_selected().as_deref(), Some("10.0.0.2:45800"));
        restarted.clear_selected();
        assert_eq!(DeviceSyncRuntime::open(&dir).take_selected(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_is_the_same_with_a_separator_or_another_case() {
        let dir = std::env::temp_dir().join(format!("rf-ds-same-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let with_separator = PathBuf::from(format!("{}\\", dir.display()));
        assert!(same_folder(&dir, &with_separator));
        assert!(!same_folder(&dir, &dir.join("other")));
        if cfg!(windows) {
            let upper = PathBuf::from(dir.to_string_lossy().to_uppercase());
            assert!(same_folder(&dir, &upper), "Windows paths ignore case");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_history_keeps_the_newest_without_repeats() {
        let mut history = Vec::new();
        assert!(merge_history(&mut history, ClipboardText::new("a", false)));
        assert!(!merge_history(&mut history, ClipboardText::new("a", false)), "the same text twice is one row");
        assert!(merge_history(&mut history, ClipboardText::new("a", true)), "the mark makes it another text");
        for n in 0..30 {
            merge_history(&mut history, ClipboardText::new(format!("t{n}"), false));
        }
        assert_eq!(history.len(), HISTORY);
        assert_eq!(history[0].text, "t29");
    }
}
