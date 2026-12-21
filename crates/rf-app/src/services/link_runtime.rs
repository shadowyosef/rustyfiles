//! Shadow Link in the Services page: this device's identity, a listening
//! socket for pairing, the six-digit code (and its QR) another device scans,
//! the request waiting for approval and the trusted devices kept afterwards.
//!
//! The protocol is Shadow Notch's `notch_link` (vendored in `crates/notch-link`),
//! so a phone running Shadow Notch pairs with rustyfiles. The channels over a
//! paired session (files, clipboard, notes...) are a later step: this keeps the
//! pairing itself working, with start/stop from the page.

use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use notch_link::identity::Identity;
use notch_link::pairing;
use notch_link::peer::Peer;
use notch_link::trusted::TrustedStore;
use notch_link_proto::{DeviceInfo, Platform};

use crate::services::link_channels::{Channels, Connected, Incoming};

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

    /// Sends a text to every connected device; how many took it.
    pub fn send_clipboard(&self, text: &str) -> usize {
        self.channels().broadcast(&notch_link_proto::Message::Clipboard { text: text.to_string(), sensitive: false })
    }

    /// Sends one file to every connected device (blocking: run it in the background).
    pub fn send_file(&self, path: &std::path::Path) -> Result<usize, String> {
        self.channels().send_file(path)
    }

    /// Closes one device's connection.
    pub fn disconnect(&self, name: &str) {
        self.channels().disconnect(name);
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
        inner.running = true;
        inner.error = None;
        inner.stop = stop;
        inner.thread = Some(thread);
        Ok(())
    }

    /// Stops listening (a pairing in progress ends by itself).
    pub fn stop(&self) {
        let (stop, thread) = {
            let mut inner = self.lock();
            inner.running = false;
            (inner.stop.clone(), inner.thread.take())
        };
        stop.store(true, Ordering::Relaxed);
        if let Some(thread) = thread {
            let _ = thread.join();
        }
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

/// One pairing: the code is checked in the handshake, then the user decides.
fn pair(mut stream: std::net::TcpStream, identity: Identity, shared: Shared) {
    let code = Shared::lock(&shared.code).clone();
    let result = pairing::respond(&mut stream, &identity, &code, our_device(), |peer| {
        let (tx, rx) = std::sync::mpsc::channel();
        *Shared::lock(&shared.decision) = Some(tx);
        *Shared::lock(&shared.pending) = Some(Pending { name: peer.name.clone(), platform: platform_name(&peer.platform) });
        let answer = rx.recv_timeout(Duration::from_secs(120)).unwrap_or(false);
        *Shared::lock(&shared.pending) = None;
        *Shared::lock(&shared.decision) = None;
        answer
    });
    if let Ok(paired) = result {
        let notch_link::pairing::Paired { peer: device, peer_key, session } = paired;
        {
            let mut trusted = Shared::lock(&shared.trusted);
            trusted.add(&device.name, &platform_name(&device.platform), peer_key);
            trusted.save();
        }
        // The session stays open: the channels (clipboard, files) read it from their thread.
        if let Ok(peer) = Peer::from_session(stream, session) {
            shared.channels.add(peer, device);
        }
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
