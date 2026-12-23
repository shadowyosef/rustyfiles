//! The listening side: the public handle, the listener, and the state shared
//! with every connection (the per-connection conversation is in `session`).

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::auth::{self, PinGuard};
use crate::discovery;
use crate::history;
use crate::logs;
use crate::modules;
use crate::pairing::PendingPairings;
use crate::paths;
use crate::peers::PeerRegistry;
use crate::proto::{self, ClipboardText, DeviceInfo, Message, ModuleState, Peer};
use crate::session::{self, Shared};
use crate::settings::Settings;
use crate::trust::{self, SharedTrust, TrustedPeer};

/// What the server did, for the UI or the log. Clipboard text is not here:
/// it goes to the separate `on_clipboard` callback (and is marked sensitive).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Listening; `pin` is what the user types on the other device.
    Started { port: u16, pin: String },
    /// A device asked to pair with the PIN (the PIN still decides).
    PairingRequest { peer: Peer, addr: String },
    /// A device asks to pair by comparing `code` on both screens: the app
    /// shows it and answers with `ServerHandle::answer_pairing(device, ..)`.
    /// `approval_off` is true when this device's pairing switch was off: the
    /// app should say so in one clear step, and an approval turns the switch
    /// on for the pairing.
    PairingAsk {
        peer: Peer,
        addr: String,
        code: String,
        device: String,
        fingerprint: String,
        approval_off: bool,
    },
    /// A device paired (with the PIN or the code).
    Paired { peer: Peer, addr: String },
    /// A pairing attempt failed (wrong PIN or backoff).
    PairRejected { addr: String, reason: String },
    /// A trusted device was forgotten.
    Unpaired { device: String, name: String },
    /// A connection or request failed; for the log.
    Error { message: String },
}

pub type EventHandler = Arc<dyn Fn(Event) + Send + Sync>;

/// The app's clipboard sink: it puts the text in the OS clipboard, briefly
/// when `sensitive`. The core never touches the clipboard itself.
pub type ClipboardHandler = Arc<dyn Fn(ClipboardText) + Send + Sync>;

/// The app's module-state sink: it hands one module's state to that module
/// (Monefy applies its own snapshot). The core never reads the payload.
pub type ModuleSyncHandler = Arc<dyn Fn(ModuleState) + Send + Sync>;

/// The running server; `stop` (or dropping it) shuts the listener down.
pub struct ServerHandle {
    port: u16,
    url: String,
    pin: String,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    wake: SocketAddr,
    shared: Arc<Shared>,
    beacon_stop: Arc<AtomicBool>,
    beacon: Option<JoinHandle<()>>,
}

impl ServerHandle {
    /// The bound port (useful when the settings asked for 0).
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Where a peer on the local network connects: `device-sync://ip:port`.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The PIN to show the user (a fresh one when the settings had none).
    pub fn pin(&self) -> &str {
        &self.pin
    }

    /// This device's id, as discovery announces it.
    pub fn device(&self) -> &str {
        &self.shared.device
    }

    /// The short fingerprint shown to the user.
    pub fn fingerprint(&self) -> &str {
        &self.shared.fingerprint
    }

    /// The trusted-device store this server uses (shared with the app).
    pub fn trust(&self) -> SharedTrust {
        Arc::clone(&self.shared.trust)
    }

    /// The devices trusted right now.
    pub fn trusted(&self) -> Vec<TrustedPeer> {
        trust::entries(&self.shared.trust)
    }

    /// What a paired device said it is and can do, by device id: the greeting
    /// of a connection that named it (mutual pairing or a trusted token).
    /// `None` when that device has not connected with a name this run.
    pub fn peer_info(&self, device: &str) -> Option<DeviceInfo> {
        self.shared.peers.get(device)
    }

    /// Every paired device's info seen this run, ordered by device id.
    pub fn peer_infos(&self) -> Vec<(String, DeviceInfo)> {
        self.shared.peers.all()
    }

    /// What the server did, oldest first: every connection, pairing message,
    /// approval, saved token and auth result, with its time and peer.
    pub fn logs(&self) -> Vec<crate::LogEntry> {
        logs::entries(&self.shared.logs)
    }

    /// Turns mutual-code pairing on or off while running: the app's switch.
    /// Off keeps the PIN flow only.
    pub fn set_pairing_enabled(&self, enabled: bool) {
        self.shared.pairing_enabled.store(enabled, Ordering::SeqCst);
    }

    /// Whether mutual-code pairing is on right now.
    pub fn pairing_enabled(&self) -> bool {
        self.shared.pairing_enabled.load(Ordering::SeqCst)
    }

