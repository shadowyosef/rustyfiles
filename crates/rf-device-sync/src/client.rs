//! The connecting side: one TCP connection, requests in order, and a queue
//! of clipboard pushes the caller drains.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::time::Duration;

use crate::history::{self, SharedHistory};
use crate::logs::{self, SharedLog};
use crate::proto::{self, ClipboardText, DeviceInfo, Entry, Message, ModuleState, Peer, Root};
use crate::trust::{self, SharedTrust, TrustedPeer};

/// How long one TCP attempt may take before it is tried again. The OS
/// retransmits a lost SYN only after seconds (Windows: 3 s, 9 s, then 21 s),
/// which is where a pairing's ~20 s wait came from when Wi-Fi power save
/// dropped the first ones; a fresh attempt sends a new SYN at once.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
/// Attempts per address. Windows reports a refused connection as a timeout
/// through `connect_timeout`, so the worst case for a closed port is this
/// many seconds - still far below the 20 s one lost SYN would cost.
const CONNECT_TRIES: u32 = 5;

/// A connection to one Device Sync server.
pub struct Client {
    input: BufReader<TcpStream>,
    out: TcpStream,
    /// This device, as introduced to the other side.
    local: Peer,
    peer: Peer,
    /// The server's address, for the log lines.
    addr: String,
    /// What this connection did, for the app's log and a bug report.
    logs: SharedLog,
    token: Option<String>,
    /// Clipboard pushes that arrived while waiting for another reply.
    clipboard: VecDeque<ClipboardText>,
    /// Module states that arrived while waiting for another reply.
    modules: VecDeque<ModuleState>,
    /// Messages read ahead by [`poll`](Self::poll) that a later request takes.
    pending: VecDeque<Message>,
    history: SharedHistory,
}

impl Client {
    /// Connects and exchanges `Hello`; nothing is authorized yet.
    pub fn connect(addr: impl ToSocketAddrs, peer: Peer) -> Result<Self, String> {
        let stream = connect_tcp(addr)?;
        let addr = stream
            .peer_addr()
            .map(|addr| addr.to_string())
            .unwrap_or_default();
        stream.set_nodelay(true).ok();
        let mut out = stream.try_clone().map_err(|error| error.to_string())?;
        let mut input = BufReader::new(stream);
        let local = peer;
        let logs = logs::shared();
        logs::push(&logs, &addr, "connected: Hello sent");
        proto::send(&mut out, &Message::Hello(local.clone())).map_err(|error| error.to_string())?;
        let peer = match proto::recv(&mut input).map_err(|error| error.to_string())? {
            Some(Message::Hello(peer)) => peer,
            Some(other) => {
                logs::push(
                    &logs,
                    &addr,
                    format!("unexpected greeting: {}", other.kind()),
                );
                return Err(format!("unexpected greeting: {}", other.kind()));
            }
            None => {
                logs::push(&logs, &addr, "connection closed during greeting");
                return Err("connection closed during greeting".to_string());
            }
        };
        logs::push(
            &logs,
            &format!("{} ({addr})", peer.name),
            format!("Hello received: {} {}", peer.platform, peer.version),
        );
        Ok(Self {
            input,
            out,
            local,
            peer,
            addr,
            logs,
            token: None,
            clipboard: VecDeque::new(),
            modules: VecDeque::new(),
            pending: VecDeque::new(),
            history: history::shared(),
        })
    }

    /// The other device, as it introduced itself.
    pub fn peer(&self) -> &Peer {
        &self.peer
    }

    /// What the other device is and can do: its greeting's info (storage,
    /// battery, permissions), refreshed by a pairing reply.
    pub fn peer_info(&self) -> &DeviceInfo {
        &self.peer.info
    }

    /// The token kept from pairing (or auth).
    pub fn token(&self) -> Option<&str> {
        self.token.as_deref()
    }

    /// What this connection did, oldest first: connects, pairing messages,
    /// approvals, saved tokens and auth results.
    pub fn logs(&self) -> Vec<crate::LogEntry> {
        logs::entries(&self.logs)
    }

    /// The clipboard texts received so far, newest first.
    pub fn clipboard_history(&self) -> Vec<ClipboardText> {
        history::items(&self.history)
    }

