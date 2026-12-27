//! Keeps the services' popups out of HyperGlass screen capture, as the app's
//! glass module does. No-op where glass is not built (non-Windows).

#[cfg(windows)]
pub fn keep_out_of_capture(hwnd: isize) {
    if hwnd != 0 {
        rf_win::glass::exclude_from_capture(hwnd, true);
    }
}

#[cfg(not(windows))]
pub fn keep_out_of_capture(_hwnd: isize) {}
