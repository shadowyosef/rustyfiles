//! Remote mouse and keyboard from a connected Link device, when the Link page
//! allows it (off by default: a connected device that can move the pointer can
//! do anything the user can).
//!
//! The event comes as `Message::Input`: `kind` is "move", "down", "up",
//! "right-down", "right-up", "wheel" or "key", with `x` / `y` as 0..1 of the
//! screen (ported from Shadow Notch's `apps/desktop/src/platform/windows.rs`).

/// Injects one remote event. Does nothing on a platform without it.
#[cfg(windows)]
pub fn inject(kind: &str, x: f32, y: f32, key: &str) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL,
        keybd_event, mouse_event,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN, SetCursorPos};
    let (width, height) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    match kind {
        "move" => unsafe {
            let _ = SetCursorPos((x.clamp(0., 1.) * width as f32) as i32, (y.clamp(0., 1.) * height as f32) as i32);
        },
        "down" => unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0) },
        "up" => unsafe { mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0) },
        "right-down" => unsafe { mouse_event(MOUSEEVENTF_RIGHTDOWN, 0, 0, 0, 0) },
        "right-up" => unsafe { mouse_event(MOUSEEVENTF_RIGHTUP, 0, 0, 0, 0) },
        "wheel" => unsafe { mouse_event(MOUSEEVENTF_WHEEL, 0, 0, y as i32, 0) },
        "key" => {
            let vk = key.bytes().next().unwrap_or(0).to_ascii_uppercase();
            unsafe {
                keybd_event(vk, 0, windows::Win32::UI::Input::KeyboardAndMouse::KEYBD_EVENT_FLAGS(0), 0);
                keybd_event(vk, 0, KEYEVENTF_KEYUP, 0);
            }
        }
        _ => {}
    }
}

#[cfg(not(windows))]
pub fn inject(_kind: &str, _x: f32, _y: f32, _key: &str) {}

#[cfg(test)]
mod tests {
    #[test]
    fn an_unknown_kind_is_ignored() {
        // (on a test machine the pointer is not moved: nothing is called for an unknown kind)
        super::inject("nonsense", 0.5, 0.5, "");
    }
}
