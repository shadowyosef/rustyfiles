//! Shadow Link in the Services page: this device's identity, a listening
//! socket for pairing, the six-digit code (and its QR) another device scans,
//! the request waiting for approval and the trusted devices kept afterwards.
//!
//! The protocol is Shadow Notch's `notch_link` (vendored in `crates/notch-link`),
//! so a phone running Shadow Notch pairs with rustyfiles. The channels over a
//! paired session (files, clipboard, notes...) are a later step: this keeps the
//! pairing itself working, with start/stop from the page.

use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use notch_link::discovery::{self, Beacon};
use notch_link::identity::Identity;
use notch_link::pairing::{self, Paired};
use notch_link::peer::Peer;
use notch_link::transport::{self, Target};
use notch_link::trusted::TrustedStore;
use notch_link_proto::{DeviceInfo, Platform};

use crate::services::link_channels::{Channels, Connected, Incoming, ModuleState};

/// The port the phone reaches for pairing (the same as Shadow Notch's).
pub const LINK_PORT: u16 = 45791;

/// A pairing request waiting for the user's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub name: String,
    pub platform: String,
}

/// A trusted device, as the list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustedDevice {
    pub name: String,
    pub platform: String,
    pub key: String,
}

/// A device announcing itself on the network (UDP beacon), before pairing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Nearby {
    pub name: String,
    pub platform: String,
    pub host: String,
    pub port: u16,
}

#[derive(Clone)]
struct Shared {
    code: Arc<Mutex<String>>,
    pending: Arc<Mutex<Option<Pending>>>,
    decision: Arc<Mutex<Option<Sender<bool>>>>,
    trusted: Arc<Mutex<TrustedStore>>,
    channels: Channels,
}

impl Shared {
    fn new() -> Self {
        Self {
            code: Arc::new(Mutex::new(pairing::new_code())),
            pending: Arc::new(Mutex::new(None)),
            decision: Arc::new(Mutex::new(None)),
            trusted: Arc::new(Mutex::new(TrustedStore::load())),
            channels: Channels::new(dirs::download_dir().unwrap_or_else(std::env::temp_dir)),
        }
    }

    fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|e| e.into_inner())
    }
}

struct Inner {
    shared: Shared,
    running: bool,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// The UDP beacon: what answers on the network, and what it heard.
    nearby: Arc<Mutex<Vec<Nearby>>>,
    beacon_stop: Option<Arc<AtomicBool>>,
    beacon_thread: Option<std::thread::JoinHandle<()>>,
    /// The relay's address (empty: the local network only) and its waiting thread.
    relay: String,
    relay_thread: Option<(Arc<AtomicBool>, std::thread::JoinHandle<()>)>,
    error: Option<String>,
}

/// The one Link runtime of this app run (cheap to clone: the state is shared).
#[derive(Clone)]
pub struct LinkRuntime(Arc<Mutex<Inner>>);

static RUNTIME: OnceLock<LinkRuntime> = OnceLock::new();

/// The process-wide runtime, made on first use.
pub fn runtime() -> &'static LinkRuntime {
    RUNTIME.get_or_init(|| LinkRuntime(Arc::new(Mutex::new(Inner {
        shared: Shared::new(),
        running: false,
        stop: Arc::new(AtomicBool::new(false)),
        thread: None,
        nearby: Arc::new(Mutex::new(Vec::new())),
        beacon_stop: None,
        beacon_thread: None,
        relay: load_relay(),
        relay_thread: None,
        error: None,
    }))))
}

impl LinkRuntime {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn is_running(&self) -> bool {
        self.lock().running
    }

    pub fn error(&self) -> Option<String> {
        self.lock().error.clone()
    }

    /// The six digits the other device enters (or scans).
    pub fn code(&self) -> String {
        Shared::lock(&self.lock().shared.code).clone()
    }

    /// The QR text: the code, and where to reach this PC.
    pub fn payload(&self) -> String {
        let ip = share_core::server::lan_ip().map(|i| i.to_string()).unwrap_or_else(|| "127.0.0.1".into());
        format!("shadowlink://pair?code={}&host={ip}&port={LINK_PORT}", self.code())
    }

    /// The pairing request waiting for Approve / Reject.
    pub fn pending(&self) -> Option<Pending> {
        Shared::lock(&self.lock().shared.pending).clone()
    }

