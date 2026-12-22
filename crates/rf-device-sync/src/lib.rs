//! Device Sync: two devices on a local network pair with a PIN and then
//! exchange files and clipboard text, each one both server and client.
//!
//! This is the shared core that runs inside rustyfiles (Windows) and Shadow
//! Notch (Android): pure Rust, std networking with threads, serde on the wire.
//! It never touches the OS clipboard and draws nothing - the apps do that.
//!
//! - [`proto`]: the wire messages, one JSON line each over TCP.
//! - [`settings`]: what is shared and which channels are allowed.
//! - [`server`]: the listening side ([`Server`], [`ServerHandle`]).
//! - [`client`]: the connecting side ([`Client`]).

pub mod client;
pub mod proto;
pub mod server;
pub mod settings;

mod auth;
mod files;
mod history;
mod modules;
mod paths;
mod session;

pub use client::Client;
pub use proto::{ClipboardText, Entry, Message, ModuleState, Peer, Root};
pub use server::{Event, ModuleSyncHandler, Server, ServerHandle};
pub use settings::Settings;
