//! Loopback tests: two real peers over TCP, real temp folders.

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rf_device_sync::{
    Client, ClipboardText, DeviceInfo, Event, ModuleState, Peer, Server, ServerHandle, Settings,
};

/// One running server with its shared folder, events and sink callbacks.
struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    handle: ServerHandle,
    events: Arc<Mutex<Vec<Event>>>,
    clips: Arc<Mutex<Vec<ClipboardText>>>,
    modules: Arc<Mutex<Vec<ModuleState>>>,
    port: u16,
}

impl Fixture {
    fn start(allow_write: bool, allow_clipboard: bool, pin: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shared");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("hello.txt"), b"hello device sync").unwrap();
        fs::write(root.join("sub").join("nested.bin"), vec![7u8; 150_000]).unwrap();
        let settings = Settings {
            port: 0,
            name: "test-server".into(),
            roots: vec![root.clone()],
            allow_write,
            allow_clipboard,
            pin: pin.into(),
            ..Settings::default()
        };
        let events = Arc::new(Mutex::new(Vec::new()));
        let clips = Arc::new(Mutex::new(Vec::new()));
        let modules = Arc::new(Mutex::new(Vec::new()));
        let raised = Arc::clone(&events);
        let received = Arc::clone(&clips);
        let synced = Arc::clone(&modules);
        let handle = Server::start(
            settings,
            move |event| raised.lock().unwrap().push(event),
            move |clip| received.lock().unwrap().push(clip),
            move |state| synced.lock().unwrap().push(state),
        )
        .unwrap();
        let port = handle.port();
        Self {
            _dir: dir,
            root,
            handle,
            events,
            clips,
            modules,
            port,
        }
    }

    fn client(&self) -> Client {
        Client::connect(("127.0.0.1", self.port), Peer::local("test-client")).unwrap()
    }

    fn paired(&self, pin: &str) -> Client {
        let mut client = self.client();
        client.pair(pin).unwrap();
        client
    }

    fn events(&self) -> Vec<Event> {
        self.events.lock().unwrap().clone()
    }

    fn clips(&self) -> Vec<ClipboardText> {
        self.clips.lock().unwrap().clone()
    }

    fn modules(&self) -> Vec<ModuleState> {
        self.modules.lock().unwrap().clone()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.handle.stop();
    }
}

#[test]
fn pairs_with_the_right_pin_and_refuses_a_wrong_one() {
    let fixture = Fixture::start(false, false, "246810");
    let mut client = fixture.client();
    assert!(client.pair("000000").is_err());
    let peer = client.pair("246810").unwrap();
    assert_eq!(peer.name, "test-server");
    assert_eq!(client.peer().name, "test-server");
    assert!(client.token().is_some());
    // The paired connection works right away.
    assert_eq!(client.roots().unwrap().len(), 1);
}

#[test]
fn lists_a_shared_folder() {
    let fixture = Fixture::start(false, false, "111111");
    let mut client = fixture.paired("111111");
    let roots = client.roots().unwrap();
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].label, "shared");

    let entries = client.list("shared").unwrap();
    let names: Vec<_> = entries.iter().map(|entry| entry.name.as_str()).collect();
    assert!(names.contains(&"hello.txt"));
    assert!(names.contains(&"sub"));
    // Folders come first.
    assert!(entries[0].dir);

    let sub = client.list("shared/sub").unwrap();
    assert_eq!(sub.len(), 1);
    assert_eq!(sub[0].name, "nested.bin");
    assert_eq!(sub[0].size, 150_000);
    assert!(!sub[0].dir);
}

#[test]
fn reads_a_file_to_another_path() {
    let fixture = Fixture::start(false, false, "222222");
    let mut client = fixture.paired("222222");
    let dest = fixture._dir.path().join("copy").join("hello.txt");
    let size = client.read_to_file("shared/hello.txt", &dest).unwrap();
    assert_eq!(size, b"hello device sync".len() as u64);
    assert_eq!(fs::read(&dest).unwrap(), b"hello device sync");

    // A big file crosses several chunks intact.
    let nested = fixture._dir.path().join("nested.bin");
    let size = client
        .read_to_file("shared/sub/nested.bin", &nested)
        .unwrap();
    assert_eq!(size, 150_000);
    assert_eq!(fs::read(&nested).unwrap(), vec![7u8; 150_000]);
}

