//! The fork's Services feature as its own crate: Web Share, Device Sync,
//! System, Azkar, DocFetcher and Sync. The pages and runtimes live in
//! [`services`]; the small modules at the root are the host bridge they used
//! to reach through `crate::…` while they lived inside `rf-app`.

#[cfg(target_os = "linux")]
extern crate rf_linux as rf_win;

// The `t!` macro for the whole crate (it lives in rf-i18n), as in rf-app.
pub(crate) use rf_i18n::t;

pub mod host;
pub mod prompt;
pub mod theme;
pub mod rtl;
pub mod text_menu;
pub mod settings;
pub mod i18n;
pub mod installer;
pub mod glass;
pub mod look;
pub mod workspace;

pub mod services;
