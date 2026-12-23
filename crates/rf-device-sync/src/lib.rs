//! Device Sync: two devices on a local network find each other, pair and
//! then exchange files and clipboard text, each one both server and client.
//!
//! This is the shared core that runs inside rustyfiles (Windows) and Shadow
//! Notch (Android): pure Rust, std networking with threads, serde on the wire.
//! It never touches the OS clipboard and draws nothing - the apps do that.
//!
//! - [`proto`]: the wire messages, one JSON line each over TCP.
//! - [`settings`]: what is shared, which channels are allowed, this device's id.
//! - [`server`]: the listening side ([`Server`], [`ServerHandle`]).
//! - [`client`]: the connecting side ([`Client`]).
//! - [`discovery`]: the UDP beacon and the peers it finds.
//! - [`trust`]: the trusted devices (JSON in the config folder).
//! - [`autoconnect`]: connecting to trusted peers with no user step.

pub mod autoconnect;
pub mod client;
pub mod discovery;
pub mod logs;
pub mod proto;
pub mod server;
pub mod settings;
pub mod trust;

mod auth;
mod files;
mod history;
mod identity;
mod incoming;
mod modules;
mod mutual;
mod pairing;
mod paths;
mod peers;
mod session;

pub use client::Client;
pub use discovery::{Beacon, Discovery, PeerInfo};
pub use logs::LogEntry;
pub use proto::{ClipboardText, DeviceInfo, Entry, Message, ModuleState, Peer, Root};
pub use server::{Event, ModuleSyncHandler, Server, ServerHandle};
pub use settings::Settings;
pub use trust::{SharedTrust, TrustStore, TrustedPeer};
