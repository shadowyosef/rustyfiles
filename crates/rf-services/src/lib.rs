//! Web Share: the local file server of the Services page, its discovery over
//! mDNS and the client that browses another device's server.
//!
//! The crate is headless (no GPUI): the page in `rf-app/src/services/` draws it.
//! Everything it shares is under one root folder, and every request is checked
//! against it (`fs::resolve`).

pub mod auth;
pub mod client;
pub mod config;
pub mod discovery;
pub mod error;
pub mod fs;
pub mod page;
pub mod routes;
pub mod server;

pub use config::{DEFAULT_PORT, ShareConfig, config_path};
pub use discovery::{Device, Discovery, SERVICE_TYPE};
pub use error::ShareError;
pub use server::{RunningServer, ShareState, start_server};
