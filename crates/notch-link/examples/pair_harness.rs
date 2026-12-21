//! Dev harness: acts as the computer side of Link.
//!
//! Run: `cargo run -p notch-link --example pair_harness -- 123456`
//! Then connect the Android app to 127.0.0.1:45791 with the same code
//! (use `adb reverse tcp:45791 tcp:45791`).

use std::net::TcpListener;
use std::time::{Duration, Instant};

use notch_link::identity::Identity;
use notch_link::pairing;
use notch_link::peer::Peer;
use notch_link_proto::{DeviceInfo, InputEvent, Message, Platform};

fn main() {
    let code = std::env::args().nth(1).unwrap_or_else(|| "123456".into());
    let listener = TcpListener::bind("127.0.0.1:45791").expect("bind 45791");
    eprintln!("harness listening on 127.0.0.1:45791 code={code}");
    let (mut stream, address) = listener.accept().expect("accept");
    eprintln!("connection from {address}");

    let identity = Identity::generate();
    let device = DeviceInfo {
        name: "PC-Harness".into(),
        platform: Platform::Windows,
        version: "0.1.0".into(),
    };
    let paired = pairing::respond(&mut stream, &identity, &code, device, |peer| {
        eprintln!("pair request from {} ({:?})", peer.name, peer.platform);
        true
    })
    .expect("pairing");
    eprintln!("paired with {} key={:02x?}", paired.peer.name, &paired.peer_key[..4]);

    let peer = Peer::from_session(stream, paired.session).expect("session");
    let _ = peer.send(&Message::Clipboard {
        text: "from-pc-harness".into(),
        sensitive: false,
    });
    let _ = peer.send(&Message::Ping);
    let payload = b"hello from pc";
    let _ = peer.send(&Message::FileOffer {
        name: "harness.txt".into(),
        size: payload.len() as u64,
        hash: String::new(),
    });
    let _ = peer.send(&Message::FileChunk {
        // base64("hello from pc")
        data: "aGVsbG8gZnJvbSBwYw==".into(),
    });
    let _ = peer.send(&Message::FileDone);
    let _ = peer.send(&Message::Input {
        event: InputEvent {
            kind: "key".into(),
            x: 0.0,
            y: 0.0,
            key: "home".into(),
        },
    });
    eprintln!("sent clipboard + ping + file + home key");

    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(90) {
        if let Some(message) = peer.recv_timeout(Duration::from_secs(1)) {
            eprintln!("recv {message:?}");
            if matches!(message, Message::Ping) {
                let _ = peer.send(&Message::Pong);
            }
        }
    }
    eprintln!("harness done");
}