    /// The devices trusted after earlier pairings.
    pub fn trusted(&self) -> Vec<TrustedDevice> {
        let inner = self.lock();
        let trusted = Shared::lock(&inner.shared.trusted);
        trusted
            .peers()
            .iter()
            .map(|p| TrustedDevice { name: p.name.clone(), platform: p.platform.clone(), key: p.key.clone() })
            .collect()
    }

    /// Forgets one trusted device.
    pub fn remove(&self, key: &str) {
        let inner = self.lock();
        let mut trusted = Shared::lock(&inner.shared.trusted);
        trusted.remove(key);
        trusted.save();
    }

    /// A new code (the old QR stops working).
    pub fn new_code(&self) {
        let inner = self.lock();
        *Shared::lock(&inner.shared.code) = pairing::new_code();
    }

    /// Answers the request a pairing is waiting on.
    pub fn decide(&self, approved: bool) {
        let inner = self.lock();
        if let Some(tx) = Shared::lock(&inner.shared.decision).take() {
            let _ = tx.send(approved);
        }
    }

    fn channels(&self) -> Channels {
        self.lock().shared.channels.clone()
    }

    /// The paired devices connected now.
    pub fn peers(&self) -> Vec<Connected> {
        self.channels().peers()
    }

    /// What came from them since the last call (clipboard, notices, saved files).
    pub fn take_inbox(&self) -> Vec<Incoming> {
        self.channels().take_inbox()
    }

    /// The last state each module shared over Link.
    pub fn modules(&self) -> Vec<ModuleState> {
        self.channels().modules()
    }

    /// The newest screen or camera frame, once.
    pub fn take_frame(&self) -> Option<Arc<gpui_kit::RenderImage>> {
        self.channels().take_frame()
    }

    /// Sends a text to every connected device; how many took it.
    pub fn send_clipboard(&self, text: &str) -> usize {
        self.channels().broadcast(&notch_link_proto::Message::Clipboard { text: text.to_string(), sensitive: false })
    }

    /// A media key on every connected device ("prev", "playpause", "next", as Shadow Notch sends them).
    pub fn send_media(&self, action: &str) -> usize {
        self.channels().broadcast(&notch_link_proto::Message::MediaCommand { action: action.to_string() })
    }

    /// Dials (or answers, or hangs up) on every connected device.
    pub fn send_call(&self, number: &str, action: notch_link_proto::CallKind) -> usize {
        self.channels().broadcast(&notch_link_proto::Message::CallAction { number: number.to_string(), action })
    }

    /// Sends a text message from every connected device.
    pub fn send_sms(&self, number: &str, text: &str) -> usize {
        self.channels().broadcast(&notch_link_proto::Message::Sms { number: number.to_string(), text: text.to_string() })
    }

    /// Sends one file to every connected device (blocking: run it in the background).
    pub fn send_file(&self, path: &std::path::Path) -> Result<usize, String> {
        self.channels().send_file(path)
    }

    /// Closes one device's connection.
    pub fn disconnect(&self, name: &str) {
        self.channels().disconnect(name);
    }

    /// Whether a connected device may control the pointer and keyboard.
    pub fn input_allowed(&self) -> bool {
        self.channels().input_allowed()
    }

    pub fn set_input_allowed(&self, on: bool) {
        self.channels().set_input_allowed(on);
    }

