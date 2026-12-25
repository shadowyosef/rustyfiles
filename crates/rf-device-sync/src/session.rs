//! One connection's conversation: pairing, then the storage and clipboard
//! requests. The write side is shared with `ServerHandle::send_clipboard`,
//! and a lock keeps both writers from interleaving lines.

use std::collections::HashSet;
use std::io::BufReader;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::auth::{self, PinGuard};
use crate::files;
use crate::history::{self, SharedHistory};
use crate::incoming;
use crate::logs::{self, SharedLog};
use crate::modules::{self, SharedModules};
use crate::mutual;
use crate::pairing::PendingPairings;
use crate::paths::SharedRoot;
use crate::peers::PeerRegistry;
use crate::proto::{self, ClipboardText, Message, ModuleState, Peer, Root};
use crate::server::{ClipboardHandler, Event, EventHandler, ModuleSyncHandler};
use crate::trust::{self, SharedTrust};

/// State shared by the listener, the connection threads and the handle.
pub(crate) struct Shared {
    pub peer: Peer,
    /// This device's id and fingerprint, announced and shown.
    pub device: String,
    pub fingerprint: String,
    pub pin: String,
    pub roots: Vec<SharedRoot>,
    /// Atomic so the app's switches apply to a running server (a file write
    /// or clipboard text already in flight still finishes).
    pub allow_write: AtomicBool,
    pub allow_clipboard: AtomicBool,
    /// May a device pair by comparing a code on both screens? Atomic so the
    /// app's switch applies to a running server without a restart.
    pub pairing_enabled: AtomicBool,
    /// Tokens issued by a PIN pairing on this run (trusted devices are
    /// checked against `trust` directly).
    pub tokens: Mutex<HashSet<String>>,
    /// Whom this device trusts; mutual pairing and unpairing change it.
    pub trust: SharedTrust,
    /// Mutual-pairing asks waiting for the app's answer.
    pub pending: Mutex<PendingPairings>,
    /// One write side per paired connection, for `send_clipboard`.
    pub writers: Mutex<Vec<Arc<Mutex<TcpStream>>>>,
    /// What each paired device said about itself, by device id.
    pub peers: PeerRegistry,
    pub history: SharedHistory,
    pub modules: SharedModules,
    pub guard: Mutex<PinGuard>,
    /// What this server did: connects, pairing messages, approvals, tokens.
    pub logs: SharedLog,
    pub stop: Arc<AtomicBool>,
    pub on_event: EventHandler,
    pub on_clipboard: ClipboardHandler,
    pub on_module_sync: ModuleSyncHandler,
}

/// One connection: greeting, then requests until the peer leaves.
pub(crate) fn serve(shared: Arc<Shared>, stream: TcpStream) -> Result<(), String> {
    let addr = stream
        .peer_addr()
        .map(|addr| addr.ip().to_string())
        .unwrap_or_default();
    logs::push(&shared.logs, &addr, "connection opened");
    let read = stream.try_clone().map_err(|error| error.to_string())?;
    let out = Arc::new(Mutex::new(stream));
    let mut input = BufReader::new(read);
    let result = converse(&shared, &mut input, &out, &addr);
    // A broadcast writer must never outlive its connection.
    shared
        .writers
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .retain(|writer| !Arc::ptr_eq(writer, &out));
    match &result {
        Ok(()) => logs::push(&shared.logs, &addr, "connection closed"),
        Err(error) => logs::push(&shared.logs, &addr, format!("connection failed: {error}")),
    }
    result
}

