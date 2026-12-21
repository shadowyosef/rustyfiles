//! Noise XX handshake bound to a pairing code (PSK).

use std::io::{Read, Write};

use crate::framing::{read_frame, write_frame};
use crate::identity::Identity;
use crate::session::Session;

pub const PATTERN: &str = "Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s";

/// Pairing code -> pre-shared key.
pub fn psk(code: &str) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(format!("shadow-link:{code}").as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(&hash);
    out
}

/// Runs the handshake as the connecting side.
pub fn initiator(
    stream: &mut (impl Read + Write),
    identity: &Identity,
    code: &str,
    payload: &[u8],
) -> Result<(Session, Vec<u8>), String> {
    let params = PATTERN.parse().map_err(|e: snow::Error| e.to_string())?;
    let mut hs = snow::Builder::new(params)
        .local_private_key(&identity.private)
        .psk(3, &psk(code))
        .build_initiator()
        .map_err(|e| e.to_string())?;

    let reply = run(&mut hs, stream, true, payload)?;
    let transport = hs.into_transport_mode().map_err(|e| e.to_string())?;
    Ok((Session::new(transport), reply))
}

/// Runs the handshake as the listening side.
pub fn responder(
    stream: &mut (impl Read + Write),
    identity: &Identity,
    code: &str,
    payload: &[u8],
) -> Result<(Session, Vec<u8>), String> {
    let params = PATTERN.parse().map_err(|e: snow::Error| e.to_string())?;
    let mut hs = snow::Builder::new(params)
        .local_private_key(&identity.private)
        .psk(3, &psk(code))
        .build_responder()
        .map_err(|e| e.to_string())?;

    let request = run(&mut hs, stream, false, payload)?;
    let transport = hs.into_transport_mode().map_err(|e| e.to_string())?;
    Ok((Session::new(transport), request))
}

/// Alternates write/read until the handshake finishes. Returns the first
/// payload received from the peer.
fn run(
    hs: &mut snow::HandshakeState,
    stream: &mut (impl Read + Write),
    mut writing: bool,
    payload: &[u8],
) -> Result<Vec<u8>, String> {
    let mut buf = vec![0u8; 65535];
    let mut received: Option<Vec<u8>> = None;
    let mut sent = false;
    while !hs.is_handshake_finished() {
        if writing {
            let out = if sent { &[] } else { payload };
            sent = true;
            let len = hs.write_message(out, &mut buf).map_err(|e| e.to_string())?;
            write_frame(stream, &buf[..len]).map_err(|e| e.to_string())?;
        } else {
            let frame = read_frame(stream).map_err(|e| e.to_string())?;
            let len = hs
                .read_message(&frame, &mut buf)
                .map_err(|e| e.to_string())?;
            received.get_or_insert_with(|| buf[..len].to_vec());
        }
        writing = !writing;
    }
    Ok(received.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::Identity;
    use notch_link_proto::Message;
    use std::net::{TcpListener, TcpStream};

    #[test]
    fn handshake_and_encrypted_messages() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let identity = Identity::generate();
            let (mut session, request) =
                responder(&mut stream, &identity, "123456", b"device-b").unwrap();
            assert_eq!(request, b"device-a");
            let msg = session.recv(&mut stream).unwrap();
            session.send(&mut stream, &Message::Pong).unwrap();
            msg
        });

        let mut stream = TcpStream::connect(addr).unwrap();
        let identity = Identity::generate();
        let (mut session, reply) =
            initiator(&mut stream, &identity, "123456", b"device-a").unwrap();
        assert_eq!(reply, b"device-b");
        session.send(&mut stream, &Message::Ping).unwrap();
        assert_eq!(session.recv(&mut stream).unwrap(), Message::Pong);
        assert_eq!(server.join().unwrap(), Message::Ping);
    }

    #[test]
    fn wrong_code_is_rejected_by_responder() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let identity = Identity::generate();
            responder(&mut stream, &identity, "999999", b"").is_err()
        });

        let mut stream = TcpStream::connect(addr).unwrap();
        let identity = Identity::generate();
        let _ = initiator(&mut stream, &identity, "123456", b"");
        assert!(server.join().unwrap());
    }
}
