//! Refreshes the app's sidebar places, reached through the host.

use gpui::App;

pub fn refresh_places_everywhere(cx: &mut App) {
    crate::host::host().refresh_places_everywhere(cx);
}
