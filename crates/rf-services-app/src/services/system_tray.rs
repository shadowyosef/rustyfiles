//! The System service in Windows' notification area: one tray icon whose
//! tooltip carries the live numbers (Windows has no text of its own there).
//!
//! It is started by the page's button and lives as long as the process (the
//! icon is removed when its message window is destroyed). No menu yet: the
//! numbers show on hover.

use std::sync::OnceLock;

/// The tooltip is Windows' own field: 128 UTF-16 units, a NUL at the end.
const TIP: usize = 127;
/// How often the tooltip is rewritten.
const EVERY_MS: u32 = 2000;

static STARTED: OnceLock<()> = OnceLock::new();

/// Starts the tray icon (the second call does nothing).
pub fn start() {
    if STARTED.set(()).is_err() {
        return;
    }
    #[cfg(windows)]
    std::thread::Builder::new().name("rf-system-tray".into()).spawn(win::run).ok();
}

/// The tooltip's text right now.
pub fn tip_text() -> String {
    let s = crate::services::system_runtime::runtime().snapshot();
    format!("CPU {:.0}% · RAM {:.0}% · ↓{} ↑{}", s.cpu, s.ram_percent(), s.down_text(), s.up_text())
}

#[cfg(windows)]
mod win {
    use std::sync::Mutex;

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, HWND_MESSAGE, IDI_APPLICATION, LoadIconW, MSG, PostQuitMessage,
        RegisterClassW, SetTimer, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_DESTROY, WM_TIMER, WNDCLASSW,
    };

    use super::{EVERY_MS, TIP};

    /// The icon's data. The tray thread and its window procedure are the only
    /// ones that touch it, but a static needs Send and the Windows handles in
    /// it are raw pointers, hence the promise.
    struct IconData(NOTIFYICONDATAW);
    unsafe impl Send for IconData {}

    static ICON: Mutex<Option<IconData>> = Mutex::new(None);

    /// Runs the tray's message loop (forever).
    pub fn run() {
        unsafe {
            let Ok(instance) = GetModuleHandleW(None) else { return };
            let class: Vec<u16> = "rustyfiles_system_tray\0".encode_utf16().collect();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: instance.into(),
                lpszClassName: windows::core::PCWSTR(class.as_ptr()),
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 {
                return;
            }
            let Ok(hwnd) = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                windows::core::PCWSTR(class.as_ptr()),
                windows::core::PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance.into()),
                None,
            ) else {
                return;
            };
            let mut data = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: 1,
                uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                uCallbackMessage: WM_APP + 1,
                hIcon: LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
                ..Default::default()
            };
            write_tip(&mut data, &super::tip_text());
            if !Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
                return;
            }
            *ICON.lock().unwrap_or_else(|e| e.into_inner()) = Some(IconData(data));
            let _ = SetTimer(Some(hwnd), 1, EVERY_MS, None);
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    fn write_tip(data: &mut NOTIFYICONDATAW, text: &str) {
        let mut units: Vec<u16> = text.encode_utf16().take(TIP).collect();
        let len = data.szTip.len();
        units.resize(len, 0);
        data.szTip.copy_from_slice(&units);
    }

    pub unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        unsafe {
            match msg {
                WM_TIMER => {
                    let mut guard = ICON.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(IconData(data)) = guard.as_mut() {
                        write_tip(data, &super::tip_text());
                        let _ = Shell_NotifyIconW(NIM_MODIFY, data);
                    }
                    LRESULT(0)
                }
                WM_DESTROY => {
                    if let Some(IconData(data)) = ICON.lock().unwrap_or_else(|e| e.into_inner()).take() {
                        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
                    }
                    PostQuitMessage(0);
                    LRESULT(0)
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_tip_is_short_enough() {
        // (the machine's numbers: just that it never panics and fits Windows' 127 units)
        let text = super::tip_text();
        assert!(text.encode_utf16().count() <= super::TIP);
    }
}
