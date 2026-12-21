//! The channels over a paired Link session: the connected devices, the
//! messages that come from them (clipboard, notices, files) into an inbox the
//! page drains, and sending a clipboard text or a file to them.
//!
//! One thread per connected device reads its messages and writes a file offer
//! into the Downloads folder as it arrives, so a big transfer does not sit in
//! memory and the UI only sees short events.

use std::collections::{HashMap, VecDeque};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use base64::Engine as _;
use gpui_kit::RenderImage;
use notch_link::peer::Peer;
use notch_link_proto::{Capability, DeviceInfo, Message, PROTOCOL_VERSION, Platform};

use crate::services::share_client::safe_name;

/// What a connected device sent, for the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Incoming {
    /// A text to put in the clipboard.
    Clipboard(String),
    /// Something to show (a notification, the media that started, an error).
    Notice(String),
    /// A file finished writing, at this path.
    FileSaved(String),
}

/// One module's last shared state (Monefy's expenses, ...).
#[derive(Clone, Debug, PartialEq)]
pub struct ModuleState {
    pub module: String,
    pub kind: String,
    pub payload: serde_json::Value,
}

/// One paired, connected device.
#[derive(Clone)]
pub struct Connected {
    pub name: String,
    pub platform: String,
    peer: Arc<Mutex<Peer>>,
    stop: Arc<AtomicBool>,
}

impl Connected {
    pub fn send(&self, msg: &Message) -> Result<(), String> {
        self.peer.lock().map_err(|_| "peer poisoned".to_string())?.send(msg)
    }
}

struct Inner {
    peers: Mutex<Vec<Connected>>,
    inbox: Mutex<VecDeque<Incoming>>,
    /// The last screen or camera frame (replaced, never queued: only the newest matters).
    frame: Mutex<Option<Arc<RenderImage>>>,
    /// Whether a connected device may move the pointer and type (off by default).
    input_allowed: Arc<AtomicBool>,
    /// The last state each module shared.
    modules: Mutex<HashMap<String, ModuleState>>,
    save_dir: PathBuf,
}

/// The channels of this Link runtime (cheap to clone: the state is shared).
#[derive(Clone)]
pub struct Channels(Arc<Inner>);

/// The most inbox entries kept (the page drains them; an old one is dropped).
const INBOX_MAX: usize = 50;
/// One file chunk is sent as this many raw bytes (base64 in the JSON frame stays
/// under the 64 KB a Noise message takes).
const CHUNK: usize = 32 * 1024;

impl Channels {
    /// `save_dir`: where files from the other devices are written.
    pub fn new(save_dir: PathBuf) -> Self {
        Self(Arc::new(Inner {
            peers: Mutex::new(Vec::new()),
            inbox: Mutex::new(VecDeque::new()),
            frame: Mutex::new(None),
            input_allowed: Arc::new(AtomicBool::new(false)),
            modules: Mutex::new(HashMap::new()),
            save_dir,
        }))
    }

    /// Registers a paired peer and starts reading it on its own thread.
    pub fn add(&self, peer: Peer, device: DeviceInfo) -> Connected {
        let _ = peer.send(&Message::Hello {
            version: PROTOCOL_VERSION,
            device: our_device(),
            capabilities: vec![Capability::Clipboard, Capability::Storage, Capability::Notifications],
        });
        let peer = Arc::new(Mutex::new(peer));
        let stop = Arc::new(AtomicBool::new(false));
        let connected = Connected { name: device.name.clone(), platform: platform_name(&device.platform), peer: peer.clone(), stop: stop.clone() };
        lock(&self.0.peers).push(connected.clone());
        let inner = self.0.clone();
        std::thread::Builder::new()
            .name("rf-link-channels".into())
            .spawn(move || dispatch(peer, stop, inner))
            .ok();
        connected
    }

    pub fn peers(&self) -> Vec<Connected> {
        lock(&self.0.peers).clone()
    }

