//! A live peer connection: encrypted messages in both directions.
//!
//! One reader thread decrypts incoming frames into a channel; sending locks
//! the transport and the writer socket, so frame order stays intact.

use std::net::TcpStream;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use notch_link_proto::Message;

use crate::framing::{read_frame, write_frame};
use crate::session::Session;

pub struct Peer {
    writer: Mutex<TcpStream>,
    transport: Arc<Mutex<snow::TransportState>>,
    incoming: Receiver<Message>,
    _reader: std::thread::JoinHandle<()>,
}

impl Peer {
    pub fn from_session(stream: TcpStream, session: Session) -> std::io::Result<Self> {
        let transport = Arc::new(Mutex::new(session.into_transport()));
        let reader_stream = stream.try_clone()?;
        let (tx, rx) = mpsc::channel();
        let reader_transport = transport.clone();
        let reader = std::thread::spawn(move || read_loop(reader_stream, reader_transport, tx));
        Ok(Self {
            writer: Mutex::new(stream),
            transport,
            incoming: rx,
            _reader: reader,
        })
    }

    pub fn send(&self, msg: &Message) -> Result<(), String> {
        let json = serde_json::to_vec(msg).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; json.len() + 64];
        let mut transport = self.transport.lock().map_err(|_| "transport poisoned")?;
        let len = transport
            .write_message(&json, &mut buf)
            .map_err(|e| e.to_string())?;
        let mut writer = self.writer.lock().map_err(|_| "writer poisoned")?;
        write_frame(&mut *writer, &buf[..len]).map_err(|e| e.to_string())
    }

    pub fn try_recv(&self) -> Option<Message> {
        self.incoming.try_recv().ok()
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Option<Message> {
        self.incoming.recv_timeout(timeout).ok()
    }

    /// Like `recv_timeout` but tells a timeout from a closed connection.
    pub fn recv_result(
        &self,
        timeout: Duration,
    ) -> Result<Message, std::sync::mpsc::RecvTimeoutError> {
        self.incoming.recv_timeout(timeout)
    }
}

fn read_loop(
    mut stream: TcpStream,
    transport: Arc<Mutex<snow::TransportState>>,
    tx: mpsc::Sender<Message>,
) {
    loop {
        let Ok(frame) = read_frame(&mut stream) else {
            return;
        };
        let Ok(mut transport) = transport.lock() else {
            return;
        };
        let mut buf = vec![0u8; frame.len()];
        let Ok(len) = transport.read_message(&frame, &mut buf) else {
            return;
        };
        drop(transport);
        let Ok(msg) = serde_json::from_slice::<Message>(&buf[..len]) else {
            return;
        };
        if tx.send(msg).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::Identity;
    use crate::pairing;
    use notch_link_proto::{DeviceInfo, Platform};
    use std::net::TcpListener;

    fn device(name: &str) -> DeviceInfo {
        DeviceInfo {
            name: name.into(),
            platform: Platform::Windows,
            version: "0.1.0".into(),
        }
    }

    #[test]
    fn paired_peers_exchange_messages() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let identity = Identity::generate();
            let paired =
                pairing::respond(&mut stream, &identity, "123456", device("phone"), |_| true)
                    .unwrap();
            let peer = Peer::from_session(stream.try_clone().unwrap(), paired.session).unwrap();
            let msg = peer.recv_timeout(Duration::from_secs(2)).unwrap();
            peer.send(&Message::Pong).unwrap();
            msg
        });

        let mut stream = TcpStream::connect(addr).unwrap();
        let identity = Identity::generate();
        let paired = pairing::request(&mut stream, &identity, "123456", device("laptop")).unwrap();
        let peer = Peer::from_session(stream.try_clone().unwrap(), paired.session).unwrap();
        peer.send(&Message::Ping).unwrap();
        assert_eq!(
            peer.recv_timeout(Duration::from_secs(2)).unwrap(),
            Message::Pong
        );
        assert_eq!(server.join().unwrap(), Message::Ping);
    }
}
