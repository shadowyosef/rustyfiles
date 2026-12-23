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
use crate::pairing::{self, PendingPairings};
use crate::paths::SharedRoot;
use crate::proto::{self, ClipboardText, Message, ModuleState, Peer, Root};
use crate::server::{ClipboardHandler, Event, EventHandler, ModuleSyncHandler};
use crate::trust::{self, SharedTrust, TrustedPeer};

/// State shared by the listener, the connection threads and the handle.
pub(crate) struct Shared {
    pub peer: Peer,
    /// This device's id and fingerprint, announced and shown.
    pub device: String,
    pub fingerprint: String,
    pub pin: String,
    pub roots: Vec<SharedRoot>,
    pub allow_write: bool,
    pub allow_clipboard: bool,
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
                if let Some(trusted) = mutual_pair(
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
                    register_writer(shared, out);
                    logs::push(
                        &shared.logs,
                        &peer_label(&peer, addr),
                        format!(
                            "Auth ok: {}",
                            authenticated_device.as_deref().unwrap_or("a token of this run")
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
            Message::Read { path } => {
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
                    files::read_file(&shared.roots, &path, &mut chunk)
                };
                match result {
                    Ok(size) => reply(out, &Message::ReadDone { path, size })?,
                    Err(message) => reply(out, &Message::Error { message })?,
                }
            }
            Message::Write { path, size } => {
                if !authorized {
                    deny(out)?;
                    continue;
                }
                incoming::receive_write(shared, input, out, path, size)?;
            }
            Message::Clipboard { text, sensitive } => {
                if !authorized {
                    deny(out)?;
                } else if !shared.allow_clipboard {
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

/// The mutual-code pairing conversation once an ask arrived: the user's
/// answer, our token, then the peer's. A pair only counts when both sides
/// approved; a refusal leaves nothing behind.
///
/// When this device's pairing switch is off the ask is still shown, marked
/// `approval_off`: the user's approval is the one clear step that turns the
/// switch on for this pairing (the app may also turn it on itself).
#[allow(clippy::too_many_arguments)]
fn mutual_pair(
    shared: &Arc<Shared>,
    input: &mut BufReader<TcpStream>,
    out: &Arc<Mutex<TcpStream>>,
    addr: &str,
    peer: Peer,
    code: String,
    device: String,
    fingerprint: String,
) -> Result<Option<TrustedPeer>, String> {
    let label = format!("{} ({addr})", peer.name);
    let approval_off = !shared.pairing_enabled.load(Ordering::SeqCst);
    logs::push(
        &shared.logs,
        &label,
        format!(
            "PairAsk received from {device} (code {code}){}",
            if approval_off {
                ", pairing switch is off"
            } else {
                ""
            }
        ),
    );
    if !pairing::code_ok(&code) || device.is_empty() {
        logs::push(&shared.logs, &label, "PairAsk refused: invalid ask");
        reply(
            out,
            &Message::PairRejected {
                reason: "invalid pairing ask".into(),
            },
        )?;
        return Ok(None);
    }
    let receiver = {
        let mut pending = shared
            .pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        pending.open(&device)
    };
    (shared.on_event)(Event::PairingAsk {
        peer: peer.clone(),
        addr: addr.to_string(),
        code,
        device: device.clone(),
        fingerprint: fingerprint.clone(),
        approval_off,
    });
    logs::push(&shared.logs, &label, "PairingAsk shown to the user");
    // The app answers from another thread; this one waits, but not forever.
    let approved = receiver.recv_timeout(pairing::TIMEOUT).unwrap_or(false);
    shared
        .pending
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .close(&device);
    if !approved {
        logs::push(&shared.logs, &label, "the user rejected or did not answer");
        reply(
            out,
            &Message::PairRejected {
                reason: "the user rejected".into(),
            },
        )?;
        return Ok(None);
    }
    logs::push(&shared.logs, &label, "the user approved");
    if approval_off {
        // The ask said the switch was off and the user approved anyway:
        // that is their consent to turn it on for this pairing.
        shared.pairing_enabled.store(true, Ordering::SeqCst);
        logs::push(&shared.logs, &label, "pairing switch turned on by the approval");
    }
    let own_token = trust::own_token(&shared.trust);
    if own_token.is_empty() {
        logs::push(&shared.logs, &label, "PairAsk refused: this device has no token");
        reply(
            out,
            &Message::PairRejected {
                reason: "this device has no token".into(),
            },
        )?;
        return Ok(None);
    }
    reply(
        out,
        &Message::PairApprove {
            token: own_token,
            device: shared.device.clone(),
            fingerprint: shared.fingerprint.clone(),
        },
    )?;
    logs::push(&shared.logs, &label, "PairApprove sent");
    // The initiator's ask and answer travel on the same connection; this
    // read finishes the exchange.
    let trusted = match proto::recv(input).map_err(|error| error.to_string())? {
        Some(Message::PairApprove {
            token,
            device: their_device,
            fingerprint: their_fingerprint,
        }) => {
            if their_device != device {
                logs::push(&shared.logs, &label, "PairApprove refused: the device changed");
                reply(
                    out,
                    &Message::Error {
                        message: "the pairing device changed".into(),
                    },
                )?;
                return Ok(None);
            }
            TrustedPeer {
                device: their_device,
                name: peer.name.clone(),
                token,
                fingerprint: their_fingerprint,
            }
        }
        Some(Message::PairRejected { reason }) => {
            logs::push(&shared.logs, &label, format!("PairRejected received: {reason}"));
            return Ok(None);
        }
        Some(other) => {
            logs::push(
                &shared.logs,
                &label,
                format!("unexpected {} while pairing", other.kind()),
            );
            reply(
                out,
                &Message::Error {
                    message: format!("unexpected {} while pairing", other.kind()),
                },
            )?;
            return Ok(None);
        }
        None => {
            logs::push(&shared.logs, &label, "the connection ended while pairing");
            return Ok(None);
        }
    };
    if let Err(message) = trust::save(&shared.trust, trusted.clone()) {
        logs::push(&shared.logs, &label, format!("trust not saved: {message}"));
        reply(out, &Message::Error { message })?;
        return Ok(None);
    }
    logs::push(
        &shared.logs,
        &label,
        format!("PairApprove received: {} trusted, token saved", trusted.device),
    );
    (shared.on_event)(Event::Paired {
        peer,
        addr: addr.to_string(),
    });
    Ok(Some(trusted))
}

/// The peer as a log line names it: its name and the address after `Hello`,
/// the address alone before.
fn peer_label(peer: &Option<Peer>, addr: &str) -> String {
    match peer {
        Some(peer) => format!("{} ({addr})", peer.name),
        None => addr.to_string(),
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
