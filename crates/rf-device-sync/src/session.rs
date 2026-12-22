//! One connection's conversation: pairing, then the storage and clipboard
//! requests. The write side is shared with `ServerHandle::send_clipboard`,
//! and a lock keeps both writers from interleaving lines.

use std::collections::HashSet;
use std::io::{BufReader, Write};
use std::net::TcpStream;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use crate::auth::{self, PinGuard};
use crate::files;
use crate::history::{self, SharedHistory};
use crate::modules::{self, SharedModules};
use crate::paths::SharedRoot;
use crate::proto::{self, ClipboardText, Message, ModuleState, Peer, Root};
use crate::server::{ClipboardHandler, Event, EventHandler, ModuleSyncHandler};

/// State shared by the listener, the connection threads and the handle.
pub(crate) struct Shared {
    pub peer: Peer,
    pub pin: String,
    pub roots: Vec<SharedRoot>,
    pub allow_write: bool,
    pub allow_clipboard: bool,
    pub tokens: Mutex<HashSet<String>>,
    /// One write side per paired connection, for `send_clipboard`.
    pub writers: Mutex<Vec<Arc<Mutex<TcpStream>>>>,
    pub history: SharedHistory,
    pub modules: SharedModules,
    pub guard: Mutex<PinGuard>,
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
    loop {
        let Some(message) = proto::recv(input).map_err(|error| error.to_string())? else {
            return Ok(());
        };
        match message {
            Message::Hello(hello) => peer = Some(hello),
            Message::PairRequest { pin } => {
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
            Message::Auth { token } => {
                let known = shared
                    .tokens
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .contains(&token);
                if known {
                    authorized = true;
                    register_writer(shared, out);
                } else {
                    // A bad token closes the connection: nothing after it can
                    // be trusted, and closing keeps the client's stream clean.
                    reply(
                        out,
                        &Message::Error {
                            message: "unknown token".into(),
                        },
                    )?;
                    return Ok(());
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
                receive_write(shared, input, out, path, size)?;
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

/// Receives `WriteChunk`s until `WriteDone` and stores them under a root.
/// A refused write still drains its chunks so the next message is a request.
fn receive_write(
    shared: &Shared,
    input: &mut BufReader<TcpStream>,
    out: &Mutex<TcpStream>,
    path: String,
    size: u64,
) -> Result<(), String> {
    let mut error: Option<String> = None;
    let mut file = None;
    if !shared.allow_write {
        error = Some("writing is not allowed on this device".to_string());
    } else {
        match crate::paths::resolve_create(&shared.roots, &path) {
            Ok(target) => {
                let opened = target
                    .parent()
                    .map_or(Ok(()), |parent| {
                        std::fs::create_dir_all(parent)
                            .map_err(|e| format!("cannot create {}: {e}", parent.display()))
                    })
                    .and_then(|()| {
                        std::fs::File::create(&target)
                            .map_err(|e| format!("cannot create {}: {e}", target.display()))
                    });
                match opened {
                    Ok(opened) => file = Some(opened),
                    Err(message) => error = Some(message),
                }
            }
            Err(message) => error = Some(message),
        }
    }

    let mut written = 0u64;
    loop {
        match proto::recv(input).map_err(|error| error.to_string())? {
            Some(Message::WriteChunk { data }) => {
                if error.is_some() {
                    continue;
                }
                match proto::decode_bytes(&data) {
                    Ok(bytes) => {
                        if written + bytes.len() as u64 > size {
                            error = Some("more bytes than announced".to_string());
                            continue;
                        }
                        match file.as_mut().map(|file| file.write_all(&bytes)) {
                            Some(Ok(())) => written += bytes.len() as u64,
                            Some(Err(failed)) => error = Some(failed.to_string()),
                            None => error = Some("no open file".to_string()),
                        }
                    }
                    Err(message) => error = Some(message),
                }
            }
            Some(Message::WriteDone { .. }) => break,
            Some(other) => {
                return Err(format!("unexpected {} during a write", other.kind()));
            }
            None => return Ok(()),
        }
    }
    if error.is_none() && written != size {
        error = Some(format!("expected {size} bytes, got {written}"));
    }
    match error {
        Some(message) => reply(out, &Message::Error { message }),
        None => reply(out, &Message::WriteDone { path }),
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

fn reply(out: &Mutex<TcpStream>, message: &Message) -> Result<(), String> {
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
