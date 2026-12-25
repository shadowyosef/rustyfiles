//! The wire protocol: one JSON message per line over TCP.
//!
//! Both devices speak the same protocol - each one is a server and a client -
//! so every message can travel in either direction. The `t`/`d` tagging keeps
//! a line readable while leaving room for new kinds.
//!
//! A clipboard message may carry a secret (a password, a one-time code). This
//! crate never logs it, and [`ClipboardText`] (what the app gets) redacts it in
//! `Debug` when sensitive; `Message`'s own derived `Debug` still shows fields,
//! so do not log raw messages.

use std::io::{self, BufRead, Write};

use serde::{Deserialize, Serialize};

/// The default TCP port of Device Sync.
pub const DEFAULT_PORT: u16 = 45800;

/// Raw bytes per chunk before base64: big enough to be fast, small enough
/// that one JSON line stays well under the line limit.
pub const CHUNK: usize = 64 * 1024;

/// Longest accepted line. Chunks are ~87 KiB once base64 is added, so this is
/// generous for entry lists while still bounding what a peer can make us hold.
pub const MAX_LINE: usize = 8 * 1024 * 1024;

/// What one device is and can do, exchanged in the greeting so each side can
/// show the other's storage, battery and permissions.
///
/// Every field has a default: an older peer that sends none still connects,
/// and a newer peer may send fields an older one ignores.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceInfo {
    /// The device's model or name ("Pixel 8", "ThinkPad").
    pub model: String,
    /// The operating system ("Android 15", "Windows 11").
    pub os: String,
    /// Free space on the shared storage, in bytes (0 when unknown).
    pub storage_free: u64,
    /// Total space on the shared storage, in bytes (0 when unknown).
    pub storage_total: u64,
    /// Battery charge, 0-100 (0 when unknown); [`set_battery`](Self::set_battery)
    /// keeps it in range.
    pub battery: u8,
    /// Is the battery charging?
    pub charging: bool,
    /// The network in use ("Wi-Fi", "Ethernet").
    pub network: String,
    /// Seconds since the device started.
    pub uptime_secs: u64,
    /// What this side allows a paired peer to do: [`READ`](Self::READ),
    /// [`WRITE`](Self::WRITE), [`CLIPBOARD`](Self::CLIPBOARD).
    pub permissions: Vec<String>,
}

impl DeviceInfo {
    /// A permission: the peer may list and read the shared folders.
    pub const READ: &'static str = "read";
    /// A permission: the peer may write into the shared folders.
    pub const WRITE: &'static str = "write";
    /// A permission: the peer may exchange clipboard text.
    pub const CLIPBOARD: &'static str = "clipboard";

    /// The info an app can state without asking the system: its own name and
    /// platform. Everything else stays at its default (unknown).
    pub fn basic(name: impl Into<String>, platform: impl Into<String>) -> Self {
        Self {
            model: name.into(),
            os: platform.into(),
            ..Self::default()
        }
    }

    /// Sets the battery charge, clamped to 0-100.
    pub fn set_battery(&mut self, percent: u8) {
        self.battery = percent.min(100);
    }

    /// Does this side allow `permission`?
    pub fn allows(&self, permission: &str) -> bool {
        self.permissions.iter().any(|allowed| allowed == permission)
    }
}

/// Who is on the other end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    pub name: String,
    pub platform: String,
    pub version: String,
    /// What the device is and can do; an older peer sends none.
    #[serde(default)]
    pub info: DeviceInfo,
}

impl Peer {
    /// This device, named by its settings, with the basic info filled in.
    pub fn local(name: impl Into<String>) -> Self {
        let name = name.into();
        let platform = std::env::consts::OS.to_string();
        Self {
            info: DeviceInfo::basic(name.clone(), platform.clone()),
            name,
            platform,
            version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }

    /// The same peer with the app's fuller device info (storage, battery...).
    pub fn with_info(mut self, info: DeviceInfo) -> Self {
        self.info = info;
        self
    }
}

/// A folder one device shares; requests address it as `label/relative/path`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Root {
    pub label: String,
    /// The folder on the sharing device, for display only.
    pub path: String,
}

