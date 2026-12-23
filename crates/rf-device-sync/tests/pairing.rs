//! Mutual-code pairing over loopback: both approvals, both rejections, the
//! off switch, and a token that survives a restart.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rf_device_sync::trust::{self, SharedTrust};
use rf_device_sync::{
    Client, Event, Peer, Server, ServerHandle, Settings, TrustedPeer,
};

const DEVICE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

struct Fixture {
    _dir: tempfile::TempDir,
    handle: ServerHandle,
    events: Arc<Mutex<Vec<Event>>>,
    trust: SharedTrust,
    port: u16,
}

impl Fixture {
    fn start(pairing_enabled: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let trust = trust::shared(dir.path());
        let events = Arc::new(Mutex::new(Vec::new()));
        let raised = Arc::clone(&events);
        let handle = Server::start_with_trust(
            Settings {
                port: 0,
                name: "server".into(),
                pairing_enabled,
                ..Settings::default()
            },
            Arc::clone(&trust),
            move |event| raised.lock().unwrap().push(event),
            |_| {},
            |_| {},
        )
        .unwrap();
        let port = handle.port();
        Self {
            _dir: dir,
            handle,
            events,
            trust,
            port,
        }
    }

    fn client(&self) -> Client {
        Client::connect(("127.0.0.1", self.port), Peer::local("phone")).unwrap()
    }

    fn events(&self) -> Vec<Event> {
        self.events.lock().unwrap().clone()
    }

    fn wait_event(&self, wanted: impl Fn(&Event) -> bool) -> Event {
        wait_until(|| self.events().into_iter().find(|event| wanted(event)))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.handle.stop();
    }
}

fn wait_until<T>(read: impl Fn() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(value) = read() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A client trust store with its own token.
fn client_trust() -> (tempfile::TempDir, SharedTrust, String) {
    let dir = tempfile::tempdir().unwrap();
    let trust = trust::shared(dir.path());
    let token = trust::ensure_own_token(&trust).unwrap();
    (dir, trust, token)
}

#[test]
fn mutual_pairing_with_both_approvals_trusts_each_side() {
    let server = Fixture::start(true);
    let (_dir, client_trust, client_token) = client_trust();
    let addr = format!("127.0.0.1:{}", server.port);
    let code_seen = Arc::new(Mutex::new(None));
    let seen = Arc::clone(&code_seen);
    let trust = Arc::clone(&client_trust);
    let thread = std::thread::spawn(move || {
        let mut client = Client::connect(addr.as_str(), Peer::local("phone")).unwrap();
        let result = client.pair_mutual(DEVICE, &trust, move |code| {
            *seen.lock().unwrap() = Some(code.to_string());
            true
        });
        (client, result)
    });

    // Both screens show the same code before either user answers.
    let client_code = wait_until(|| code_seen.lock().unwrap().clone());
    let Event::PairingAsk {
        code,
        device,
        fingerprint,
        ..
    } = server.wait_event(|event| matches!(event, Event::PairingAsk { .. }))
    else {
        panic!("expected a pairing ask");
    };
    assert_eq!(client_code, code);
    assert_eq!(device, DEVICE);
    assert_eq!(fingerprint.len(), 8);
    assert!(server.handle.answer_pairing(DEVICE, true));

    let (client, result) = thread.join().unwrap();
    let trusted = result.unwrap();
    // The client returns as soon as it has our approval; the server saves it
    // just after, so wait for its own event before reading the store.
    server.wait_event(|event| matches!(event, Event::Paired { .. }));
    assert_eq!(trusted.device, server.handle.device());
    assert_eq!(trusted.token, trust::own_token(&server.trust));
    assert_eq!(
        client.token(),
        Some(client_token.as_str()),
        "the client keeps its own token for later connections"
    );

    // The server saved the client, and the client saved the server; the
    // client's token now works.
    let saved = server.handle.trusted();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].device, DEVICE);
    assert_eq!(saved[0].token, client_token);
    let mine = trust::get(&client_trust, server.handle.device()).unwrap();
    assert_eq!(mine.token, trust::own_token(&server.trust));
    let mut fresh = server.client();
    fresh.auth(&client_token).unwrap();
}

#[test]
fn a_rejection_on_the_answering_side_leaves_nothing() {
    let server = Fixture::start(true);
    let (_dir, client_trust, client_token) = client_trust();
    let addr = format!("127.0.0.1:{}", server.port);
    let trust = Arc::clone(&client_trust);
    let thread = std::thread::spawn(move || {
        let mut client = Client::connect(addr.as_str(), Peer::local("phone")).unwrap();
        client.pair_mutual(DEVICE, &trust, |_| true)
    });

    server.wait_event(|event| matches!(event, Event::PairingAsk { .. }));
    assert!(server.handle.answer_pairing(DEVICE, false));
    assert!(thread.join().unwrap().is_err());
    assert!(server.handle.trusted().is_empty());
    assert!(
        trust::entries(&client_trust).is_empty(),
        "the refused side saved nothing"
    );
    // Nothing was trusted, so the token is refused.
    let mut fresh = server.client();
    assert!(fresh.auth(&client_token).is_err());
}

#[test]
fn a_rejection_before_asking_never_reaches_the_peer() {
    let server = Fixture::start(true);
    let (_dir, client_trust, _client_token) = client_trust();
    let mut client = server.client();
    let error = client
        .pair_mutual(DEVICE, &client_trust, |_code| false)
        .unwrap_err();
    assert!(error.contains("rejected"));
    assert!(
        !server
            .events()
            .iter()
            .any(|event| matches!(event, Event::PairingAsk { .. })),
        "a refused ask is never sent"
    );
    assert!(server.handle.trusted().is_empty());
}

#[test]
fn with_pairing_off_the_ask_is_refused_and_the_pin_still_pairs() {
    let server = Fixture::start(false);
    let (_dir, client_trust, _client_token) = client_trust();
    let mut client = server.client();
    assert!(
        client
            .pair_mutual(DEVICE, &client_trust, |_| true)
            .is_err()
    );
    assert!(server.handle.trusted().is_empty());

    // The old PIN flow is the fallback and still works.
    let pin = server.handle.pin().to_string();
    let mut pin_client = server.client();
    pin_client.pair(&pin).unwrap();
    assert!(!pin_client.token().unwrap().is_empty());
}

#[test]
fn a_saved_trust_authorizes_its_token_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let trust = trust::shared(dir.path());
    trust::ensure_own_token(&trust).unwrap();
    trust::save(
        &trust,
        TrustedPeer {
            device: "peer".into(),
            name: "phone".into(),
            token: "peer-token".into(),
            fingerprint: "0badf00d".into(),
        },
    )
    .unwrap();

    // A fresh store reads the file, as after a restart.
    let reopened = trust::shared(dir.path());
    assert!(trust::get(&reopened, "peer").is_some());
    let handle = Server::start_with_trust(
        Settings {
            port: 0,
            ..Settings::default()
        },
        reopened,
        |_| {},
        |_| {},
        |_| {},
    )
    .unwrap();

    let mut client = Client::connect(("127.0.0.1", handle.port()), Peer::local("phone")).unwrap();
    client.auth("peer-token").unwrap();
    assert_eq!(handle.trusted()[0].name, "phone");
}
