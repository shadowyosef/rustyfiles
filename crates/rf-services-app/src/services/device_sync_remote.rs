//! Remote Mouse / Keyboard command receiver for Device Sync.
//! Handles `ModuleSync("remote", kind, payload)` (`move`, `click`, `key`).

/// Handles an incoming `ModuleSync` command for the `"remote"` module.
pub fn handle_module_sync(kind: &str, payload: serde_json::Value) {
    #[cfg(windows)]
    {
        let kind = kind.to_string();
        std::thread::spawn(move || {
            let script = match kind.as_str() {
                "move" => {
                    let dx = payload["dx"].as_i64().unwrap_or(0);
                    let dy = payload["dy"].as_i64().unwrap_or(0);
                    format!(
                        "Add-Type -AssemblyName System.Windows.Forms; \
                         $p = [System.Windows.Forms.Cursor]::Position; \
                         [System.Windows.Forms.Cursor]::Position = New-Object System.Drawing.Point(($p.X + {dx}), ($p.Y + {dy}))"
                    )
                }
                "key" => {
                    let text = payload["text"].as_str().unwrap_or("");
                    if text.is_empty() {
                        return;
                    }
                    let escaped = text.replace('\'', "''");
                    format!("$ws = New-Object -ComObject WScript.Shell; $ws.SendKeys('{escaped}')")
                }
                _ => return,
            };
            let _ = std::process::Command::new("powershell")
                .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
                .spawn();
        });
    }
    #[cfg(not(windows))]
    let _ = (kind, payload);
}