#[test]
fn writes_when_allowed_and_is_refused_when_not() {
    let allowed = Fixture::start(true, false, "333333");
    let mut client = allowed.paired("333333");
    let local = allowed._dir.path().join("upload.txt");
    fs::write(&local, b"from the client").unwrap();
    client
        .write_file("shared/incoming/upload.txt", &local)
        .unwrap();
    assert_eq!(
        fs::read(allowed.root.join("incoming").join("upload.txt")).unwrap(),
        b"from the client"
    );

    let refused = Fixture::start(false, false, "444444");
    let mut client = refused.paired("444444");
    assert!(client.write_file("shared/upload.txt", &local).is_err());
    assert!(!refused.root.join("upload.txt").exists());
}

#[test]
fn makes_renames_and_deletes_remote_entries_when_allowed() {
    let allowed = Fixture::start(true, false, "353535");
    let mut client = allowed.paired("353535");
    client.mkdir("shared/made/deep").unwrap();
    assert!(allowed.root.join("made").join("deep").is_dir());
    let local = allowed._dir.path().join("change.txt");
    fs::write(&local, b"change me").unwrap();
    client.write_file("shared/made/change.txt", &local).unwrap();
    client.rename("shared/made/change.txt", "shared/made/deep/renamed.txt").unwrap();
    assert_eq!(fs::read(allowed.root.join("made").join("deep").join("renamed.txt")).unwrap(), b"change me");
    client.delete("shared/made/deep/renamed.txt").unwrap();
    assert!(!allowed.root.join("made").join("deep").join("renamed.txt").exists());
    client.delete("shared/made").unwrap();
    assert!(!allowed.root.join("made").exists());
    // The shared root itself is never deleted.
    assert!(client.delete("shared").is_err());

    let refused = Fixture::start(false, false, "363636");
    let mut client = refused.paired("363636");
    assert!(client.mkdir("shared/no").is_err());
    assert!(!refused.root.join("no").exists());
}

#[test]
fn a_paired_client_reads_writes_and_exchanges_clipboard_and_info() {
    let fixture = Fixture::start(true, true, "135790");
    let mut client = fixture.paired("135790");

    // Read: the paired client lists the server's shared folder.
    let names: Vec<String> = client
        .list("shared")
        .unwrap()
        .into_iter()
        .map(|entry| entry.name)
        .collect();
    assert!(names.contains(&"hello.txt".to_string()));

    // Write (allow_write is on): a file from the client lands on the server.
    let local = fixture._dir.path().join("upload.txt");
    fs::write(&local, b"two-way").unwrap();
    client
        .write_file("shared/incoming/upload.txt", &local)
        .unwrap();
    assert_eq!(
        fs::read(fixture.root.join("incoming").join("upload.txt")).unwrap(),
        b"two-way"
    );

    // Clipboard, both ways.
    client.send_clipboard("from client").unwrap();
    assert_eq!(fixture.clips(), [ClipboardText::new("from client", false)]);
    assert_eq!(fixture.handle.send_clipboard("from server"), 1);
    assert_eq!(
        client.recv_clipboard().unwrap(),
        ClipboardText::new("from server", false)
    );

    // Device info, both ways: the client knows the server from its greeting...
    let server_info = client.peer_info();
    assert_eq!(server_info.model, "test-server");
    assert_eq!(server_info.os, std::env::consts::OS);
    assert!(server_info.allows(DeviceInfo::READ));
    assert!(server_info.allows(DeviceInfo::WRITE));
    assert!(server_info.allows(DeviceInfo::CLIPBOARD));
    // ...and the server's pairing event carried the client's.
    let ask = fixture
        .events()
        .into_iter()
        .find(|event| matches!(event, Event::PairingRequest { .. }))
        .expect("the pairing request");
    let Event::PairingRequest { peer, .. } = ask else {
        unreachable!()
    };
    assert_eq!(peer.info.model, "test-client");
    assert_eq!(peer.info.os, std::env::consts::OS);
}

