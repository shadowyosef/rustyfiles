//! How two devices reach each other: directly or through the relay.

use std::io::Write;
use std::net::TcpStream;

use crate::hex::to_hex;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// Same LAN (or a forwarded USB port).
    Direct { host: String, port: u16 },
    /// Both sides dial the relay and meet in a room derived from the code.
    Relay { relay: String, room: String },
}

impl Target {
    pub fn direct(host: impl Into<String>, port: u16) -> Self {
        Self::Direct {
            host: host.into(),
            port,
        }
    }

    pub fn relay(relay: impl Into<String>, code: &str) -> Self {
        Self::Relay {
            relay: relay.into(),
            room: room_for(code),
        }
    }
}

/// Opens the (unencrypted, bridged) stream; the Noise handshake runs on top.
pub fn connect(target: &Target) -> std::io::Result<TcpStream> {
    match target {
        Target::Direct { host, port } => TcpStream::connect((host.as_str(), *port)),
        Target::Relay { relay, room } => {
            let mut stream = TcpStream::connect(relay.as_str())?;
            stream.write_all(format!("JOIN {room}\n").as_bytes())?;
            Ok(stream)
        }
    }
}

/// The relay room both paired devices meet in: derived from the code only.
pub fn room_for(code: &str) -> String {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(format!("shadowlink-room:{code}").as_bytes());
    to_hex(&hash[..8])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::Identity;
    use crate::pairing;
    use notch_link_proto::{DeviceInfo, Platform};
    use std::time::Duration;

    fn device(name: &str) -> DeviceInfo {
        DeviceInfo {
            name: name.into(),
            platform: Platform::Windows,
            version: "0.1.0".into(),
        }
    }

    #[test]
    fn room_is_stable_and_code_bound() {
        assert_eq!(room_for("123456"), room_for("123456"));
        assert_ne!(room_for("123456"), room_for("123457"));
    }

    #[test]
    fn pairing_through_the_relay() {
        let relay = notch_relay::Relay::bind("127.0.0.1:0").unwrap();
        let addr = relay.local_addr().unwrap().to_string();
        std::thread::spawn(move || relay.run());

        let code = "445566".to_string();
        let server_code = code.clone();
        let server_addr = addr.clone();
        let server = std::thread::spawn(move || {
            let target = Target::relay(server_addr, &server_code);
            let mut stream = connect(&target).unwrap();
            let identity = Identity::generate();
            pairing::respond(
                &mut stream,
                &identity,
                &server_code,
                device("phone"),
                |_| true,
            )
        });

        std::thread::sleep(Duration::from_millis(150));
        let mut stream = connect(&Target::relay(addr, &code)).unwrap();
        let identity = Identity::generate();
        let paired = pairing::request(&mut stream, &identity, &code, device("laptop")).unwrap();
        assert_eq!(paired.peer.name, "phone");
        assert!(server.join().unwrap().is_ok());
    }
}
