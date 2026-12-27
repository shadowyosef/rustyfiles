//! The host implementation `rf-services-app` calls for the few app-side
//! pieces it used to reach through `crate::…`: theme palette, prompt dialogs,
//! text-menu input and refreshing the sidebar places.

use gpui::{App, Entity, SharedString, Window};
use rf_services_app::host::Host;
use rf_services_app::prompt::{Button, Check, Choice, MakeBody, SideButton};
use rf_services_app::theme::Palette as ServicePalette;
use rf_ui::input::{Input, InputState};

pub(crate) struct AppHost;

static HOST: AppHost = AppHost;

/// Installs the host before the first Services window or dialog is opened.
pub(crate) fn install() {
    rf_services_app::host::install(&HOST);
}

/// Converts the app's palette into the subset `rf-services-app` draws with.
pub(crate) fn palette(p: &crate::theme::Palette) -> ServicePalette {
    ServicePalette {
        window_bg: p.window_bg,
        content_bg: p.content_bg,
        card_bg: p.card_bg,
        tile_bg: p.tile_bg,
        border: p.border,
        divider: p.divider,
        text: p.text,
        text_secondary: p.text_secondary,
        text_tertiary: p.text_tertiary,
        accent: p.accent,
        accent_text: p.accent_text,
        hover: p.hover,
        pressed: p.pressed,
        selection: p.selection,
        danger: p.danger,
    }
}

impl Host for AppHost {
    fn palette_for_window(&self, window: &Window) -> ServicePalette {
        palette(&crate::theme::Palette::for_window(window))
    }

    fn text_menu_input(&self, state: &Entity<InputState>) -> Input {
        crate::text_menu::input(state)
    }

    fn refresh_places_everywhere(&self, cx: &mut App) {
        crate::workspace::refresh_places_everywhere(cx);
    }

    fn prompt_show(
        &self,
        title: SharedString,
        message: Option<String>,
        input: Option<(String, String)>,
        buttons: Vec<Button>,
        window: &mut Window,
        cx: &mut App,
    ) {
        crate::prompt::show(title, message, input, buttons, window, cx);
    }

    #[allow(clippy::too_many_arguments)]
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
    ) {
        crate::prompt::show_with_checks(title, message, choices, checks, buttons, side, window, cx);
    }

    fn prompt_show_form(
        &self,
        title: SharedString,
        message: Option<String>,
        body: MakeBody,
        buttons: Vec<Button>,
        window: &mut Window,
        cx: &mut App,
    ) {
        crate::prompt::show_form(title, message, body, buttons, window, cx);
    }

    fn prompt_show_secret(
        &self,
        title: SharedString,
        message: Option<String>,
        placeholder: String,
        buttons: Vec<Button>,
        window: &mut Window,
        cx: &mut App,
    ) {
        crate::prompt::show_secret(title, message, placeholder, buttons, window, cx);
    }
}