    /// Takes the clipboard texts queued by the replies so far, in arrival
    /// order, without blocking: the app drains them on its timer instead of
    /// waiting on the socket. A text that arrives on an idle connection is
    /// read with the next request (or [`recv_clipboard`](Self::recv_clipboard)).
    pub fn take_clipboard(&mut self) -> Vec<ClipboardText> {
        self.clipboard.drain(..).collect()
    }

    /// Pairs with the PIN the other device shows, and keeps the token.
    pub fn pair(&mut self, pin: &str) -> Result<Peer, String> {
        self.send(&Message::PairRequest {
            pin: pin.to_string(),
        })?;
        self.note("PairRequest sent (PIN)");
        match self.recv_raw()? {
            Message::PairAccepted { token, peer } => {
                self.note(format!("PairAccepted: token saved, peer {}", peer.name));
                self.token = Some(token);
                self.peer = peer.clone();
                Ok(peer)
            }
            Message::PairRejected { reason } => {
                self.note(format!("PairRejected: {reason}"));
                Err(reason)
            }
            other => {
                self.note(format!("unexpected pairing reply: {}", other.kind()));
                Err(format!("unexpected pairing reply: {}", other.kind()))
            }
        }
    }

    /// Pairs by comparing a 6-digit code on both screens (mutual pairing).
    ///
    /// `device` is this device's id and `trust` keeps its token and the
    /// devices it knows; `approve` shows the code and returns the user's
    /// answer. The ask goes out first, so the other screen shows the same
    /// code at once while this user is still deciding; a refusal is sent back
    /// as `PairRejected` and leaves nothing. On success the other device is
    /// saved in `trust` (the other side saved us already) and the connection
    /// is authenticated.
    pub fn pair_mutual(
        &mut self,
        device: &str,
        trust: &SharedTrust,
        approve: impl FnOnce(&str) -> bool,
    ) -> Result<TrustedPeer, String> {
        let token = trust::ensure_own_token(trust)?;
        if device.is_empty() || token.is_empty() {
            return Err("the device id and token are needed to pair".to_string());
        }
        let code = crate::pairing::new_code()?;
        let fingerprint = crate::identity::fingerprint(device);
        self.send(&Message::PairAsk {
            peer: self.local.clone(),
            code: code.clone(),
            device: device.to_string(),
            fingerprint: fingerprint.clone(),
        })?;
        self.note(format!("PairAsk sent (code {code})"));
        if !approve(&code) {
            // The ask is already out: the other side must know it is over.
            self.send(&Message::PairRejected {
                reason: "the user rejected".to_string(),
            })?;
            self.note("the user rejected: PairRejected sent");
            return Err("the user rejected".to_string());
        }
        self.note("the user approved");
        self.send(&Message::PairApprove {
            token: token.clone(),
            device: device.to_string(),
            fingerprint,
        })?;
        self.note("PairApprove sent");
        loop {
            match self.recv_raw()? {
                Message::PairApprove {
                    token: peer_token,
                    device: peer_device,
                    fingerprint,
                } => {
                    // This connection now speaks as the paired device, and
                    // our own token is what we present next time.
                    self.token = Some(token);
                    let trusted = TrustedPeer {
                        device: peer_device,
                        name: self.peer.name.clone(),
                        token: peer_token,
                        fingerprint,
                    };
                    trust::save(trust, trusted.clone())?;
                    self.note(format!(
                        "PairApprove received: {} trusted, token saved",
                        trusted.device
                    ));
                    return Ok(trusted);
                }
                Message::PairRejected { reason } => {
                    self.note(format!("PairRejected: {reason}"));
                    return Err(reason);
                }
                Message::Error { message } => {
                    self.note(format!("pairing error: {message}"));
                    return Err(message);
                }
                Message::Clipboard { text, sensitive } => {
                    self.keep(ClipboardText { text, sensitive });
                }
                other => {
                    let text = format!("unexpected pairing reply: {}", other.kind());
                    self.note(text.clone());
                    return Err(text);
                }
            }
        }
    }

