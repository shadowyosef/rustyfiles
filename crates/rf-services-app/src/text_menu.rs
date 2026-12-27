//! The text-menu input of `rf-app`, reached through the host.

use gpui::Entity;
use rf_ui::input::{Input, InputState};

pub fn input(state: &Entity<InputState>) -> Input {
    crate::host::host().text_menu_input(state)
}
