//! The part of the app palette the Services pages use. The values come from
//! `rf-app`'s theme through the host, so the pages look the same in every
//! material and theming mode.

use gpui::{Hsla, Window};

use crate::host;

#[derive(Clone, Copy)]
pub struct Palette {
    pub window_bg: Hsla,
    pub content_bg: Hsla,
    pub card_bg: Hsla,
    pub tile_bg: Hsla,
    pub border: Hsla,
    pub divider: Hsla,
    pub text: Hsla,
    pub text_secondary: Hsla,
    pub text_tertiary: Hsla,
    pub accent: Hsla,
    pub accent_text: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub selection: Hsla,
    pub danger: Hsla,
}

impl Palette {
    pub fn for_window(window: &Window) -> Self {
        host::host().palette_for_window(window)
    }
}

pub use rf_ui::tokens::radius::{MEDIUM as RADIUS, SMALL as RADIUS_SM};
