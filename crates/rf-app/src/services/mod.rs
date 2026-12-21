//! Services: the section of the sidebar with the app's own local services in
//! it, and Web Share (`Location::Service("web-share")`), a small file server for
//! the other devices on the network.
//!
//! The network side is its own crate (`rf-services`); this one draws it:
//! - `runtime`: the server and discovery in a global, so they outlive the page
//! - `view`: the page (`ServicesView`), shown by `FolderView`
//! - `header`, `devices`, `remote`: its parts
//! - `forms`: the settings and sign-in dialogs (in the app's prompt)

pub mod devices;
pub mod forms;
pub mod header;
pub mod remote;
pub mod runtime;
pub mod view;
pub mod widgets;

pub use view::ServicesView;
