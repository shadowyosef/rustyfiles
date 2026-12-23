//! Mutual-code pairing over loopback: both approvals, both rejections, the
//! off switch, the log ring, and a token that survives a restart.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rf_device_sync::trust::{self, SharedTrust};
use rf_device_sync::{Client, Event, Peer, Server, ServerHandle, Settings, TrustedPeer};

const DEVICE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    handle: ServerHandle,
    events: Arc<Mutex<Vec<Event>>>,
    trust: SharedTrust,
    port: u16,
}

impl Fixture {
    fn start(pairing_enabled: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shared");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("hello.txt"), b"hi").unwrap();
        let trust = trust::shared(dir.path());
        let events = Arc::new(Mutex::new(Vec::new()));
        let raised = Arc::clone(&events);
        let handle = Server::start_with_trust(
            Settings {
                port: 0,
                name: "server".into(),
                roots: vec![root.clone()],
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
            root,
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

/// Runs one mutual pairing from a client thread: both approve, and the client
/// comes back open (its pairing connection is kept).
fn pair_both_ways(
    server: &Fixture,
    client_trust: SharedTrust,
    approve_peer: impl Fn(&Event) -> bool + Send + 'static,
) -> (Client, Result<TrustedPeer, String>) {
    let addr = format!("127.0.0.1:{}", server.port);
    let thread = std::thread::spawn(move || {
        let mut client = Client::connect(addr.as_str(), Peer::local("phone")).unwrap();
        let result = client.pair_mutual(DEVICE, &client_trust, |_| true);
        (client, result)
    });
    let ask = server.wait_event(|event| matches!(event, Event::PairingAsk { .. }));
    assert!(server.handle.answer_pairing(DEVICE, approve_peer(&ask)));
    thread.join().unwrap()
}

#[test]
fn mutual_pairing_with_both_approvals_trusts_each_side_and_keeps_the_client() {
    let server = Fixture::start(true);
    let (_dir, client_trust, client_token) = client_trust();
    let (mut client, result) = pair_both_ways(&server, Arc::clone(&client_trust), |_| true);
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

    // The kept connection is authorized: the same client lists the roots and
    // one folder without connecting again.
    let roots = client.roots().unwrap();
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].label, "shared");
    let names: Vec<String> = client
        .list("shared")
        .unwrap()
        .into_iter()
        .map(|entry| entry.name)
        .collect();
    assert_eq!(names, ["hello.txt"]);
    assert!(server.root.join("hello.txt").exists());

    // And the ring kept what happened on both ends.
    let server_log: Vec<String> = server
        .handle
        .logs()
        .into_iter()
        .map(|entry| entry.text)
        .collect();
    assert!(
        server_log
            .iter()
            .any(|line| line.contains("PairAsk received"))
    );
    assert!(
        server_log
            .iter()
            .any(|line| line.contains("PairApprove received"))
    );
    assert!(server_log.iter().any(|line| line.contains("Auth ok")));
    let client_log: Vec<String> = client.logs().into_iter().map(|entry| entry.text).collect();
    assert!(client_log.iter().any(|line| line.contains("PairAsk sent")));
    assert!(
        client_log
            .iter()
            .any(|line| line.contains("PairApprove received"))
    );
}

#[test]
fn a_paired_device_info_is_kept_by_device() {
    let server = Fixture::start(true);
    let (_dir, client_trust, _client_token) = client_trust();
    let (client, result) = pair_both_ways(&server, client_trust, |_| true);
    result.unwrap();
    server.wait_event(|event| matches!(event, Event::Paired { .. }));

    let info = server.handle.peer_info(DEVICE).expect("the client's info");
    assert_eq!(info.model, "phone");
    assert_eq!(info.os, std::env::consts::OS);
    assert_eq!(
        server.handle.peer_infos(),
        vec![(DEVICE.to_string(), info.clone())]
    );

    // The ask event carried the same info before the pairing finished...
    let Event::PairingAsk { peer, .. } =
        server.wait_event(|event| matches!(event, Event::PairingAsk { .. }))
    else {
        panic!("expected a pairing ask");
    };
    assert_eq!(peer.info, info);
    // ...and the client knows the server from its greeting.
    assert_eq!(client.peer_info().model, "server");
    assert!(!client.peer_info().os.is_empty());
    assert!(client.peer_info().allows(rf_device_sync::DeviceInfo::READ));
}

#[test]
fn the_ask_reaches_the_peer_before_the_initiator_answers() {
    let server = Fixture::start(true);
    let (_dir, client_trust, _client_token) = client_trust();
    let addr = format!("127.0.0.1:{}", server.port);
    let trust = Arc::clone(&client_trust);
    let events = Arc::clone(&server.events);
    let thread = std::thread::spawn(move || {
        let mut client = Client::connect(addr.as_str(), Peer::local("phone")).unwrap();
        client.pair_mutual(DEVICE, &trust, |_code| {
            // While this user still decides, the ask must already be on the
            // other side: that is what shows the code there without a wait.
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let arrived = events
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|event| matches!(event, Event::PairingAsk { .. }));
                if arrived {
                    return true;
                }
                assert!(Instant::now() < deadline, "the ask was not sent first");
                std::thread::sleep(Duration::from_millis(5));
            }
        })
    });
    // Answer the ask the server shows.
    server.wait_event(|event| matches!(event, Event::PairingAsk { .. }));
    assert!(server.handle.answer_pairing(DEVICE, true));
    assert!(thread.join().unwrap().is_ok());
    assert_eq!(server.handle.trusted().len(), 1);
}

