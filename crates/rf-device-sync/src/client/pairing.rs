//! Pairing and unpairing on the connecting side: the PIN handshake, the
//! mutual code comparison, and asking the other device to forget this one.

use super::Client;
use crate::proto::{ClipboardText, Message, Peer};
use crate::trust::{self, SharedTrust, TrustedPeer};

impl Client {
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
}
