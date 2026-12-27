//! Window handle lookup, as the app's `look::window::hwnd_of` does.

pub mod window {
    use gpui::Window;

    pub fn hwnd_of(window: &Window) -> isize {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
            _ => 0,
        }
    }
}