/// One item of a listed folder, relative to the folder being listed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
    /// Milliseconds since the Unix epoch (0 when unknown).
    pub modified: u64,
}

/// Clipboard text as the app receives it. `sensitive` tells the app to keep
/// the text briefly (or not at all) and to never show it in a history UI.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardText {
    pub text: String,
    pub sensitive: bool,
}

impl ClipboardText {
    pub fn new(text: impl Into<String>, sensitive: bool) -> Self {
        Self {
            text: text.into(),
            sensitive,
        }
    }
}

// A sensitive text must not leak through a log line that formats the item.
impl std::fmt::Debug for ClipboardText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.sensitive {
            f.debug_struct("ClipboardText")
                .field("text", &"<sensitive>")
                .field("sensitive", &true)
                .finish()
        } else {
            f.debug_struct("ClipboardText")
                .field("text", &self.text)
                .field("sensitive", &false)
                .finish()
        }
    }
}

/// One module's state, as the app receives it: the module that owns it, what
/// kind of state it is, and the payload. The core never looks inside the
/// payload - it is the module's own JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModuleState {
    pub module: String,
    pub kind: String,
    pub payload: serde_json::Value,
}

impl ModuleState {
    pub fn new(
        module: impl Into<String>,
        kind: impl Into<String>,
        payload: serde_json::Value,
    ) -> Self {
        Self {
            module: module.into(),
            kind: kind.into(),
            payload,
        }
    }

    /// The wire message carrying this state.
    pub fn message(&self) -> Message {
        Message::ModuleSync {
            module: self.module.clone(),
            kind: self.kind.clone(),
            payload: self.payload.clone(),
        }
    }
}

/// Every message of the protocol, in both directions.
// A `payload` is arbitrary JSON, so `Eq` cannot be derived (numbers are not).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", content = "d")]
pub enum Message {
    /// First message on every connection, from each side.
    Hello(Peer),
    /// Ask to pair, proving knowledge of the 6-digit PIN.
    PairRequest {
        pin: String,
    },
    /// The PIN was right; the token authorizes later connections.
    PairAccepted {
        token: String,
        peer: Peer,
    },
    /// The PIN was wrong (or attempts are backed off).
    PairRejected {
        reason: String,
    },
    /// Mutual pairing starts: the initiator proposes the 6-digit code both
    /// screens show and says who it is (the code is a check the two users
    /// compare, not a secret).
    PairAsk {
        peer: Peer,
        code: String,
        device: String,
        fingerprint: String,
    },
    /// One side approved: its token is what the peer keeps to trust it.
    PairApprove {
        token: String,
        device: String,
        fingerprint: String,
    },
    /// Prove an earlier pairing on this connection.
    Auth {
        token: String,
    },
    /// The sender wants its own device forgotten (trust and token).
    Unpair {
        device: String,
    },
    /// The trust entry is gone.
    Unpaired {
        device: String,
    },
    /// Ask which folders the other device shares.
    Roots,
    RootsList {
        roots: Vec<Root>,
    },
    /// List one folder, addressed as `label/relative/path`.
    List {
        path: String,
    },
    Entries {
        path: String,
        entries: Vec<Entry>,
    },
    /// Read one file (or a byte range when `offset`/`length` are set).
    Read {
        path: String,
        #[serde(default)]
        offset: u64,
        #[serde(default)]
        length: Option<u64>,
    },
    ReadChunk {
        path: String,
        data: String,
    },
    ReadDone {
        path: String,
        size: u64,
        #[serde(default)]
        total: Option<u64>,
    },
    /// Write one file: `Write`, then chunks, then `WriteDone`.
    /// When `offset > 0`, the receiver appends to resume a partial transfer.
    Write {
        path: String,
        size: u64,
        #[serde(default)]
        offset: u64,
    },
    WriteChunk {
        data: String,
    },
    WriteDone {
        path: String,
    },
    /// Make one folder (and its parents) under a shared root.
    Mkdir {
        path: String,
    },
    /// Rename (or move) one entry inside the shared roots.
    Rename {
        from: String,
        to: String,
    },
    /// Delete one file or folder under a shared root.
    Delete {
        path: String,
    },
    /// The reply to Mkdir, Rename and Delete.
    Done {
        path: String,
    },
    /// Clipboard text, either direction after pairing.
    Clipboard {
        text: String,
        sensitive: bool,
    },
    /// A module's state (a Monefy snapshot, say), either direction after
    /// pairing. The payload is opaque JSON to the core.
    ModuleSync {
        module: String,
        kind: String,
        payload: serde_json::Value,
    },
    /// Anything that failed, with a human-readable reason.
    Error {
        message: String,
    },
}