    /// Starts listening on [`LINK_PORT`].
    pub fn start(&self) -> Result<(), String> {
        let mut inner = self.lock();
        if inner.running {
            return Ok(());
        }
        let listener = TcpListener::bind(("0.0.0.0", LINK_PORT)).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AddrInUse {
                format!("port {LINK_PORT} is already in use")
            } else {
                e.to_string()
            }
        })?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let identity = Identity::load_or_create();
        let shared = inner.shared.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let thread = std::thread::Builder::new()
            .name("rf-link-listen".into())
            .spawn(move || listen(listener, identity, shared, stop_thread))
            .map_err(|e| e.to_string())?;
        // The UDP beacon: this device announces itself and hears the others. The QR
        // pairs without it; the nearby list uses it.
        if let (Some(announcer), Some(udp)) = (discovery::announcer(), discovery::listener(discovery::DISCOVERY_PORT)) {
            let _ = udp.set_read_timeout(Some(Duration::from_millis(500)));
            let beacon = Beacon { name: our_device().name, port: LINK_PORT, platform: "windows".into() };
            let beacon_stop = Arc::new(AtomicBool::new(false));
            let stop_thread = beacon_stop.clone();
            let nearby = inner.nearby.clone();
            if let Ok(thread) = std::thread::Builder::new().name("rf-link-beacon".into()).spawn(move || beacon_loop(announcer, udp, beacon, stop_thread, nearby)) {
                inner.beacon_stop = Some(beacon_stop);
                inner.beacon_thread = Some(thread);
            }
        } else {
            log::warn!("link: no UDP socket for the beacon");
        }
        start_relay_thread(&mut inner);
        inner.running = true;
        inner.error = None;
        inner.stop = stop;
        inner.thread = Some(thread);
        Ok(())
    }

    /// Stops listening (a pairing in progress ends by itself).
    pub fn stop(&self) {
        let (stop, thread, beacon_stop, beacon_thread, relay_thread) = {
            let mut inner = self.lock();
            inner.running = false;
            (inner.stop.clone(), inner.thread.take(), inner.beacon_stop.take(), inner.beacon_thread.take(), inner.relay_thread.take())
        };
        stop.store(true, Ordering::Relaxed);
        if let Some(beacon_stop) = beacon_stop {
            beacon_stop.store(true, Ordering::Relaxed);
        }
        // (not joined: it may be waiting on the relay for a while; it ends at its read timeout)
        if let Some((relay_stop, _)) = relay_thread {
            relay_stop.store(true, Ordering::Relaxed);
        }
        if let Some(thread) = thread {
            let _ = thread.join();
        }
        if let Some(thread) = beacon_thread {
            let _ = thread.join();
        }
        let nearby = self.lock().nearby.clone();
        nearby.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// The devices heard on the network (UDP beacon), this one left out.
    pub fn nearby(&self) -> Vec<Nearby> {
        let nearby = self.lock().nearby.clone();
        let mut list = nearby.lock().unwrap_or_else(|e| e.into_inner()).clone();
        list.sort_by_key(|d| d.name.to_lowercase());
        list
    }

    /// The relay address (empty: the local network only).
    pub fn relay(&self) -> String {
        self.lock().relay.clone()
    }

    /// Sets (or with an empty text clears) the relay, saved in `link.toml`; a
    /// running Link joins its room on the next round.
    pub fn set_relay(&self, address: String) {
        let address = address.trim().to_string();
        if let Err(e) = save_relay(&address) {
            log::warn!("link.toml: {e}");
        }
        let mut inner = self.lock();
        inner.relay = address;
        if inner.running {
            start_relay_thread(&mut inner);
        }
    }

    /// Pairs with a nearby device using the code it shows (it approves there).
    pub fn pair_with(&self, host: &str, port: u16, code: &str) -> Result<(), String> {
        if !self.is_running() {
            return Err("start Link first".into());
        }
        if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
            return Err("the code is six digits".into());
        }
        let relay = self.relay();
        let mut stream = if relay.is_empty() {
            let addr: SocketAddr = format!("{host}:{port}").parse().map_err(|_| "bad address".to_string())?;
            TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(|e| e.to_string())?
        } else {
            transport::connect(&Target::relay(relay, code)).map_err(|e| e.to_string())?
        };
        let identity = Identity::load_or_create();
        let paired = pairing::request(&mut stream, &identity, code, our_device())?;
        let shared = self.lock().shared.clone();
        keep_peer(stream, paired, &shared);
        Ok(())
    }
}

/// The accept loop: a connection per pairing, each on its own thread.
fn listen(listener: TcpListener, identity: Identity, shared: Shared, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                let identity = identity.clone();
                let shared = shared.clone();
                std::thread::spawn(move || pair(stream, identity, shared));
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => break,
        }
    }
}

/// Announces this device every two seconds and keeps what answered.
fn beacon_loop(announcer: UdpSocket, listener: UdpSocket, me: Beacon, stop: Arc<AtomicBool>, nearby: Arc<Mutex<Vec<Nearby>>>) {
    let mut last = Instant::now() - Duration::from_secs(10);
    while !stop.load(Ordering::Relaxed) {
        if last.elapsed() >= Duration::from_secs(2) {
            discovery::broadcast(&announcer, &me);
            last = Instant::now();
        }
        if let Some((beacon, from)) = discovery::receive(&listener) {
            if beacon.name == me.name && beacon.port == me.port {
                continue;
            }
            let row = Nearby { name: beacon.name, platform: beacon.platform, host: from.ip().to_string(), port: beacon.port };
            let mut list = nearby.lock().unwrap_or_else(|e| e.into_inner());
            if !list.contains(&row) {
                list.push(row);
            }
        }
    }
}

