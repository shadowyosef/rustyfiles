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

pub mod forms;
pub mod header;
pub mod input;
pub mod link_channels;
pub mod link_page;
pub mod link_runtime;
pub mod mount;
pub mod qr;
pub mod remote_page;
pub mod runtime;
pub mod share_client;
pub mod share_page;
pub mod sync;
pub mod system_forms;
pub mod system_page;
pub mod system_runtime;
pub mod system_tray;
pub mod system_widget;
pub mod view;
pub mod widgets;

pub use view::ServicesView;