#[test]
fn a_rejection_on_the_answerer_leaves_nothing() {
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
fn a_rejection_on_the_initiator_ends_the_ask_it_already_sent() {
    let server = Fixture::start(true);
    let (_dir, client_trust, _client_token) = client_trust();
    let addr = format!("127.0.0.1:{}", server.port);
    let trust = Arc::clone(&client_trust);
    let thread = std::thread::spawn(move || {
        let mut client = Client::connect(addr.as_str(), Peer::local("phone")).unwrap();
        client.pair_mutual(DEVICE, &trust, |_code| false)
    });
    // The ask reaches the peer at once (that is how the other screen shows
    // the code while this user decides); a refusal ends it.
    server.wait_event(|event| matches!(event, Event::PairingAsk { .. }));
    assert!(server.handle.answer_pairing(DEVICE, false));
    let error = thread.join().unwrap().unwrap_err();
    assert!(error.contains("rejected"));
    assert!(server.handle.trusted().is_empty());
    assert!(trust::entries(&client_trust).is_empty());
}

#[test]
fn with_pairing_off_the_ask_is_shown_and_approving_turns_it_on() {
    let server = Fixture::start(false);
    assert!(!server.handle.pairing_enabled());
    let (_dir, client_trust, _client_token) = client_trust();
    let addr = format!("127.0.0.1:{}", server.port);
    let trust = Arc::clone(&client_trust);
    let thread = std::thread::spawn(move || {
        let mut client = Client::connect(addr.as_str(), Peer::local("phone")).unwrap();
        client.pair_mutual(DEVICE, &trust, |_| true)
    });
    // Not a silent red error: the ask is shown, marked as off.
    let Event::PairingAsk { approval_off, .. } =
        server.wait_event(|event| matches!(event, Event::PairingAsk { .. }))
    else {
        panic!("expected a pairing ask");
    };
    assert!(approval_off, "the ask says the switch is off");
    assert!(server.handle.answer_pairing(DEVICE, true));
    assert!(thread.join().unwrap().is_ok());
    assert!(
        server.handle.pairing_enabled(),
        "the approval turned the switch on for the pairing"
    );
    assert_eq!(server.handle.trusted().len(), 1);

    // The old PIN flow is still there.
    let pin = server.handle.pin().to_string();
    let mut pin_client = server.client();
    pin_client.pair(&pin).unwrap();
    assert!(!pin_client.token().unwrap().is_empty());
}

#[test]
fn the_pairing_switch_applies_while_the_server_runs() {
    let server = Fixture::start(true);
    assert!(server.handle.pairing_enabled());
    server.handle.set_pairing_enabled(false);
    assert!(!server.handle.pairing_enabled());
    // Off is not a refusal: the ask is shown, and an approval turns it on.
    let (_dir, client_trust, _token) = client_trust();
    let addr = format!("127.0.0.1:{}", server.port);
    let trust = Arc::clone(&client_trust);
    let thread = std::thread::spawn(move || {
        let mut client = Client::connect(addr.as_str(), Peer::local("phone")).unwrap();
        client.pair_mutual(DEVICE, &trust, |_| true)
    });
    server.wait_event(|event| {
        matches!(
            event,
            Event::PairingAsk {
                approval_off: true,
                ..
            }
        )
    });
    assert!(server.handle.answer_pairing(DEVICE, true));
    assert!(thread.join().unwrap().is_ok());
    assert!(server.handle.pairing_enabled());
    assert_eq!(server.handle.trusted().len(), 1);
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
    // The token names the device, so its greeting's info is kept under it.
    assert_eq!(handle.peer_info("peer").unwrap().model, "phone");
}
