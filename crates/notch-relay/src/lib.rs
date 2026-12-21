//! Shadow Link relay: pairs two peers by room and forwards bytes.
//!
//! Peers connect over TCP and send one line first: `JOIN <room>`.
//! The relay is deliberately dumb: it never sees plaintext (the peers run
//! their own end-to-end Noise handshake through it).

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

const JOIN: &str = "JOIN ";

pub struct Relay {
    listener: TcpListener,
    rooms: Arc<Mutex<HashMap<String, TcpStream>>>,
}

impl Relay {
    pub fn bind(addr: &str) -> std::io::Result<Self> {
        let listener = TcpListener::bind(addr)?;
        Ok(Self {
            listener,
            rooms: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn local_addr(&self) -> std::io::Result<std::net::SocketAddr> {
        self.listener.local_addr()
    }

    pub fn run(self) {
        for stream in self.listener.incoming() {
            let Ok(stream) = stream else { continue };
            let rooms = self.rooms.clone();
            std::thread::spawn(move || join(stream, rooms));
        }
    }
}

fn join(stream: TcpStream, rooms: Arc<Mutex<HashMap<String, TcpStream>>>) {
    let Ok(reader_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(reader_stream);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let Some(room) = line.trim().strip_prefix(JOIN) else {
        return;
    };
    let room = room.trim().to_string();
    if room.is_empty() {
        return;
    }

    let waiting = rooms.lock().ok().and_then(|mut map| map.remove(&room));
    match waiting {
        Some(peer) => bridge(stream, peer),
        None => {
            if let Ok(mut map) = rooms.lock() {
                map.insert(room, stream);
            }
        }
    }
}

fn bridge(a: TcpStream, b: TcpStream) {
    let (Ok(a2), Ok(b2)) = (a.try_clone(), b.try_clone()) else {
        return;
    };
    let other = std::thread::spawn(move || pipe(a2, b2));
    pipe(b, a);
    let _ = other.join();
}

fn pipe(mut from: TcpStream, mut to: TcpStream) {
    let mut buf = [0u8; 8192];
    loop {
        match from.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if to.write_all(&buf[..n]).is_err() {
                    break;
                }
            }
        }
    }
    let _ = to.shutdown(Shutdown::Both);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn two_peers_are_bridged() {
        let relay = Relay::bind("127.0.0.1:0").unwrap();
        let addr = relay.local_addr().unwrap();
        std::thread::spawn(move || relay.run());

        let mut a = TcpStream::connect(addr).unwrap();
        let mut b = TcpStream::connect(addr).unwrap();
        a.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        b.set_read_timeout(Some(Duration::from_secs(2))).unwrap();

        a.write_all(b"JOIN demo-room\n").unwrap();
        std::thread::sleep(Duration::from_millis(100));
        b.write_all(b"JOIN demo-room\n").unwrap();
        std::thread::sleep(Duration::from_millis(200));

        a.write_all(b"hello").unwrap();
        let mut buf = [0u8; 5];
        b.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"hello");

        b.write_all(b"world").unwrap();
        let mut buf = [0u8; 5];
        a.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"world");
    }
}