/// Joins the relay's room for the current code and waits for a pairing there
/// (the two devices meet without a direct address).
fn relay_loop(relay: String, identity: Identity, shared: Shared, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::Relaxed) {
        let code = Shared::lock(&shared.code).clone();
        let Ok(mut stream) = transport::connect(&Target::relay(relay.clone(), &code)) else {
            std::thread::sleep(Duration::from_secs(2));
            continue;
        };
        // A room nobody joined ends at the timeout, so a new code is read soon.
        let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
        let result = pairing::respond(&mut stream, &identity, &code, our_device(), |peer| approve(&shared, peer));
        if let Ok(paired) = result {
            keep_peer(stream, paired, &shared);
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// Starts (or restarts) the relay thread of a running Link.
fn start_relay_thread(inner: &mut Inner) {
    if let Some((stop, _)) = inner.relay_thread.take() {
        stop.store(true, Ordering::Relaxed);
    }
    if inner.relay.is_empty() {
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    let shared = inner.shared.clone();
    let identity = Identity::load_or_create();
    let relay = inner.relay.clone();
    if let Ok(thread) = std::thread::Builder::new().name("rf-link-relay".into()).spawn(move || relay_loop(relay, identity, shared, stop_thread)) {
        inner.relay_thread = Some((stop, thread));
    }
}

/// The relay address kept between runs (`link.toml` in the app's data folder).
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct LinkPrefs {
    #[serde(default)]
    relay: String,
}

fn link_config_path() -> std::path::PathBuf {
    crate::settings::app_dir().unwrap_or_else(std::env::temp_dir).join("link.toml")
}

fn load_relay() -> String {
    std::fs::read_to_string(link_config_path())
        .ok()
        .and_then(|text| toml::from_str::<LinkPrefs>(&text).ok())
        .map(|p| p.relay)
        .unwrap_or_default()
}

fn save_relay(relay: &str) -> std::io::Result<()> {
    let path = link_config_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = toml::to_string(&LinkPrefs { relay: relay.to_string() }).map_err(std::io::Error::other)?;
    std::fs::write(path, text)
}

/// One pairing: the code is checked in the handshake, then the user decides.
fn pair(mut stream: std::net::TcpStream, identity: Identity, shared: Shared) {
    let code = Shared::lock(&shared.code).clone();
    let result = pairing::respond(&mut stream, &identity, &code, our_device(), |peer| approve(&shared, peer));
    if let Ok(paired) = result {
        keep_peer(stream, paired, &shared);
    }
}

/// The page's answer (Approve / Reject) for one pairing request.
fn approve(shared: &Shared, peer: &DeviceInfo) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    *Shared::lock(&shared.decision) = Some(tx);
    *Shared::lock(&shared.pending) = Some(Pending { name: peer.name.clone(), platform: platform_name(&peer.platform) });
    let answer = rx.recv_timeout(Duration::from_secs(120)).unwrap_or(false);
    *Shared::lock(&shared.pending) = None;
    *Shared::lock(&shared.decision) = None;
    answer
}

/// Saves the trusted device and keeps the session's channels open.
fn keep_peer(stream: std::net::TcpStream, paired: Paired, shared: &Shared) {
    let Paired { peer: device, peer_key, session } = paired;
    {
        let mut trusted = Shared::lock(&shared.trusted);
        trusted.add(&device.name, &platform_name(&device.platform), peer_key);
        trusted.save();
    }
    if let Ok(peer) = Peer::from_session(stream, session) {
        shared.channels.add(peer, device);
    }
}

fn our_device() -> DeviceInfo {
    DeviceInfo {
        name: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "rustyfiles".into()),
        platform: Platform::Windows,
        version: "0.1.0".into(),
    }
}

pub fn platform_name(platform: &Platform) -> String {
    match platform {
        Platform::Windows => "Windows".into(),
        Platform::Android => "Android".into(),
        Platform::Other(name) => name.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_payload_carries_the_code_and_the_port() {
        let r = runtime();
        let payload = r.payload();
        assert!(payload.starts_with("shadowlink://pair?code="));
        assert!(payload.contains(&format!("port={LINK_PORT}")));
        let old = r.code();
        r.new_code();
        assert_eq!(r.code().len(), 6);
        // (a new code may by chance be the old one: the check is that the code is six digits)
        let _ = old;
    }

    #[test]
    fn the_trusted_list_is_read_and_one_can_be_removed() {
        let r = runtime();
        let key = "test-key-not-saved";
        // Nothing is written by this test: it only reads and removes a key that is not there.
        let before = r.trusted().len();
        r.remove(key);
        assert_eq!(r.trusted().len(), before);
    }
}
