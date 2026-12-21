//! An encrypted session: framed JSON protocol messages.

use std::io::{Read, Write};

use notch_link_proto::Message;

use crate::framing::{read_frame, write_frame};

pub struct Session {
    transport: snow::TransportState,
}

impl Session {
    pub fn new(transport: snow::TransportState) -> Self {
        Self { transport }
    }

    pub fn into_transport(self) -> snow::TransportState {
        self.transport
    }

    /// The peer's static public key, once the handshake is done.
    pub fn remote_static(&self) -> Option<[u8; 32]> {
        let key = self.transport.get_remote_static()?;
        let mut out = [0u8; 32];
        out.copy_from_slice(key);
        Some(out)
    }

    pub fn send(&mut self, stream: &mut impl Write, msg: &Message) -> Result<(), String> {
        let json = serde_json::to_vec(msg).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; json.len() + 64];
        let len = self
            .transport
            .write_message(&json, &mut buf)
            .map_err(|e| e.to_string())?;
        write_frame(stream, &buf[..len]).map_err(|e| e.to_string())
    }

    pub fn recv(&mut self, stream: &mut impl Read) -> Result<Message, String> {
        let frame = read_frame(stream).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; frame.len()];
        let len = self
            .transport
            .read_message(&frame, &mut buf)
            .map_err(|e| e.to_string())?;
        serde_json::from_slice(&buf[..len]).map_err(|e| e.to_string())
    }
}