impl Message {
    /// The variant name, for error strings that must not echo a clipboard.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Hello(_) => "Hello",
            Self::PairRequest { .. } => "PairRequest",
            Self::PairAccepted { .. } => "PairAccepted",
            Self::PairRejected { .. } => "PairRejected",
            Self::PairAsk { .. } => "PairAsk",
            Self::PairApprove { .. } => "PairApprove",
            Self::Auth { .. } => "Auth",
            Self::Unpair { .. } => "Unpair",
            Self::Unpaired { .. } => "Unpaired",
            Self::Roots => "Roots",
            Self::RootsList { .. } => "RootsList",
            Self::List { .. } => "List",
            Self::Entries { .. } => "Entries",
            Self::Read { .. } => "Read",
            Self::ReadChunk { .. } => "ReadChunk",
            Self::ReadDone { .. } => "ReadDone",
            Self::Write { .. } => "Write",
            Self::WriteChunk { .. } => "WriteChunk",
            Self::WriteDone { .. } => "WriteDone",
            Self::Mkdir { .. } => "Mkdir",
            Self::Rename { .. } => "Rename",
            Self::Delete { .. } => "Delete",
            Self::Done { .. } => "Done",
            Self::Clipboard { .. } => "Clipboard",
            Self::ModuleSync { .. } => "ModuleSync",
            Self::Error { .. } => "Error",
        }
    }
}

/// Writes one message as a JSON line and flushes it.
pub fn send(out: &mut impl Write, message: &Message) -> io::Result<()> {
    let mut line = serde_json::to_vec(message).map_err(io::Error::other)?;
    line.push(b'\n');
    out.write_all(&line)?;
    out.flush()
}

/// Reads one message; `None` means the peer closed the connection cleanly.
pub fn recv(input: &mut impl BufRead) -> io::Result<Option<Message>> {
    let mut line = String::new();
    // Read at most one byte past the limit, so a huge line is refused instead
    // of being buffered whole.
    let read = std::io::Read::take(&mut *input, (MAX_LINE + 1) as u64).read_line(&mut line)?;
    if read == 0 {
        return Ok(None);
    }
    if line.len() > MAX_LINE || !line.ends_with('\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "message too long",
        ));
    }
    let message = serde_json::from_str(line.trim_end()).map_err(io::Error::other)?;
    Ok(Some(message))
}

