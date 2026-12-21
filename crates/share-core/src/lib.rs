//! Web Share engine: a local HTTP server that lets other devices browse,
//! stream, preview and upload the files the user chose to share.
//!
//! Independent from the app core and the UI: the desktop app and the Android
//! shell both drive it through [`ShareConfig`].

pub mod api;
pub mod approvals;
pub mod archive;
pub mod archive_extract;
pub mod audit;
pub mod auth;
pub mod config;
pub mod discovery;
pub mod docs;
pub mod files;
pub mod http;
pub mod index;
pub mod links;
pub mod media;
pub mod mutate;
pub mod pipe;
pub mod remote;
pub mod router;
pub mod server;
pub mod sessions;
pub mod stream;
pub mod tar_download;
pub mod throttle;
pub mod thumb;
pub mod tls;
pub mod tools;
pub mod upload;
pub mod url;
pub mod web;
pub mod webdav;
pub mod zip_download;

pub use config::{AccessMode, Permissions, ShareConfig, ShareRoot};
pub use server::{Server, ServerHandle, ServerStatus};
