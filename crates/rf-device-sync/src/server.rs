//! The listening side: the public handle, the listener, and the state shared
//! with every connection (the per-connection conversation is in `session`).

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::auth::{self, PinGuard};
use crate::history;
use crate::modules;
use crate::paths;
use crate::proto::{self, ClipboardText, Message, ModuleState, Peer};
use crate::session::{self, Shared};
use crate::settings::Settings;

/// What the server did, for the UI or the log. Clipboard text is not here:
/// it goes to the separate `on_clipboard` callback (and is marked sensitive).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Listening; `pin` is what the user types on the other device.
    Started { port: u16, pin: String },
    /// A device asked to pair (the PIN still decides).
    PairingRequest { peer: Peer, addr: String },
    /// A device paired with the right PIN.
    Paired { peer: Peer, addr: String },
    /// A pairing attempt failed (wrong PIN or backoff).
    PairRejected { addr: String, reason: String },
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
    /// Listens on every interface. `settings.port` 0 picks a free port.
    pub fn start(
        settings: Settings,
        on_event: impl Fn(Event) + Send + Sync + 'static,
        on_clipboard: impl Fn(ClipboardText) + Send + Sync + 'static,
        on_module_sync: impl Fn(ModuleState) + Send + Sync + 'static,
    ) -> Result<ServerHandle, String> {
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
        let shared = Arc::new(Shared {
            peer: Peer::local(settings.name),
            pin: pin.clone(),
            roots: paths::shared_roots(&settings.roots),
            allow_write: settings.allow_write,
            allow_clipboard: settings.allow_clipboard,
            tokens: Mutex::new(HashSet::new()),
            writers: Mutex::new(Vec::new()),
            history: history::shared(),
            modules: modules::shared(),
            guard: Mutex::new(PinGuard::default()),
            stop: Arc::clone(&stop),
            on_event: Arc::clone(&on_event),
            on_clipboard: Arc::new(on_clipboard),
            on_module_sync: Arc::new(on_module_sync),
        });
        let accepted = Arc::clone(&shared);
        let thread = std::thread::spawn(move || accept_loop(listener, accepted));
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
        })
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