    /// Asks the connected device to forget this one (`device` is this
    /// device's id). The caller also removes it from its own trust store:
    /// see `ServerHandle::unpair`.
    pub fn unpair(&mut self, device: &str) -> Result<(), String> {
        self.send(&Message::Unpair {
            device: device.to_string(),
        })?;
        self.note("Unpair sent");
        loop {
            match self.recv_raw()? {
                Message::Unpaired { device: forgotten } => {
                    if forgotten == device {
                        self.note("Unpaired: the other side forgot us");
                        return Ok(());
                    }
                    return Err("the other device forgot another device".to_string());
                }
                Message::Error { message } => {
                    self.note(format!("unpair refused: {message}"));
                    return Err(message);
                }
                Message::Clipboard { text, sensitive } => {
                    self.keep(ClipboardText { text, sensitive });
                }
                other => return Err(format!("unexpected unpair reply: {}", other.kind())),
            }
        }
    }

    /// Proves an earlier pairing on a fresh connection.
    ///
    /// A wrong token closes the connection on the server, so a failed auth
    /// leaves this client unusable - connect again.
    pub fn auth(&mut self, token: &str) -> Result<(), String> {
        self.send(&Message::Auth {
            token: token.to_string(),
        })?;
        self.note("Auth sent");
        self.send(&Message::Roots)?;
        match self.recv_raw()? {
            Message::RootsList { .. } => {
                self.token = Some(token.to_string());
                self.note("Auth ok: token saved");
                Ok(())
            }
            Message::Error { message } => {
                self.note(format!("Auth refused: {message}"));
                Err(message)
            }
            other => {
                let text = format!("unexpected auth reply: {}", other.kind());
                self.note(text.clone());
                Err(text)
            }
        }
    }

    /// The folders the other device shares.
    pub fn roots(&mut self) -> Result<Vec<Root>, String> {
        self.send(&Message::Roots)?;
        match self.request()? {
            Message::RootsList { roots } => Ok(roots),
            Message::Error { message } => Err(message),
            other => Err(format!("unexpected reply: {}", other.kind())),
        }
    }

    /// Lists one folder, addressed as `label/relative/path`.
    pub fn list(&mut self, path: &str) -> Result<Vec<Entry>, String> {
        self.send(&Message::List {
            path: path.to_string(),
        })?;
        match self.request()? {
            Message::Entries { entries, .. } => Ok(entries),
            Message::Error { message } => Err(message),
            other => Err(format!("unexpected reply: {}", other.kind())),
        }
    }

