//! The connecting side: one TCP connection, requests in order, and a queue
//! of clipboard pushes the caller drains.

use std::collections::VecDeque;
use std::io::{BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;

use crate::history::{self, SharedHistory};
use crate::proto::{self, ClipboardText, Entry, Message, ModuleState, Peer, Root};
use crate::trust::{self, SharedTrust, TrustedPeer};

/// A connection to one Device Sync server.
pub struct Client {
    input: BufReader<TcpStream>,
    out: TcpStream,
    /// This device, as introduced to the other side.
    local: Peer,
    peer: Peer,
    token: Option<String>,
    /// Clipboard pushes that arrived while waiting for another reply.
    clipboard: VecDeque<ClipboardText>,
    /// Module states that arrived while waiting for another reply.
    modules: VecDeque<ModuleState>,
    history: SharedHistory,
}

impl Client {
    /// Connects and exchanges `Hello`; nothing is authorized yet.
    pub fn connect(addr: impl ToSocketAddrs, peer: Peer) -> Result<Self, String> {
        let stream =
            TcpStream::connect(addr).map_err(|error| format!("cannot connect: {error}"))?;
        stream.set_nodelay(true).ok();
        let mut out = stream.try_clone().map_err(|error| error.to_string())?;
        let mut input = BufReader::new(stream);
        let local = peer;
        proto::send(&mut out, &Message::Hello(local.clone()))
            .map_err(|error| error.to_string())?;
        let peer = match proto::recv(&mut input).map_err(|error| error.to_string())? {
            Some(Message::Hello(peer)) => peer,
            Some(other) => return Err(format!("unexpected greeting: {}", other.kind())),
            None => return Err("connection closed during greeting".to_string()),
        };
        Ok(Self {
            input,
            out,
            local,
            peer,
            token: None,
            clipboard: VecDeque::new(),
            modules: VecDeque::new(),
            history: history::shared(),
        })
    }

    /// The other device, as it introduced itself.
    pub fn peer(&self) -> &Peer {
        &self.peer
    }

    /// The token kept from pairing (or auth).
    pub fn token(&self) -> Option<&str> {
        self.token.as_deref()
    }

    /// The clipboard texts received so far, newest first.
    pub fn clipboard_history(&self) -> Vec<ClipboardText> {
        history::items(&self.history)
    }

    /// Pairs with the PIN the other device shows, and keeps the token.
    pub fn pair(&mut self, pin: &str) -> Result<Peer, String> {
        self.send(&Message::PairRequest {
            pin: pin.to_string(),
        })?;
        match self.recv_raw()? {
            Message::PairAccepted { token, peer } => {
                self.token = Some(token);
                self.peer = peer.clone();
                Ok(peer)
            }
            Message::PairRejected { reason } => Err(reason),
            other => Err(format!("unexpected pairing reply: {}", other.kind())),
        }
    }

    /// Pairs by comparing a 6-digit code on both screens (mutual pairing).
    ///
    /// `device` is this device's id and `trust` keeps its token and the
    /// devices it knows; `approve` shows the code and returns the user's
    /// answer. The initiator approves before the ask goes out, so a refused
    /// ask never reaches the peer. On success the other device is saved in
    /// `trust` (the other side saved us already) and the connection is
    /// authenticated.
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
        if !approve(&code) {
            return Err("the user rejected".to_string());
        }
        let fingerprint = crate::identity::fingerprint(device);
        self.send(&Message::PairAsk {
            peer: self.local.clone(),
            code,
            device: device.to_string(),
            fingerprint: fingerprint.clone(),
        })?;
        self.send(&Message::PairApprove {
            token: token.clone(),
            device: device.to_string(),
            fingerprint,
        })?;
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
                    return Ok(trusted);
                }
                Message::PairRejected { reason } => return Err(reason),
                Message::Error { message } => return Err(message),
                Message::Clipboard { text, sensitive } => {
                    self.keep(ClipboardText { text, sensitive });
                }
                other => {
                    return Err(format!("unexpected pairing reply: {}", other.kind()));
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
        loop {
            match self.recv_raw()? {
                Message::Unpaired { device: forgotten } => {
                    if forgotten == device {
                        return Ok(());
                    }
                    return Err("the other device forgot another device".to_string());
                }
                Message::Error { message } => return Err(message),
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
        self.send(&Message::Roots)?;
        match self.recv_raw()? {
            Message::RootsList { .. } => {
                self.token = Some(token.to_string());
                Ok(())
            }
            Message::Error { message } => Err(message),
            other => Err(format!("unexpected auth reply: {}", other.kind())),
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
                } => self.modules.push_back(ModuleState { module, kind, payload }),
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

    fn send(&mut self, message: &Message) -> Result<(), String> {
        proto::send(&mut self.out, message).map_err(|error| error.to_string())
    }

    fn recv_raw(&mut self) -> Result<Message, String> {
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
                } => self.modules.push_back(ModuleState { module, kind, payload }),
                other => return Ok(other),
            }
        }
    }

    fn keep(&mut self, item: ClipboardText) {
        history::push(&self.history, item.clone());
        self.clipboard.push_back(item);
    }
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
