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
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use rf_device_sync::{Client, ClipboardText, Entry, Event, Peer, Root, Server, ServerHandle, Settings};
use serde::{Deserialize, Serialize};

use crate::t;

use super::runtime::data_dir;

/// The paired devices' file, beside `device-sync.toml`.
pub const PEERS_FILE: &str = "peers.toml";

/// How many clipboard texts are kept (the engine's own ring keeps 20 too).
const HISTORY: usize = 20;

/// One device that paired with this one: where it listens, the token it gave
/// us, and the name it showed. The token is a secret: `peers.toml` is as
/// private as the other config files.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairedDevice {
    #[serde(default)]
    pub name: String,
    pub address: String,
    pub token: String,
}

/// `peers.toml` itself (a struct: TOML has no top-level array).
#[derive(Default, Serialize, Deserialize)]
struct PeersFile {
    #[serde(default)]
    peers: Vec<PairedDevice>,
}

/// Reads `peers.toml`; a missing or broken file is an empty list (a device you
/// cannot use is worse than one you pair again).
pub fn load_peers(dir: &Path) -> Vec<PairedDevice> {
    let Ok(text) = std::fs::read_to_string(dir.join(PEERS_FILE)) else { return Vec::new() };
    toml::from_str::<PeersFile>(text.trim_start_matches('\u{feff}')).map(|file| file.peers).unwrap_or_else(|error| {
        log::warn!("peers.toml: {error}");
        Vec::new()
    })
}

/// Writes `peers.toml` as UTF-8 (no BOM), creating `dir`.
pub fn save_peers(dir: &Path, peers: &[PairedDevice]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
    let text = toml::to_string_pretty(&PeersFile { peers: peers.to_vec() }).map_err(|error| error.to_string())?;
    std::fs::write(dir.join(PEERS_FILE), text).map_err(|error| format!("cannot write {}: {error}", dir.join(PEERS_FILE).display()))
}

/// The address a client wants from what the user typed or pasted: a bare
/// `host:port` (the scheme the server shows is not typed into a TCP client).
pub fn normalize_address(text: &str) -> Result<String, String> {
    let text = text.trim();
    let text = ["http://", "https://", "device-sync://"]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .unwrap_or(text)
        .trim_end_matches('/');
    let bad = || t!("Use the address as ip:port, for example 192.168.1.10:45800").to_string();
    let (host, port) = text.rsplit_once(':').ok_or_else(bad)?;
    let host = host.trim().trim_start_matches('[').trim_end_matches(']');
    let port: u16 = port.trim().parse().map_err(|_| bad())?;
    if host.is_empty() || port == 0 {
        return Err(bad());
    }
    // An IPv6 host keeps its brackets: that is how a socket address reads it.
    let host = if host.contains(':') { format!("[{host}]") } else { host.to_string() };
    Ok(format!("{host}:{port}"))
}

struct Inner {
    settings: Settings,
    server: Option<ServerHandle>,
    /// A start is between the lock and `Server::start`: the callbacks lock
    /// this same state, so the lock is never held across that call.
    starting: bool,
    /// The running server's PIN (fresh each start when the settings have none).
    pin: String,
    /// The bound port while running, the settings' one otherwise.
    port: u16,
    peers: Vec<PairedDevice>,
    clients: HashMap<String, Client>,
    history: Vec<ClipboardText>,
    /// Texts received but not yet applied to the OS clipboard by the page.
    incoming: Vec<ClipboardText>,
    error: Option<String>,
    event: Option<String>,
}

/// The one Device Sync runtime of this app run (cheap to clone: shared state).
#[derive(Clone)]
pub struct DeviceSyncRuntime(Arc<Mutex<Inner>>);

static RUNTIME: OnceLock<DeviceSyncRuntime> = OnceLock::new();

/// The process-wide runtime, made on first use: it reads `device-sync.toml`
/// and `peers.toml` once.
pub fn runtime() -> &'static DeviceSyncRuntime {
    RUNTIME.get_or_init(|| {
        let dir = data_dir();
        let (settings, error) = match Settings::load(&dir) {
            Ok(settings) => (settings, None),
            Err(error) => (Settings::default(), Some(error)),
        };
        DeviceSyncRuntime(Arc::new(Mutex::new(Inner {
            port: settings.port,
            settings,
            server: None,
            starting: false,
            pin: String::new(),
            peers: load_peers(&dir),
            clients: HashMap::new(),
            history: Vec::new(),
            incoming: Vec::new(),
            error,
            event: None,
        })))
    })
}

