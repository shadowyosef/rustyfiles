//! Pairing: a code-bound handshake plus explicit approval on both sides.

use std::io::{Read, Write};

use notch_link_proto::{DeviceInfo, Message};

use crate::handshake;
use crate::identity::Identity;

pub struct Paired {
    pub peer: DeviceInfo,
    pub peer_key: [u8; 32],
    pub session: crate::session::Session,
}

/// Six random digits shown on the initiating device.
pub fn new_code() -> String {
    let mut bytes = [0u8; 4];
    if getrandom::fill(&mut bytes).is_err() {
        return "000000".into();
    }
    format!("{:06}", u32::from_le_bytes(bytes) % 1_000_000)
}

/// The connecting side: sends its device info, waits for the approval.
pub fn request(
    stream: &mut (impl Read + Write),
    identity: &Identity,
    code: &str,
    device: DeviceInfo,
) -> Result<Paired, String> {
    let payload = serde_json::to_vec(&device).map_err(|e| e.to_string())?;
    let (mut session, reply) = handshake::initiator(stream, identity, code, &payload)?;
    let peer: DeviceInfo = serde_json::from_slice(&reply).map_err(|e| e.to_string())?;
    let peer_key = session.remote_static().ok_or("no peer key")?;
    match session.recv(stream)? {
        Message::PairAccepted => Ok(Paired {
            peer,
            peer_key,
            session,
        }),
        Message::PairRejected { reason } => Err(reason),
        _ => Err("unexpected pairing reply".into()),
    }
}

/// The listening side: `approve` is the popup decision.
pub fn respond(
    stream: &mut (impl Read + Write),
    identity: &Identity,
    code: &str,
    device: DeviceInfo,
    approve: impl FnOnce(&DeviceInfo) -> bool,
) -> Result<Paired, String> {
    let payload = serde_json::to_vec(&device).map_err(|e| e.to_string())?;
    let (mut session, request) = handshake::responder(stream, identity, code, &payload)?;
    let peer: DeviceInfo = serde_json::from_slice(&request).map_err(|e| e.to_string())?;
    let peer_key = session.remote_static().ok_or("no peer key")?;

    if approve(&peer) {
        session.send(stream, &Message::PairAccepted)?;
        Ok(Paired {
            peer,
            peer_key,
            session,
        })
    } else {
        let _ = session.send(
            stream,
            &Message::PairRejected {
                reason: "rejected".into(),
            },
        );
        Err("rejected".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notch_link_proto::Platform;
    use std::net::{TcpListener, TcpStream};

    fn device(name: &str) -> DeviceInfo {
        DeviceInfo {
            name: name.into(),
            platform: Platform::Windows,
            version: "0.1.0".into(),
        }
    }

    #[test]
    fn pairing_with_approval() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let code = new_code();

        let code2 = code.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let identity = Identity::generate();
            respond(&mut stream, &identity, &code2, device("phone"), |peer| {
                peer.name == "laptop"
            })
        });

        let mut stream = TcpStream::connect(addr).unwrap();
        let identity = Identity::generate();
        let initiator_public = identity.public;
        let paired = request(&mut stream, &identity, &code, device("laptop")).unwrap();
        assert_eq!(paired.peer.name, "phone");
        assert_ne!(paired.peer_key, [0u8; 32]);

        let server = server.join().unwrap().unwrap();
        assert_eq!(server.peer.name, "laptop");
        assert_eq!(server.peer_key, initiator_public);
    }

    #[test]
    fn rejection_is_reported() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let code = new_code();

        let code2 = code.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let identity = Identity::generate();
            respond(&mut stream, &identity, &code2, device("phone"), |_| false)
        });

        let mut stream = TcpStream::connect(addr).unwrap();
        let identity = Identity::generate();
        assert!(request(&mut stream, &identity, &code, device("laptop")).is_err());
        assert!(server.join().unwrap().is_err());
    }
}