    /// Turns writing into the shared folders on or off while running: the
    /// app's switch. The greeting already sent keeps what it said.
    pub fn set_allow_write(&self, allowed: bool) {
        self.shared.allow_write.store(allowed, Ordering::SeqCst);
    }

    /// Whether a paired device may write into the shared folders right now.
    pub fn allow_write(&self) -> bool {
        self.shared.allow_write.load(Ordering::SeqCst)
    }

    /// Turns clipboard exchange on or off while running: the app's switch.
    pub fn set_allow_clipboard(&self, allowed: bool) {
        self.shared.allow_clipboard.store(allowed, Ordering::SeqCst);
    }

    /// Whether a paired device may exchange clipboard text right now.
    pub fn allow_clipboard(&self) -> bool {
        self.shared.allow_clipboard.load(Ordering::SeqCst)
    }

    /// The user's answer to a `PairingAsk`; false when there is no such ask
    /// (already answered or timed out).
    pub fn answer_pairing(&self, device: &str, approve: bool) -> bool {
        self.shared
            .pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .answer(device, approve)
    }

    /// Forgets a trusted device here (its token is no longer accepted).
    /// Returns whether there was an entry. The caller may also tell the
    /// device: see `Client::unpair`.
    pub fn unpair(&self, device: &str) -> Result<bool, String> {
        Ok(trust::remove(&self.shared.trust, device)?.is_some())
    }

    /// The last clipboard texts received from paired devices, newest first.
    pub fn clipboard_history(&self) -> Vec<ClipboardText> {
        history::items(&self.shared.history)
    }

    /// The last state of each module received from paired devices, newest
    /// first.
    pub fn module_states(&self) -> Vec<ModuleState> {
        modules::items(&self.shared.modules)
    }

    /// The last state of one module, if any.
    pub fn module_state(&self, module: &str) -> Option<ModuleState> {
        modules::get(&self.shared.modules, module)
    }

    /// Sends clipboard text to every paired connection; returns how many got
    /// it. This is a local user action, so `allow_clipboard` (which guards
    /// what we accept) does not stop it.
    pub fn send_clipboard(&self, text: &str) -> usize {
        self.send_clipboard_marked(text, false)
    }

    /// Like [`send_clipboard`](Self::send_clipboard) with the sensitive mark.
    pub fn send_clipboard_marked(&self, text: &str, sensitive: bool) -> usize {
        let message = Message::Clipboard {
            text: text.to_string(),
            sensitive,
        };
        let writers = self
            .shared
            .writers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let mut sent = 0;
        for writer in writers {
            let mut stream = writer
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if proto::send(&mut *stream, &message).is_ok() {
                sent += 1;
            }
        }
        sent
    }