fn converse(
    shared: &Arc<Shared>,
    input: &mut BufReader<TcpStream>,
    out: &Arc<Mutex<TcpStream>>,
    addr: &str,
) -> Result<(), String> {
    reply(out, &Message::Hello(shared.peer.clone()))?;
    let mut peer: Option<Peer> = None;
    let mut authorized = false;
    // The trusted device whose token this connection presented, if any:
    // `Unpair` may only forget that device.
    let mut authenticated_device: Option<String> = None;
    loop {
        let Some(message) = proto::recv(input).map_err(|error| error.to_string())? else {
            return Ok(());
        };
        match message {
            Message::Hello(hello) => {
                logs::push(
                    &shared.logs,
                    &format!("{} ({addr})", hello.name),
                    format!("Hello received: {} {}", hello.platform, hello.version),
                );
                peer = Some(hello);
            }
            Message::PairRequest { pin } => {
                logs::push(
                    &shared.logs,
                    &peer_label(&peer, addr),
                    "PairRequest received (PIN)",
                );
                let Some(hello) = peer.clone() else {
                    reply(
                        out,
                        &Message::PairRejected {
                            reason: "say hello first".into(),
                        },
                    )?;
                    continue;
                };
                let wait = shared
                    .guard
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .wait(addr);
                if let Some(seconds) = wait {
                    let reason = format!("too many attempts, wait {seconds}s");
                    logs::push(
                        &shared.logs,
                        &peer_label(&peer, addr),
                        format!("PIN refused: {reason}"),
                    );
                    (shared.on_event)(Event::PairRejected {
                        addr: addr.to_string(),
                        reason: reason.clone(),
                    });
                    reply(out, &Message::PairRejected { reason })?;
                    continue;
                }
                (shared.on_event)(Event::PairingRequest {
                    peer: hello.clone(),
                    addr: addr.to_string(),
                });
                if !auth::pin_matches(&pin, &shared.pin) {
                    let seconds = shared
                        .guard
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .fail(addr);
                    let reason = if seconds == 0 {
                        "wrong PIN".to_string()
                    } else {
                        format!("wrong PIN, wait {seconds}s")
                    };
                    logs::push(
                        &shared.logs,
                        &peer_label(&peer, addr),
                        format!("PIN refused: {reason}"),
                    );
                    (shared.on_event)(Event::PairRejected {
                        addr: addr.to_string(),
                        reason: reason.clone(),
                    });
                    reply(out, &Message::PairRejected { reason })?;
                    continue;
                }
                shared
                    .guard
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .success(addr);
                let token = match auth::new_token() {
                    Ok(token) => token,
                    Err(reason) => {
                        reply(out, &Message::PairRejected { reason })?;
                        continue;
                    }
                };
                shared
                    .tokens
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .insert(token.clone());
                authorized = true;
                register_writer(shared, out);
                logs::push(
                    &shared.logs,
                    &peer_label(&peer, addr),
                    "PIN accepted: token issued and saved",
                );
                (shared.on_event)(Event::Paired {
                    peer: hello,
                    addr: addr.to_string(),
                });
                reply(
                    out,
                    &Message::PairAccepted {
                        token,
                        peer: shared.peer.clone(),
                    },
                )?;
            }
            Message::PairAsk {
                peer: ask_peer,
                code,
                device,
                fingerprint,
            } => {
                if let Some(trusted) = mutual::pair(
                    shared,
                    input,
                    out,
                    addr,
                    ask_peer,
                    code,
                    device,
                    fingerprint,
                )? {
                    authorized = true;
                    authenticated_device = Some(trusted.device);
                    register_writer(shared, out);
                }
            }
            Message::Auth { token } => {
                // Trust is read live, not copied at start: forgetting a device
                // must refuse its token at once, without a restart.
                let known = shared
                    .tokens
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .contains(&token)
                    || trust::by_token(&shared.trust, &token).is_some();
                if known {
                    authorized = true;
                    // A trusted token names its device, so an `Unpair` cannot
                    // forget someone else's entry.
                    authenticated_device =
                        trust::by_token(&shared.trust, &token).map(|trusted| trusted.device);
                    // The greeting and the token together name this device.
                    if let (Some(device), Some(hello)) =
                        (authenticated_device.as_deref(), peer.as_ref())
                    {
                        shared.peers.remember(device, &hello.info);
                    }
                    register_writer(shared, out);
                    logs::push(
                        &shared.logs,
                        &peer_label(&peer, addr),
                        format!(
                            "Auth ok: {}",
                            authenticated_device
                                .as_deref()
                                .unwrap_or("a token of this run")
                        ),
                    );
                } else {
                    // A bad token closes the connection: nothing after it can
                    // be trusted, and closing keeps the client's stream clean.
                    logs::push(
                        &shared.logs,
                        &peer_label(&peer, addr),
                        "Auth refused: unknown token",
                    );
                    reply(
                        out,
                        &Message::Error {
                            message: "unknown token".into(),
                        },
                    )?;
                    return Ok(());
                }
            }
            Message::Unpair { device } => {
                logs::push(
                    &shared.logs,
                    &peer_label(&peer, addr),
                    format!("Unpair received for {device}"),
                );
                if !authorized {
                    deny(out)?;
                    continue;
                }
                // Only the device itself may ask to be forgotten: a trusted
                // peer must not be able to wipe another one's entry.
                if authenticated_device.as_deref() != Some(device.as_str()) {
                    reply(
                        out,
                        &Message::Error {
                            message: "only your own device can be forgotten".into(),
                        },
                    )?;
                    continue;
                }
                match trust::remove(&shared.trust, &device) {
                    Ok(removed) => {
                        if let Some(removed) = &removed {
                            logs::push(
                                &shared.logs,
                                &peer_label(&peer, addr),
                                format!("Unpaired: {} forgotten", removed.device),
                            );
                            (shared.on_event)(Event::Unpaired {
                                device: device.clone(),
                                name: removed.name.clone(),
                            });
                        }
                        reply(out, &Message::Unpaired { device })?;
                    }
                    Err(message) => reply(out, &Message::Error { message })?,
                }
            }
            Message::Roots => {
                if !authorized {
                    deny(out)?;
                    continue;
                }
                let roots = shared
                    .roots
                    .iter()
                    .map(|root| Root {
                        label: root.label.clone(),
                        path: root.path.to_string_lossy().into_owned(),
                    })
                    .collect();
                reply(out, &Message::RootsList { roots })?;
            }
            Message::List { path } => {
                if !authorized {
                    deny(out)?;
                    continue;
                }
                match files::list(&shared.roots, &path) {
                    Ok(entries) => reply(out, &Message::Entries { path, entries })?,
                    Err(message) => reply(out, &Message::Error { message })?,
                }
            }
            Message::Read { path, offset, length } => {
                if !authorized {
                    deny(out)?;
                    continue;
                }
                let result = {
                    let mut chunk = |data: &[u8]| {
                        reply(
                            out,
                            &Message::ReadChunk {
                                path: path.clone(),
                                data: proto::encode_bytes(data),
                            },
                        )
                    };
                    files::read_file_range(&shared.roots, &path, offset, length, &mut chunk)
                };
                match result {
                    Ok((size, total)) => reply(
                        out,
                        &Message::ReadDone {
                            path,
                            size,
                            total: Some(total),
                        },
                    )?,
                    Err(message) => reply(out, &Message::Error { message })?,
                }
            }
            Message::Write { path, size, offset } => {
                if !authorized {
                    deny(out)?;
                    continue;
                }
                incoming::receive_write(shared, input, out, path, size, offset)?;
            }
            Message::Mkdir { path } => {
                if !authorized {
                    deny(out)?;
                    continue;
                }
                reply_change(out, &path, write_allowed(shared).and_then(|()| files::mkdir(&shared.roots, &path)))?;
            }
            Message::Rename { from, to } => {
                if !authorized {
                    deny(out)?;
                    continue;
                }
                reply_change(out, &to, write_allowed(shared).and_then(|()| files::rename(&shared.roots, &from, &to)))?;
            }
            Message::Delete { path } => {
                if !authorized {
                    deny(out)?;
                    continue;
                }
                reply_change(out, &path, write_allowed(shared).and_then(|()| files::delete(&shared.roots, &path)))?;
            }
            Message::Clipboard { text, sensitive } => {
                if !authorized {
                    deny(out)?;
                } else if !shared.allow_clipboard.load(Ordering::SeqCst) {
                    // Answered with an Error rather than silently dropped, so
                    // the sender can tell the user the other side has it off.
                    reply(
                        out,
                        &Message::Error {
                            message: "clipboard is not allowed on this device".into(),
                        },
                    )?;
                } else {
                    let item = ClipboardText {
                        text: text.clone(),
                        sensitive,
                    };
                    history::push(&shared.history, item.clone());
                    (shared.on_clipboard)(item);
                    // Echoed as the ack: the sender must know it was accepted,
                    // and the protocol has no separate Done message.
                    reply(out, &Message::Clipboard { text, sensitive })?;
                }
            }
            Message::ModuleSync {
                module,
                kind,
                payload,
            } => {
                if !authorized {
                    deny(out)?;
                } else {
                    let state = ModuleState::new(module, kind, payload);
                    modules::push(&shared.modules, state.clone());
                    (shared.on_module_sync)(state.clone());
                    // Echoed as the ack, like a clipboard text.
                    reply(out, &state.message())?;
                }
            }
            other => {
                reply(
                    out,
                    &Message::Error {
                        message: format!("unexpected {}", other.kind()),
                    },
                )?;
            }
        }
    }
}

