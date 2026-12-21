//! LAN discovery over UDP broadcast.

use std::net::{SocketAddr, UdpSocket};

use serde::{Deserialize, Serialize};

pub const DISCOVERY_PORT: u16 = 45789;
const MAGIC: &str = "SHADOWLINK1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Beacon {
    pub name: String,
    pub port: u16,
    pub platform: String,
}

pub fn encode(beacon: &Beacon) -> Vec<u8> {
    let json = serde_json::to_string(beacon).unwrap_or_default();
    format!("{MAGIC} {json}").into_bytes()
}

pub fn decode(bytes: &[u8]) -> Option<Beacon> {
    let text = std::str::from_utf8(bytes).ok()?;
    let json = text.strip_prefix(MAGIC)?.trim_start();
    serde_json::from_str(json).ok()
}

/// Socket for receiving announcements.
pub fn listener(port: u16) -> Option<UdpSocket> {
    UdpSocket::bind(("0.0.0.0", port)).ok()
}

/// Socket for sending announcements.
pub fn announcer() -> Option<UdpSocket> {
    let socket = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    socket.set_broadcast(true).ok()?;
    Some(socket)
}

pub fn broadcast(socket: &UdpSocket, beacon: &Beacon) {
    let data = encode(beacon);
    let _ = socket.send_to(&data, ("255.255.255.255", DISCOVERY_PORT));
}

/// Reads one beacon that arrives within the socket timeout.
pub fn receive(socket: &UdpSocket) -> Option<(Beacon, SocketAddr)> {
    let mut buf = [0u8; 1024];
    let (len, from) = socket.recv_from(&mut buf).ok()?;
    Some((decode(&buf[..len])?, from))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn beacon() -> Beacon {
        Beacon {
            name: "laptop".into(),
            port: 5000,
            platform: "windows".into(),
        }
    }

    #[test]
    fn beacon_roundtrip() {
        assert_eq!(decode(&encode(&beacon())), Some(beacon()));
        assert_eq!(decode(b"garbage"), None);
        assert_eq!(decode(b"SHADOWLINK1 {bad json"), None);
    }

    #[test]
    fn udp_delivery_on_localhost() {
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        listener
            .set_read_timeout(Some(std::time::Duration::from_millis(500)))
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();

        sender.send_to(&encode(&beacon()), addr).unwrap();
        let (got, _) = receive(&listener).unwrap();
        assert_eq!(got, beacon());
    }
}