/// Base64 of raw bytes, the only text-safe way to carry file data in JSON.
pub fn encode_bytes(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Raw bytes back from a chunk message.
pub fn decode_bytes(data: &str) -> Result<Vec<u8>, String> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(data.as_bytes())
        .map_err(|error| format!("bad base64 chunk: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_roundtrip_as_lines() {
        let messages = [
            Message::Hello(Peer::local("laptop")),
            Message::PairRequest {
                pin: "123456".into(),
            },
            Message::PairAsk {
                peer: Peer::local("phone"),
                code: "654321".into(),
                device: "dev".into(),
                fingerprint: "0badf00d".into(),
            },
            Message::PairApprove {
                token: "tok".into(),
                device: "dev".into(),
                fingerprint: "0badf00d".into(),
            },
            Message::Unpair {
                device: "dev".into(),
            },
            Message::Unpaired {
                device: "dev".into(),
            },
            Message::Roots,
            Message::Entries {
                path: "Docs".into(),
                entries: vec![Entry {
                    name: "a.txt".into(),
                    dir: false,
                    size: 3,
                    modified: 0,
                }],
            },
            Message::Clipboard {
                text: "x".into(),
                sensitive: true,
            },
            Message::ModuleSync {
                module: "monefy".into(),
                kind: "snapshot".into(),
                payload: serde_json::json!({"balance": 12.5, "currency": "USD"}),
            },
            Message::Mkdir {
                path: "Docs/new".into(),
            },
            Message::Rename {
                from: "Docs/a.txt".into(),
                to: "Docs/b.txt".into(),
            },
            Message::Delete {
                path: "Docs/b.txt".into(),
            },
            Message::Done {
                path: "Docs/b.txt".into(),
            },
        ];
        let mut wire = Vec::new();
        for message in &messages {
            send(&mut wire, message).unwrap();
        }
        assert_eq!(
            wire.iter().filter(|byte| **byte == b'\n').count(),
            messages.len()
        );
        let mut input = wire.as_slice();
        for message in &messages {
            assert_eq!(recv(&mut input).unwrap().as_ref(), Some(message));
        }
        assert_eq!(recv(&mut input).unwrap(), None);
    }

    #[test]
    fn an_older_hello_without_info_still_connects() {
        let line = r#"{"t":"Hello","d":{"name":"old","platform":"linux","version":"0.1.0"}}"#;
        let Message::Hello(peer) = serde_json::from_str(line).unwrap() else {
            panic!("expected a Hello");
        };
        assert_eq!(peer.name, "old");
        assert_eq!(peer.info, DeviceInfo::default());

        // And the other way: a new peer's info reaches an old field set.
        let info = DeviceInfo {
            model: "Pixel 8".into(),
            os: "Android 15".into(),
            storage_free: 1_000,
            storage_total: 4_000,
            battery: 80,
            charging: true,
            network: "Wi-Fi".into(),
            uptime_secs: 42,
            permissions: vec![DeviceInfo::READ.into(), DeviceInfo::WRITE.into()],
        };
        let peer = Peer::local("phone").with_info(info.clone());
        let json = serde_json::to_string(&Message::Hello(peer)).unwrap();
        let Message::Hello(back) = serde_json::from_str(&json).unwrap() else {
            panic!("expected a Hello");
        };
        assert_eq!(back.info, info);
        assert!(back.info.allows(DeviceInfo::WRITE));
        assert!(!back.info.allows(DeviceInfo::CLIPBOARD));
    }

    #[test]
    fn basic_info_and_battery() {
        let mut info = DeviceInfo::basic("laptop", "windows");
        assert_eq!(info.model, "laptop");
        assert_eq!(info.os, "windows");
        assert_eq!(info.battery, 0);
        assert!(info.permissions.is_empty());
        info.set_battery(250);
        assert_eq!(info.battery, 100, "a battery stays 0-100");
        info.set_battery(55);
        assert_eq!(info.battery, 55);
    }

    #[test]
    fn refuses_an_oversized_line() {
        let mut line = vec![b' '; MAX_LINE + 10];
        line.push(b'\n');
        let error = recv(&mut line.as_slice()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn base64_roundtrips_binary() {
        let bytes: Vec<u8> = (0..=255u8).cycle().take(1000).collect();
        assert_eq!(decode_bytes(&encode_bytes(&bytes)).unwrap(), bytes);
        assert!(decode_bytes("not base64!").is_err());
    }

    #[test]
    fn sensitive_text_is_redacted_in_debug() {
        let secret = ClipboardText::new("hunter2", true);
        assert!(!format!("{secret:?}").contains("hunter2"));
        let plain = ClipboardText::new("hello", false);
        assert!(format!("{plain:?}").contains("hello"));
    }
}