/// The peer as a log line names it: its name and the address after `Hello`,
/// the address alone before.
fn peer_label(peer: &Option<Peer>, addr: &str) -> String {
    match peer {
        Some(peer) => format!("{} ({addr})", peer.name),
        None => addr.to_string(),
    }
}

/// The write switch, as the file changes check it: a change to the other
/// device's files is a write like an upload.
fn write_allowed(shared: &Shared) -> Result<(), String> {
    if shared.allow_write.load(Ordering::SeqCst) {
        Ok(())
    } else {
        Err("writing is not allowed on this device".to_string())
    }
}

/// One file change's answer: `Done` with the path it left, or the reason.
fn reply_change(out: &Mutex<TcpStream>, path: &str, result: Result<(), String>) -> Result<(), String> {
    match result {
        Ok(()) => reply(
            out,
            &Message::Done {
                path: path.to_string(),
            },
        ),
        Err(message) => reply(out, &Message::Error { message }),
    }
}

fn register_writer(shared: &Shared, out: &Arc<Mutex<TcpStream>>) {
    let mut writers = shared
        .writers
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !writers.iter().any(|writer| Arc::ptr_eq(writer, out)) {
        writers.push(Arc::clone(out));
    }
}

pub(crate) fn reply(out: &Mutex<TcpStream>, message: &Message) -> Result<(), String> {
    let mut stream = out.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    proto::send(&mut *stream, message).map_err(|error| error.to_string())
}

fn deny(out: &Mutex<TcpStream>) -> Result<(), String> {
    reply(
        out,
        &Message::Error {
            message: "pair or authenticate first".into(),
        },
    )
}