#[test]
fn refuses_paths_that_escape_the_root() {
    let fixture = Fixture::start(false, false, "555555");
    let mut client = fixture.paired("555555");
    assert!(client.list("shared/..").is_err());
    assert!(client.list("shared/../shared").is_err());
    assert!(client.list("shared/C:/Windows").is_err());
    assert!(client.list("no-such-root").is_err());
    let dest = fixture._dir.path().join("escaped.txt");
    assert!(client.read_to_file("shared/../secret.txt", &dest).is_err());
    assert!(!dest.exists());
}

#[test]
fn the_token_is_needed_after_pairing() {
    let fixture = Fixture::start(false, false, "666666");
    let first = fixture.paired("666666");
    let token = first.token().unwrap().to_string();
    assert!(!token.is_empty());

    // A fresh connection knows nothing until it proves the token.
    let mut fresh = fixture.client();
    assert!(fresh.roots().is_err());

    // A wrong token closes the connection.
    let mut wrong = fixture.client();
    assert!(wrong.auth("deadbeef").is_err());

    let mut right = fixture.client();
    right.auth(&token).unwrap();
    assert_eq!(right.roots().unwrap().len(), 1);
}

#[test]
fn clipboard_arrives_marked_in_both_directions() {
    let fixture = Fixture::start(false, true, "777777");
    let mut client = fixture.paired("777777");

    client.send_clipboard("plain text").unwrap();
    client.send_clipboard_marked("hunter2", true).unwrap();
    let clips = fixture.clips();
    assert_eq!(clips.len(), 2);
    assert_eq!(clips[0], ClipboardText::new("plain text", false));
    assert_eq!(clips[1], ClipboardText::new("hunter2", true));
    assert!(!format!("{:?}", clips[1]).contains("hunter2"));

    // Server -> client, through the broadcast to paired connections.
    assert_eq!(fixture.handle.send_clipboard("from the server"), 1);
    // A push that arrives between requests is read with the next reply and
    // queued, so the app's timer can take it without blocking on the socket.
    client.roots().unwrap();
    assert_eq!(
        client.take_clipboard(),
        vec![ClipboardText::new("from the server", false)]
    );
    assert!(
        client.take_clipboard().is_empty(),
        "each text is taken once"
    );
    assert_eq!(fixture.handle.send_clipboard_marked("one-time", true), 1);
    let item = client.recv_clipboard().unwrap();
    assert_eq!(item.text, "one-time");
    assert!(item.sensitive);

    // The rings keep what was received, newest first, without persistence.
    let history = client.clipboard_history();
    assert_eq!(history[0].text, "one-time");
    assert_eq!(history[1].text, "from the server");
    assert_eq!(fixture.handle.clipboard_history().len(), 2);
}

#[test]
fn module_state_syncs_from_a_paired_peer() {
    let fixture = Fixture::start(false, false, "999999");
    let mut client = fixture.paired("999999");
    let payload = serde_json::json!({"balance": 120.5, "currency": "USD", "accounts": [1, 2]});
    client
        .send_module_sync("monefy", "snapshot", payload.clone())
        .unwrap();

    // The server hands it to the module...
    let received = fixture.modules();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].module, "monefy");
    assert_eq!(received[0].kind, "snapshot");
    assert_eq!(received[0].payload, payload);

    // ...and keeps the last state per module, readable from the handle.
    assert_eq!(fixture.handle.module_states(), received);
    assert_eq!(
        fixture.handle.module_state("monefy").unwrap().payload,
        payload
    );
    assert!(fixture.handle.module_state("other").is_none());

    client
        .send_module_sync("monefy", "snapshot", serde_json::json!({"balance": 7}))
        .unwrap();
    assert_eq!(fixture.handle.module_states().len(), 1);
    assert_eq!(
        fixture.handle.module_state("monefy").unwrap().payload,
        serde_json::json!({"balance": 7})
    );
    // Our own echo is the ack, not a push to drain.
    assert!(client.module_syncs().is_empty());
}