    /// Closes one device's connection and forgets it.
    pub fn disconnect(&self, name: &str) {
        let mut peers = lock(&self.0.peers);
        if let Some(at) = peers.iter().position(|p| p.name == name) {
            let peer = peers.remove(at);
            peer.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Sends one message to every connected device; how many took it.
    pub fn broadcast(&self, msg: &Message) -> usize {
        self.peers().iter().filter(|p| p.send(msg).is_ok()).count()
    }

    /// What came since the last call.
    pub fn take_inbox(&self) -> Vec<Incoming> {
        lock(&self.0.inbox).drain(..).collect()
    }

    /// The newest screen or camera frame, once.
    pub fn take_frame(&self) -> Option<Arc<RenderImage>> {
        lock(&self.0.frame).take()
    }

    /// Whether a device may control the pointer and keyboard.
    pub fn input_allowed(&self) -> bool {
        self.0.input_allowed.load(Ordering::Relaxed)
    }

    pub fn set_input_allowed(&self, on: bool) {
        self.0.input_allowed.store(on, Ordering::Relaxed);
    }

    /// The last state of each module that shared one, by name.
    pub fn modules(&self) -> Vec<ModuleState> {
        let map = lock(&self.0.modules);
        let mut list: Vec<ModuleState> = map.values().cloned().collect();
        list.sort_by(|a, b| a.module.cmp(&b.module));
        list
    }

    /// Sends `path` to every connected device (offer, chunks, done). Blocking:
    /// the page runs it on a background thread.
    pub fn send_file(&self, path: &Path) -> Result<usize, String> {
        let peers = self.peers();
        if peers.is_empty() {
            return Err("no connected device".into());
        }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
        let mut sent = 0;
        for peer in peers {
            if peer.send(&Message::FileOffer { name: name.clone(), size, hash: String::new() }).is_err() {
                continue;
            }
            let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
            let mut buf = vec![0u8; CHUNK];
            let mut ok = true;
            loop {
                let n = file.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                let data = base64::engine::general_purpose::STANDARD.encode(&buf[..n]);
                if peer.send(&Message::FileChunk { data }).is_err() {
                    ok = false;
                    break;
                }
            }
            if ok && peer.send(&Message::FileDone).is_ok() {
                sent += 1;
            }
        }
        Ok(sent)
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A base64 JPEG (a screen or camera frame) as the app's image.
fn frame(jpeg: &str) -> Option<Arc<RenderImage>> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(jpeg.as_bytes()).ok()?;
    let picture = image::load_from_memory(&bytes).ok()?.to_rgba8();
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(picture)])))
}

fn push(inner: &Inner, item: Incoming) {
    let mut inbox = lock(&inner.inbox);
    if inbox.len() >= INBOX_MAX {
        inbox.pop_front();
    }
    inbox.push_back(item);
}

fn our_device() -> DeviceInfo {
    DeviceInfo {
        name: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "rustyfiles".into()),
        platform: Platform::Windows,
        version: "0.1.0".into(),
    }
}

fn platform_name(platform: &Platform) -> String {
    match platform {
        Platform::Windows => "Windows".into(),
        Platform::Android => "Android".into(),
        Platform::Other(name) => name.clone(),
    }
}

/// Reads one peer until it closes or `stop` is set.
fn dispatch(peer: Arc<Mutex<Peer>>, stop: Arc<AtomicBool>, inner: Arc<Inner>) {
    let mut file: Option<(std::fs::File, PathBuf, u64)> = None;
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let msg = {
            let peer = match peer.lock() {
                Ok(peer) => peer,
                Err(_) => break,
            };
            match peer.recv_result(Duration::from_millis(400)) {
                Ok(msg) => Some(msg),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                Err(_) => break,
            }
        };
        match msg {
            None => {}
            Some(Message::Ping) => {
                if let Ok(peer) = peer.lock() {
                    let _ = peer.send(&Message::Pong);
                }
            }
            Some(Message::Clipboard { text, sensitive }) if !sensitive => push(&inner, Incoming::Clipboard(text)),
            Some(Message::Notification { app, title, body }) => push(&inner, Incoming::Notice(format!("{app}: {title} {body}"))),
            Some(Message::Media { title, artist, playing }) => push(
                &inner,
                Incoming::Notice(format!("{title} — {artist} ({})", if playing { "playing" } else { "paused" })),
            ),
            Some(Message::ScreenFrame { jpeg }) | Some(Message::CameraFrame { jpeg }) => {
                if let Some(picture) = frame(&jpeg) {
                    *lock(&inner.frame) = Some(picture);
                }
            }
            Some(Message::CallAction { number, action }) => push(&inner, Incoming::Notice(format!("{number} ({action:?})"))),
            Some(Message::Sms { number, text }) => push(&inner, Incoming::Notice(format!("{number}: {text}"))),
            Some(Message::ModuleSync { module, kind, payload }) => {
                let short: String = payload.to_string().chars().take(120).collect();
                push(&inner, Incoming::Notice(format!("{module} · {kind}: {short}")));
                lock(&inner.modules).insert(module.clone(), ModuleState { module, kind, payload });
            }
            Some(Message::Input { event }) => {
                if inner.input_allowed.load(Ordering::Relaxed) {
                    crate::services::input::inject(&event.kind, event.x, event.y, &event.key);
                }
            }
            Some(Message::FileOffer { name, .. }) => {
                let path = unique(&inner.save_dir.join(safe_name(&name)));
                match std::fs::File::create(&path) {
                    Ok(f) => file = Some((f, path, 0)),
                    Err(e) => push(&inner, Incoming::Notice(format!("{path:?}: {e}"))),
                }
            }
            Some(Message::FileChunk { data }) => {
                if let Some((f, _, written)) = file.as_mut()
                    && let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data.as_bytes())
                    && f.write_all(&bytes).is_ok()
                {
                    *written += bytes.len() as u64;
                }
            }
            Some(Message::FileDone) => {
                if let Some((_, path, _)) = file.take() {
                    push(&inner, Incoming::FileSaved(path.display().to_string()));
                }
            }
            Some(_) => {}
        }
    }
    if let Some((_, path, _)) = file.take() {
        push(&inner, Incoming::FileSaved(path.display().to_string()));
    }
}