    /// Downloads `path` into `dest` (parent folders are created) and returns
    /// the size the other device reported.
    pub fn read_to_file(&mut self, path: &str, dest: impl AsRef<Path>) -> Result<u64, String> {
        let dest = dest.as_ref();
        self.send(&Message::Read {
            path: path.to_string(),
        })?;
        if let Some(parent) = dest
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
        }
        let mut file = std::fs::File::create(dest)
            .map_err(|error| format!("cannot create {}: {error}", dest.display()))?;
        let result = receive_file(self, &mut file);
        if result.is_err() {
            // No half file left behind for the next attempt to trip over.
            let _ = std::fs::remove_file(dest);
        }
        result
    }

    /// Uploads a local file; the other device must allow writing.
    pub fn write_file(&mut self, path: &str, local: impl AsRef<Path>) -> Result<(), String> {
        let local = local.as_ref();
        let mut file = std::fs::File::open(local)
            .map_err(|error| format!("cannot open {}: {error}", local.display()))?;
        let size = file.metadata().map_err(|error| error.to_string())?.len();
        self.send(&Message::Write {
            path: path.to_string(),
            size,
        })?;
        let mut buffer = vec![0u8; proto::CHUNK];
        loop {
            let read = file.read(&mut buffer).map_err(|error| error.to_string())?;
            if read == 0 {
                break;
            }
            self.send(&Message::WriteChunk {
                data: proto::encode_bytes(&buffer[..read]),
            })?;
        }
        self.send(&Message::WriteDone {
            path: path.to_string(),
        })?;
        match self.request()? {
            Message::WriteDone { .. } => Ok(()),
            Message::Error { message } => Err(message),
            other => Err(format!("unexpected write reply: {}", other.kind())),
        }
    }

    /// Makes one folder (and its parents) under a shared root; the other
    /// device must allow writing.
    pub fn mkdir(&mut self, path: &str) -> Result<(), String> {
        self.send(&Message::Mkdir {
            path: path.to_string(),
        })?;
        self.change_reply()
    }

    /// Renames (or moves) one entry inside the shared roots.
    pub fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        self.send(&Message::Rename {
            from: from.to_string(),
            to: to.to_string(),
        })?;
        self.change_reply()
    }

    /// Deletes one file or folder under a shared root.
    pub fn delete(&mut self, path: &str) -> Result<(), String> {
        self.send(&Message::Delete {
            path: path.to_string(),
        })?;
        self.change_reply()
    }

    /// The reply to a file change: `Done`, or the other device's refusal
    /// (writing off, a path outside the roots).
    fn change_reply(&mut self) -> Result<(), String> {
        match self.request()? {
            Message::Done { .. } => Ok(()),
            Message::Error { message } => Err(message),
            other => Err(format!("unexpected change reply: {}", other.kind())),
        }
    }

    /// Sends clipboard text. `Err` when the other device refuses it (its
    /// `allow_clipboard` is off); an accepted text is echoed as the ack.
    pub fn send_clipboard(&mut self, text: &str) -> Result<(), String> {
        self.send_clipboard_marked(text, false)
    }

    /// Like [`send_clipboard`](Self::send_clipboard) with the sensitive mark:
    /// the other side keeps it briefly and never logs it.
    pub fn send_clipboard_marked(&mut self, text: &str, sensitive: bool) -> Result<(), String> {
        self.send(&Message::Clipboard {
            text: text.to_string(),
            sensitive,
        })?;
        loop {
            match self.recv_raw()? {
                // The echo of our own text is the ack; another clipboard that
                // raced with it is a real push, so keep it and keep waiting.
                Message::Clipboard { text: echoed, .. } if echoed == text => return Ok(()),
                Message::Clipboard { text, sensitive } => {
                    self.keep(ClipboardText { text, sensitive });
                }
                Message::Error { message } => return Err(message),
                other => return Err(format!("unexpected clipboard reply: {}", other.kind())),
            }
        }
    }

    /// Sends one module's state; the server echoes it as the ack after handing
    /// it to the module and keeping it in its ring.
    pub fn send_module_sync(
        &mut self,
        module: &str,
        kind: &str,
        payload: serde_json::Value,
    ) -> Result<(), String> {
        self.send(&Message::ModuleSync {
            module: module.to_string(),
            kind: kind.to_string(),
            payload: payload.clone(),
        })?;
        loop {
            match self.recv_raw()? {
                // The echo of our own state is the ack; other states that
                // raced with it are real pushes, so keep them and keep waiting.
                Message::ModuleSync {
                    module: echoed,
                    kind: echoed_kind,
                    payload: echoed_payload,
                } if echoed == module && echoed_kind == kind && echoed_payload == payload => {
                    return Ok(());
                }
                Message::ModuleSync {
                    module,
                    kind,
                    payload,
                } => self.modules.push_back(ModuleState {
                    module,
                    kind,
                    payload,
                }),
                Message::Clipboard { text, sensitive } => {
                    self.keep(ClipboardText { text, sensitive });
                }
                Message::Error { message } => return Err(message),
                other => {
                    return Err(format!("unexpected module sync reply: {}", other.kind()));
                }
            }
        }
    }

    /// Drains the module states received so far, in arrival order.
    pub fn module_syncs(&mut self) -> Vec<ModuleState> {
        self.modules.drain(..).collect()
    }

    /// Reads what the other device already pushed, without blocking: the
    /// clipboard texts (kept in the history too) and the module states, which
    /// an idle connection would otherwise hold until its next request.
    /// Anything else stays queued for the next request.
    pub fn poll(&mut self) -> Result<Vec<ClipboardText>, String> {
        self.read_ready()?;
        let mut clips = Vec::new();
        let mut rest = VecDeque::new();
        for message in std::mem::take(&mut self.pending) {
            match message {
                Message::Clipboard { text, sensitive } => {
                    let item = ClipboardText { text, sensitive };
                    history::push(&self.history, item.clone());
                    clips.push(item);
                }
                Message::ModuleSync {
                    module,
                    kind,
                    payload,
                } => {
                    self.modules.push_back(ModuleState {
                        module,
                        kind,
                        payload,
                    });
                }
                other => rest.push_back(other),
            }
        }
        self.pending = rest;
        Ok(clips)
    }

    /// Fills `pending` with the complete lines already received; a line that
    /// is not all there yet stays in the reader for the next read.
    fn read_ready(&mut self) -> Result<(), String> {
        self.input
            .get_ref()
            .set_nonblocking(true)
            .map_err(|error| error.to_string())?;
        let result = loop {
            match self.input.fill_buf() {
                Ok([]) => break Ok(()),
                Ok(buffer) => {
                    let Some(end) = buffer.iter().position(|byte| *byte == b'\n') else {
                        break Ok(());
                    };
                    let line = buffer[..end].to_vec();
                    self.input.consume(end + 1);
                    match serde_json::from_slice::<Message>(&line) {
                        Ok(message) => self.pending.push_back(message),
                        Err(error) => break Err(format!("bad message: {error}")),
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break Ok(()),
                Err(error) => break Err(error.to_string()),
            }
        };
        let _ = self.input.get_ref().set_nonblocking(false);
        result
    }

    /// The next clipboard text pushed by the other device: queued first,
    /// then read from the connection (this blocks until one arrives).
    pub fn recv_clipboard(&mut self) -> Result<ClipboardText, String> {
        if let Some(item) = self.clipboard.pop_front() {
            return Ok(item);
        }
        match self.recv_raw()? {
            Message::Clipboard { text, sensitive } => {
                let item = ClipboardText { text, sensitive };
                history::push(&self.history, item.clone());
                Ok(item)
            }
            Message::Error { message } => Err(message),
            other => Err(format!(
                "unexpected {} while waiting for clipboard",
                other.kind()
            )),
        }
    }

    /// The peer as a log line names it: its name and the server's address.
    fn label(&self) -> String {
        if self.addr.is_empty() {
            self.peer.name.clone()
        } else {
            format!("{} ({})", self.peer.name, self.addr)
        }
    }

    /// One line in this connection's ring (and the console).
    fn note(&self, text: impl Into<String>) {
        logs::push(&self.logs, &self.label(), text);
    }

    fn send(&mut self, message: &Message) -> Result<(), String> {
        proto::send(&mut self.out, message).map_err(|error| error.to_string())
    }

    fn recv_raw(&mut self) -> Result<Message, String> {
        if let Some(message) = self.pending.pop_front() {
            return Ok(message);
        }
        proto::recv(&mut self.input)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "connection closed".to_string())
    }

    /// Reads the reply to a request, keeping clipboard and module pushes that
    /// arrive in between (the other device may push at any moment).
    fn request(&mut self) -> Result<Message, String> {
        loop {
            match self.recv_raw()? {
                Message::Clipboard { text, sensitive } => {
                    self.keep(ClipboardText { text, sensitive });
                }
                Message::ModuleSync {
                    module,
                    kind,
                    payload,
                } => self.modules.push_back(ModuleState {
                    module,
                    kind,
                    payload,
                }),
                other => return Ok(other),
            }
        }
    }

    fn keep(&mut self, item: ClipboardText) {
        history::push(&self.history, item.clone());
        self.clipboard.push_back(item);
    }
}

