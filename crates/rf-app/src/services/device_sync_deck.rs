//! TwinDesk-style Deck command receiver for Device Sync.
//! Executes quick Windows shortcuts sent from the phone via
//! `ModuleSync("deck", action, {})` (`lock`, `vol_mute`, `vol_up`, `vol_down`, `screenshot`).

/// Handles an incoming `ModuleSync` command for the `"deck"` module.
pub fn handle_module_sync(kind: &str, _payload: serde_json::Value) {
    super::device_sync_activity::record("deck", "Deck action", kind);
    #[cfg(windows)]
    {
        let kind = kind.to_string();
        std::thread::spawn(move || {
            let _ = match kind.as_str() {
                "lock" => std::process::Command::new("rundll32.exe")
                    .args(["user32.dll,LockWorkStation"])
                    .spawn(),
                "vol_mute" => send_vk(0xAD),
                "vol_down" => send_vk(0xAE),
                "vol_up" => send_vk(0xAF),
                "screenshot" => std::process::Command::new("cmd")
                    .args(["/C", "start", "ms-screenclip:"])
                    .spawn(),
                _ => return,
            };
        });
    }
}

#[cfg(windows)]
fn send_vk(vk: u8) -> std::io::Result<std::process::Child> {
    let script = format!(
        "$ws = New-Object -ComObject WScript.Shell; $ws.SendKeys([char]{vk})"
    );
    std::process::Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
        .spawn()
}