#[test]
fn module_state_needs_auth() {
    let fixture = Fixture::start(false, false, "123321");
    let mut client = fixture.client();
    assert!(
        client
            .send_module_sync("monefy", "snapshot", serde_json::json!({"balance": 1}))
            .is_err()
    );
    assert!(fixture.modules().is_empty());
    assert!(fixture.handle.module_states().is_empty());
}

#[test]
fn clipboard_is_refused_when_disallowed() {
    let fixture = Fixture::start(false, false, "888888");
    let mut client = fixture.paired("888888");
    assert!(client.send_clipboard("nope").is_err());
    assert!(fixture.clips().is_empty());
    assert!(
        fixture
            .events()
            .iter()
            .all(|event| !matches!(event, Event::Error { .. }))
    );
}

#[test]
fn the_running_switches_apply_at_once() {
    let fixture = Fixture::start(false, false, "121212");
    let mut client = fixture.paired("121212");
    assert!(!fixture.handle.allow_clipboard());
    assert!(client.send_clipboard("no").is_err());

    fixture.handle.set_allow_clipboard(true);
    assert!(fixture.handle.allow_clipboard());
    client.send_clipboard("yes").unwrap();
    assert_eq!(fixture.clips(), [ClipboardText::new("yes", false)]);

    let local = fixture._dir.path().join("live.txt");
    fs::write(&local, b"live").unwrap();
    assert!(client.write_file("shared/live.txt", &local).is_err());
    fixture.handle.set_allow_write(true);
    assert!(fixture.handle.allow_write());
    client.write_file("shared/live.txt", &local).unwrap();
    assert_eq!(fs::read(fixture.root.join("live.txt")).unwrap(), b"live");
}

#[test]
fn a_closed_port_is_refused_at_once() {
    // A port that was bound and freed: nothing listens there any more.
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let started = std::time::Instant::now();
    assert!(Client::connect(("127.0.0.1", port), Peer::local("x")).is_err());
    assert!(
        started.elapsed() < std::time::Duration::from_secs(7),
        "the bounded attempts end quickly, not at the OS's ~20 s"
    );
}

#[test]
fn the_server_starts_with_the_app_unless_stopped() {
    use rf_device_sync::trust;

    let off = Settings {
        port: 0,
        server_auto_start: false,
        ..Settings::default()
    };
    let trust = trust::shared_memory();
    let none = Server::start_if_enabled(off, trust.clone(), |_| {}, |_| {}, |_| {}).unwrap();
    assert!(none.is_none(), "the user stopped it");

    let on = Settings {
        port: 0,
        server_auto_start: true,
        ..Settings::default()
    };
    let mut some = Server::start_if_enabled(on, trust, |_| {}, |_| {}, |_| {})
        .unwrap()
        .expect("it starts");
    assert_ne!(some.port(), 0);
    some.stop();
}

#[test]
fn an_idle_client_polls_a_pushed_clipboard_without_waiting() {
    let fixture = Fixture::start(false, true, "777777");
    let mut client = fixture.paired("777777");
    // The server pushes with no request from the client...
    assert_eq!(fixture.handle.send_clipboard("pushed"), 1);
    // ...and the client reads it without blocking (the data may still be in
    // flight on the loopback, so retry a moment).
    let mut clips = Vec::new();
    for _ in 0..100 {
        clips = client.poll().unwrap();
        if !clips.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(clips, vec![ClipboardText::new("pushed", false)]);
    // Nothing left: a second poll returns at once with nothing.
    assert!(client.poll().unwrap().is_empty());
    // The ring kept it for the page.
    assert_eq!(client.clipboard_history()[0].text, "pushed");
}