fn lock(state: &Arc<Mutex<Inner>>) -> MutexGuard<'_, Inner> {
    state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl DeviceSyncRuntime {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        lock(&self.0)
    }

    pub fn settings(&self) -> Settings {
        self.inner().settings.clone()
    }

    /// Saves `device-sync.toml`; a running server keeps the settings it started with.
    pub fn save_settings(&self, settings: Settings) -> Result<(), String> {
        settings.save(&data_dir())?;
        let mut inner = self.inner();
        inner.port = settings.port;
        inner.settings = settings;
        Ok(())
    }

    pub fn is_running(&self) -> bool {
        self.inner().server.is_some()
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

    /// The last error from a callback (a rejected pairing, a dead connection):
    /// taken once by the page so it is shown once.
    pub fn take_error(&self) -> Option<String> {
        self.inner().error.take()
    }

    /// The last server event worth a line, once.
    pub fn take_event(&self) -> Option<String> {
        self.inner().event.take()
    }

    /// Starts the server with the saved settings.
    pub fn start_server(&self) -> Result<(), String> {
        {
            let mut inner = self.inner();
            if inner.server.is_some() || inner.starting {
                return Ok(());
            }
            inner.starting = true;
        }
        let settings = self.settings();
        let events = Arc::clone(&self.0);
        let clips = Arc::clone(&self.0);
        let result = Server::start(
            settings,
            move |event| on_event(&events, event),
            move |item| on_clipboard(&clips, item),
            |_| {},
        );
        let mut inner = self.inner();
        inner.starting = false;
        match result {
            Ok(server) => {
                inner.pin = server.pin().to_string();
                inner.port = server.port();
                inner.server = Some(server);
                inner.error = None;
                Ok(())
            }
            Err(error) => {
                inner.error = Some(error.clone());
                Err(error)
            }
        }
    }

    /// Stops the server; it waits for the listener to end, so the page calls it
    /// in the background. Open client connections stay (they are outgoing).
    pub fn stop_server(&self) {
        let server = {
            let mut inner = self.inner();
            inner.pin.clear();
            inner.server.take()
        };
        if let Some(mut server) = server {
            server.stop();
        }
    }

    pub fn peers(&self) -> Vec<PairedDevice> {
        self.inner().peers.clone()
    }

    /// The paired devices with a connection open now (by address).
    pub fn connected(&self) -> Vec<String> {
        self.inner().clients.keys().cloned().collect()
    }

    pub fn is_connected(&self, address: &str) -> bool {
        self.inner().clients.contains_key(address)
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
        let name = self.settings().name;
        let mut client = Client::connect(address.as_str(), Peer::local(name))?;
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
        let (device, name) = {
            let inner = self.inner();
            let device = inner.peers.iter().find(|saved| saved.address == address).cloned().ok_or_else(|| t!("Unknown device").to_string())?;
            (device, inner.settings.name.clone())
        };
        let mut client = Client::connect(device.address.as_str(), Peer::local(name))?;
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
    /// wait on the network for as long as the other device takes).
    fn with_client<T>(&self, address: &str, work: impl FnOnce(&mut Client) -> Result<T, String>) -> Result<T, String> {
        let mut client = self.inner().clients.remove(address).ok_or_else(|| t!("Connect to the device first").to_string())?;
        let result = work(&mut client);
        self.inner().clients.insert(address.to_string(), client);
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

    /// Uploads one file to `path` on the other device (it must allow writes). Blocking.
    pub fn write_file(&self, address: &str, path: &str, local: &Path) -> Result<(), String> {
        self.with_client(address, |client| client.write_file(path, local))
    }

    /// Sends clipboard text to every paired connection of the server and to
    /// every open device; returns how many took it. The clients wait for
    /// their echo, so this is blocking and belongs in the background.
    pub fn send_clipboard(&self, text: &str) -> usize {
        let mut sent = {
            let inner = self.inner();
            inner.server.as_ref().map(|server| server.send_clipboard(text)).unwrap_or(0)
        };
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

    /// The last 20 clipboard texts, newest first, including what the open
    /// clients received (their rings are read here, a short lock each). A text
    /// new to the ring is queued for the page too, so the clipboard switch
    /// reaches what a client received as well as what the server did.
    pub fn clipboard_history(&self) -> Vec<ClipboardText> {
        let mut inner = self.inner();
        let mut rings: Vec<Vec<ClipboardText>> = Vec::new();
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

/// The server's events, kept for the page (and the error line).
fn on_event(shared: &Arc<Mutex<Inner>>, event: Event) {
    let mut inner = lock(shared);
    match event {
        Event::Started { port, pin } => {
            inner.port = port;
            inner.pin = pin;
        }
        Event::PairingRequest { peer, addr } => {
            inner.event = Some(format!("{} {} ({addr})", t!("Pairing request from"), peer.name));
        }
        Event::Paired { peer, addr } => {
            inner.event = Some(format!("{} {} ({addr})", t!("Paired with"), peer.name));
        }
        Event::PairRejected { addr, reason } => {
            inner.error = Some(format!("{addr}: {reason}"));
        }
        Event::Error { message } => {
            inner.error = Some(message);
        }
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

/// One folder of a virtual path and one name, for an upload or a download.
pub fn join_path(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_string()
    } else {
        format!("{}/{}", folder.trim_end_matches('/'), name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("rf-device-sync-{tag}-{}", std::process::id()))
    }

    #[test]
    fn an_address_is_what_a_tcp_client_takes() {
        assert_eq!(normalize_address(" 192.168.1.5:45800 ").unwrap(), "192.168.1.5:45800");
        assert_eq!(normalize_address("device-sync://10.0.0.2:45800").unwrap(), "10.0.0.2:45800");
        assert_eq!(normalize_address("http://host:1234/").unwrap(), "host:1234");
        assert_eq!(normalize_address("[::1]:45800").unwrap(), "[::1]:45800");
        for bad in ["", "host", "host:", "host:x", ":123", "host:0"] {
            assert!(normalize_address(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn peers_roundtrip_through_their_file() {
        let dir = temp_dir("peers");
        let peers = vec![PairedDevice { name: "phone".into(), address: "10.0.0.2:45800".into(), token: "abc".into() }];
        save_peers(&dir, &peers).unwrap();
        assert_eq!(load_peers(&dir), peers);
        let text = std::fs::read_to_string(dir.join(PEERS_FILE)).unwrap();
        assert!(!text.starts_with('\u{feff}'));
        std::fs::write(dir.join(PEERS_FILE), "not toml [").unwrap();
        assert!(load_peers(&dir).is_empty(), "a broken file is no device");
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

    #[test]
    fn folders_and_names_join() {
        assert_eq!(join_path("", "a.txt"), "a.txt");
        assert_eq!(join_path("Docs/sub/", "a.txt"), "Docs/sub/a.txt");
    }
}
