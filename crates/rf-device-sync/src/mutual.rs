//! The mutual-code pairing conversation on the answering side: the user's
//! answer, both tokens, and the trust saved when both sides approved.

use std::io::BufReader;
use std::net::TcpStream;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use crate::logs;
use crate::pairing;
use crate::proto::{self, Message, Peer};
use crate::server::Event;
use crate::session::{Shared, reply};
use crate::trust::{self, TrustedPeer};

/// The mutual-code pairing conversation once an ask arrived: the user's
/// answer, our token, then the peer's. A pair only counts when both sides
/// approved; a refusal leaves nothing behind.
///
/// When this device's pairing switch is off the ask is still shown, marked
/// `approval_off`: the user's approval is the one clear step that turns the
/// switch on for this pairing (the app may also turn it on itself).
#[allow(clippy::too_many_arguments)]
pub(crate) fn pair(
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
        logs::push(
            &shared.logs,
            &label,
            "pairing switch turned on by the approval",
        );
    }
    let own_token = trust::own_token(&shared.trust);
    if own_token.is_empty() {
        logs::push(
            &shared.logs,
            &label,
            "PairAsk refused: this device has no token",
        );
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
                logs::push(
                    &shared.logs,
                    &label,
                    "PairApprove refused: the device changed",
                );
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
            logs::push(
                &shared.logs,
                &label,
                format!("PairRejected received: {reason}"),
            );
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
        format!(
            "PairApprove received: {} trusted, token saved",
            trusted.device
        ),
    );
    // The ask carried this device's id, so its info now has a name.
    shared.peers.remember(&trusted.device, &peer.info);
    (shared.on_event)(Event::Paired {
        peer,
        addr: addr.to_string(),
    });
    Ok(Some(trusted))
}