/// `name (2).ext` when the name is taken.
fn unique(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    let ext = path.extension().map(|s| format!(".{}", s.to_string_lossy())).unwrap_or_default();
    for n in 2..1000 {
        let candidate = path.with_file_name(format!("{stem} ({n}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    path.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;
    use notch_link::identity::Identity;
    use notch_link::pairing;
    use std::net::{TcpListener, TcpStream};

    fn device(name: &str) -> DeviceInfo {
        DeviceInfo { name: name.into(), platform: Platform::Windows, version: "0.1.0".into() }
    }

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rf-link-channels-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Two paired peers: (the listening side's Peer, the other side's Peer).
    fn pair() -> (Peer, Peer) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let identity = Identity::generate();
            let paired = pairing::respond(&mut stream, &identity, "123456", device("phone"), |_| true).unwrap();
            Peer::from_session(stream.try_clone().unwrap(), paired.session).unwrap()
        });
        let mut stream = TcpStream::connect(addr).unwrap();
        let identity = Identity::generate();
        let paired = pairing::request(&mut stream, &identity, "123456", device("laptop")).unwrap();
        let mine = Peer::from_session(stream.try_clone().unwrap(), paired.session).unwrap();
        (server.join().unwrap(), mine)
    }

    #[test]
    fn a_clipboard_text_arrives_in_the_inbox() {
        let dir = temp("clip");
        let channels = Channels::new(dir.clone());
        let (theirs, mine) = pair();
        channels.add(theirs, device("phone"));
        mine.send(&Message::Clipboard { text: "hello".into(), sensitive: false }).unwrap();
        let mut got = Vec::new();
        for _ in 0..40 {
            got.extend(channels.take_inbox());
            if !got.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(got, vec![Incoming::Clipboard("hello".into())]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_arrives_in_the_save_folder() {
        let dir = temp("file");
        let channels = Channels::new(dir.clone());
        let (theirs, mine) = pair();
        channels.add(theirs, device("phone"));
        let src = dir.join("source.bin");
        std::fs::write(&src, vec![7u8; CHUNK + 100]).unwrap();
        // the sending side is the raw peer: offer, chunks, done
        mine.send(&Message::FileOffer { name: "sent.bin".into(), size: CHUNK as u64 + 100, hash: String::new() }).unwrap();
        for chunk in std::fs::read(&src).unwrap().chunks(CHUNK) {
            mine.send(&Message::FileChunk { data: base64::engine::general_purpose::STANDARD.encode(chunk) }).unwrap();
        }
        mine.send(&Message::FileDone).unwrap();
        let mut saved = None;
        for _ in 0..60 {
            for item in channels.take_inbox() {
                if let Incoming::FileSaved(path) = item {
                    saved = Some(path);
                }
            }
            if saved.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let saved = saved.expect("the file was saved");
        assert_eq!(std::fs::read(saved).unwrap(), std::fs::read(&src).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