    /// Stops accepting connections. Open connections end when their peers
    /// disconnect (or the process exits).
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.beacon_stop.store(true, Ordering::SeqCst);
        if let Some(beacon) = self.beacon.take() {
            let _ = beacon.join();
        }
        if let Some(thread) = self.thread.take() {
            // A throwaway connection wakes the blocking accept.
            let _ = TcpStream::connect(self.wake);
            let _ = thread.join();
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The entry point: `Server::start(settings, on_event, on_clipboard,
/// on_module_sync)`.
pub struct Server;

impl Server {
    /// Listens on every interface with a trust store kept in memory only:
    /// right for a run without a config folder, but trust is lost on exit.
    /// Apps pass their own with [`Server::start_with_trust`].
    ///
    /// `settings.port` 0 picks a free port.
    pub fn start(
        settings: Settings,
        on_event: impl Fn(Event) + Send + Sync + 'static,
        on_clipboard: impl Fn(ClipboardText) + Send + Sync + 'static,
        on_module_sync: impl Fn(ModuleState) + Send + Sync + 'static,
    ) -> Result<ServerHandle, String> {
        Self::start_with_trust(
            settings,
            trust::shared_memory(),
            on_event,
            on_clipboard,
            on_module_sync,
        )
    }

    /// Like [`start`](Self::start) with the app's trusted-device store:
    /// mutual pairing saves into it and the tokens in it are accepted, so
    /// trust survives a restart.
    pub fn start_with_trust(
        mut settings: Settings,
        trust: SharedTrust,
        on_event: impl Fn(Event) + Send + Sync + 'static,
        on_clipboard: impl Fn(ClipboardText) + Send + Sync + 'static,
        on_module_sync: impl Fn(ModuleState) + Send + Sync + 'static,
    ) -> Result<ServerHandle, String> {
        let device = settings.ensure_device()?;
        let fingerprint = settings.fingerprint();
        // Mutual pairing needs a token of our own to send to the peer.
        trust::ensure_own_token(&trust)?;
        let listener = TcpListener::bind(("0.0.0.0", settings.port))
            .map_err(|error| format!("cannot listen on port {}: {error}", settings.port))?;
        let port = listener
            .local_addr()
            .map_err(|error| error.to_string())?
            .port();
        let pin = if settings.pin.trim().is_empty() {
            auth::new_pin()?
        } else {
            settings.pin.clone()
        };
        let on_event: EventHandler = Arc::new(on_event);
        let stop = Arc::new(AtomicBool::new(false));
        // The greeting tells the other side what we are and allow, so it
        // matches the switches this server actually enforces.
        let mut peer = Peer::local(settings.name.clone());
        if settings.info != DeviceInfo::default() {
            peer.info = settings.info.clone();
        }
        peer.info.permissions = settings.permissions();
        let shared = Arc::new(Shared {
            peer,
            device,
            fingerprint,
            pin: pin.clone(),
            roots: paths::shared_roots(&settings.roots),
            allow_write: AtomicBool::new(settings.allow_write),
            allow_clipboard: AtomicBool::new(settings.allow_clipboard),
            pairing_enabled: AtomicBool::new(settings.pairing_enabled),
            // Only tokens issued by a PIN pairing in this run: a trusted
            // device's token is checked against the trust store itself.
            tokens: Mutex::new(std::collections::HashSet::new()),
            trust,
            pending: Mutex::new(PendingPairings::default()),
            writers: Mutex::new(Vec::new()),
            peers: PeerRegistry::default(),
            history: history::shared(),
            modules: modules::shared(),
            guard: Mutex::new(PinGuard::default()),
            logs: logs::shared(),
            stop: Arc::clone(&stop),
            on_event: Arc::clone(&on_event),
            on_clipboard: Arc::new(on_clipboard),
            on_module_sync: Arc::new(on_module_sync),
        });
        let accepted = Arc::clone(&shared);
        let thread = std::thread::spawn(move || accept_loop(listener, accepted));
        // Announce on the LAN so other devices find us without an address.
        // A network without broadcast only loses discovery, not the server.
        let beacon_stop = Arc::new(AtomicBool::new(false));
        let beacon = discovery::Beacon::new(settings.name, port, &shared.device);
        let beacon = discovery::spawn_beacon(
            beacon,
            discovery::broadcast_addr(),
            discovery::BEACON_INTERVAL,
            Arc::clone(&beacon_stop),
        )
        .ok();
        logs::push(
            &shared.logs,
            "this device",
            format!("listening on port {port}"),
        );
        on_event(Event::Started {
            port,
            pin: pin.clone(),
        });
        Ok(ServerHandle {
            port,
            url: format!("device-sync://{}:{port}", local_ip()),
            pin,
            stop,
            thread: Some(thread),
            wake: SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
            shared,
            beacon_stop,
            beacon,
        })
    }

    /// Starts the server with the app unless the user stopped it (the
    /// `server_auto_start` setting). `None` means it stays off.
    pub fn start_if_enabled(
        settings: Settings,
        trust: SharedTrust,
        on_event: impl Fn(Event) + Send + Sync + 'static,
        on_clipboard: impl Fn(ClipboardText) + Send + Sync + 'static,
        on_module_sync: impl Fn(ModuleState) + Send + Sync + 'static,
    ) -> Result<Option<ServerHandle>, String> {
        if !settings.server_auto_start {
            return Ok(None);
        }
        Self::start_with_trust(settings, trust, on_event, on_clipboard, on_module_sync).map(Some)
    }
}

fn accept_loop(listener: TcpListener, shared: Arc<Shared>) {
    for incoming in listener.incoming() {
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }
        let Ok(stream) = incoming else { continue };
        let shared = Arc::clone(&shared);
        std::thread::spawn(move || {
            if let Err(message) = session::serve(Arc::clone(&shared), stream) {
                (shared.on_event)(Event::Error { message });
            }
        });
    }
}

/// The LAN address of this device. A UDP "connect" sends no packet; it only
/// asks the OS which local address it would use.
fn local_ip() -> IpAddr {
    if let Ok(socket) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        && socket.connect((Ipv4Addr::new(8, 8, 8, 8), 80)).is_ok()
        && let Ok(addr) = socket.local_addr()
        && !addr.ip().is_unspecified()
    {
        return addr.ip();
    }
    IpAddr::V4(Ipv4Addr::LOCALHOST)
}
