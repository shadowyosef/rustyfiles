//! Services: the section of the sidebar with the app's own local services in
//! it. Web Share (`Location::Service("web-share")`) is Shadow Notch's
//! `share-core` engine (vendored in `crates/share-core`) with a GPUI page here.
//!
//! - `runtime`: the server and its preferences, in a process-wide static
//! - `view`: the page (`ServicesView`), shown by `FolderView`
//! - `header`, `share_page`: its parts
//! - `forms`: the settings dialog (in the app's prompt)
//! - `qr`: the QR code of the share address
//! - `widgets`: the small pieces it draws with
//!
//! Azkar (`Location::Service("azkar")`) is the `rf_azkar` engine with a page
//! here: `azkar_runtime` keeps its store, `azkar_page` draws it and
//! `azkar_forms` is its settings dialog.
//!
//! Sync (`Location::Service("sync")`) is the `rf_sync` engine with a page
//! here: `sync_runtime` keeps its jobs and runs them on a schedule,
//! `sync_page` draws them and `sync_wizard` is the Add / Edit wizard.
//!
//! Device Sync (`Location::Service("device-sync")`) is the `rf-device-sync`
//! engine with a page here: `device_sync_runtime` keeps the server, the paired
//! devices and the clipboard ring, `device_sync_lan` discovery, the trusted
//! devices, pairing and auto-connect, `device_sync_page` and
//! `device_sync_nearby` draw them and `device_sync_forms` is its settings
//! dialog.

pub mod azkar_edit;
pub mod azkar_forms;
pub mod azkar_island;
pub mod azkar_page;
pub mod azkar_runtime;
pub mod device_sync_actions;
pub mod device_sync_activity;
pub mod device_sync_apps;
pub mod device_sync_clipboard;
pub mod device_sync_control;
pub mod device_sync_deck;
pub mod device_sync_forms;
pub mod device_sync_info;
pub mod device_sync_lan;
pub mod device_sync_messages;
pub mod device_sync_nearby;
pub mod device_sync_notifications;
pub mod device_sync_page;
pub mod device_sync_peers;
pub mod device_sync_photos;
pub mod device_sync_mount;
pub mod device_sync_transfers;
pub mod device_sync_remote;
pub mod device_sync_runtime;
pub mod device_sync_screen;
pub mod device_sync_storage;
pub mod device_sync_storage_bar;
pub mod device_sync_storage_model;
pub mod device_sync_storage_ops;
pub mod device_sync_storage_xops;
pub mod device_sync_this;
pub mod docfetcher_page;
pub mod docfetcher_runtime;
pub mod firewall;
pub mod forms;
pub mod header;
pub mod mount;
pub mod qr;
pub mod remote_page;
pub mod runtime;
pub mod share_client;
pub mod share_page;
pub mod sync;
pub mod sync_forms;
pub mod sync_page;
pub mod sync_runtime;
pub mod sync_wizard;
pub mod system_forms;
pub mod system_page;
pub mod system_runtime;
pub mod system_tray;
pub mod system_widget;
pub mod view;
pub mod widgets;

pub use view::ServicesView;