/// Connects to the first reachable address, retrying a timed-out attempt
/// with a fresh SYN. A refusal (the port is closed) is final: retrying cannot
/// change it.
fn connect_tcp(addr: impl ToSocketAddrs) -> Result<TcpStream, String> {
    let addresses: Vec<SocketAddr> = addr
        .to_socket_addrs()
        .map_err(|error| format!("cannot resolve: {error}"))?
        .collect();
    if addresses.is_empty() {
        return Err("cannot connect: no address".to_string());
    }
    let mut last = String::new();
    for _ in 0..CONNECT_TRIES {
        for address in &addresses {
            match TcpStream::connect_timeout(address, CONNECT_TIMEOUT) {
                Ok(stream) => return Ok(stream),
                Err(error) => {
                    if error.kind() == std::io::ErrorKind::ConnectionRefused {
                        return Err(format!("cannot connect: {error}"));
                    }
                    last = error.to_string();
                }
            }
        }
    }
    Err(format!("cannot connect: {last}"))
}

fn receive_file(client: &mut Client, file: &mut std::fs::File) -> Result<u64, String> {
    loop {
        match client.request()? {
            Message::ReadChunk { data, .. } => {
                let bytes = proto::decode_bytes(&data)?;
                file.write_all(&bytes).map_err(|error| error.to_string())?;
            }
            Message::ReadDone { size, .. } => {
                file.flush().map_err(|error| error.to_string())?;
                return Ok(size);
            }
            Message::Error { message } => return Err(message),
            other => return Err(format!("unexpected {} during a read", other.kind())),
        }
    }
}
