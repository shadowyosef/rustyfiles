//! The few app-side things the Services pages and runtimes call: the window
//! palette, the prompt dialogs, the text-menu input, and refreshing the
//! sidebar places. `rf-app` installs one implementation at startup.

use std::sync::OnceLock;

use gpui::{App, Entity, SharedString, Window};
use rf_ui::input::{Input, InputState};

use crate::prompt::{Button, Check, Choice, MakeBody, SideButton};
use crate::theme::Palette;

pub trait Host: Send + Sync {
    fn palette_for_window(&self, window: &Window) -> Palette;
    fn text_menu_input(&self, state: &Entity<InputState>) -> Input;
    fn refresh_places_everywhere(&self, cx: &mut App);

    fn prompt_show(
        &self,
        title: SharedString,
        message: Option<String>,
        input: Option<(String, String)>,
        buttons: Vec<Button>,
        window: &mut Window,
        cx: &mut App,
    );
    fn prompt_show_with_checks(
        &self,
        title: SharedString,
        message: Option<String>,
        choices: Vec<Choice>,
        checks: Vec<Check>,
        buttons: Vec<Button>,
        side: Option<SideButton>,
        window: &mut Window,
        cx: &mut App,
    );
    fn prompt_show_form(
        &self,
        title: SharedString,
        message: Option<String>,
        body: MakeBody,
        buttons: Vec<Button>,
        window: &mut Window,
        cx: &mut App,
    );
    fn prompt_show_secret(
        &self,
        title: SharedString,
        message: Option<String>,
        placeholder: String,
        buttons: Vec<Button>,
        window: &mut Window,
        cx: &mut App,
    );
}

static HOST: OnceLock<&'static dyn Host> = OnceLock::new();

/// Registers the app-side implementation once, before any service window is
/// opened. Later calls are ignored (the first app process owns the process).
pub fn install(host: &'static dyn Host) {
    let _ = HOST.set(host);
}

pub fn host() -> &'static dyn Host {
    *HOST.get().expect("rf-services-app: the rf-app host was not installed")
}
