//! The network permission Windows asks for when a program first listens: the
//! page can ask for it again (a "no" once leaves Block rules that win forever).
//!
//! The app is not an administrator: it writes a small PowerShell and runs it
//! elevated with ShellExecuteW's "runas", so Windows shows its own prompt and
//! the user decides there. The rules are for this exe (any port), on both the
//! private and the public network.

use std::path::{Path, PathBuf};

/// The PowerShell that gives `exe` inbound allow rules on both network kinds,
/// after removing the rules Windows already made for it (Block ones included).
pub fn script(exe: &Path) -> String {
    // (one PowerShell string: a quote in the path is doubled)
    let exe = exe.display().to_string().replace('\'', "''");
    format!(
        "$exe = '{exe}'\n\
         netsh advfirewall firewall delete rule name=all program=\"$exe\" | Out-Null\n\
         netsh advfirewall firewall add rule name=\"rustyfiles (private)\" dir=in action=allow program=\"$exe\" enable=yes profile=private\n\
         netsh advfirewall firewall add rule name=\"rustyfiles (public)\" dir=in action=allow program=\"$exe\" enable=yes profile=public\n"
    )
}

/// Where the script is written before it runs.
pub fn script_path() -> PathBuf {
    std::env::temp_dir().join("rustyfiles-allow-network.ps1")
}

/// Writes the script and runs it elevated (Windows asks the user once).
#[cfg(windows)]
pub fn request(exe: &Path) -> Result<(), String> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::PCWSTR;

    let path = script_path();
    std::fs::write(&path, script(exe)).map_err(|e| e.to_string())?;
    let wide = |s: String| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let verb = wide("runas".into());
    let file = wide("powershell".into());
    let params = wide(format!("-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File \"{}\"", path.display()));
    let result = unsafe { ShellExecuteW(None, PCWSTR(verb.as_ptr()), PCWSTR(file.as_ptr()), PCWSTR(params.as_ptr()), PCWSTR::null(), SW_SHOWNORMAL) };
    // (ShellExecuteW says "42 or less" in its handle for a failure; 5 is "cancelled at the prompt")
    if result.0 as isize <= 32 { Err("Windows did not run the permission request (was it cancelled?)".into()) } else { Ok(()) }
}

#[cfg(not(windows))]
pub fn request(_exe: &Path) -> Result<(), String> {
    Err("the firewall is a Windows feature".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_has_the_path_and_both_profiles() {
        let text = script(Path::new(r"D:\a b\rustyfiles.exe"));
        assert!(text.contains(r"$exe = 'D:\a b\rustyfiles.exe'"));
        assert!(text.contains("profile=private"));
        assert!(text.contains("profile=public"));
        assert!(text.contains("delete rule name=all"), "the Block rules must go too");
    }

    #[test]
    fn a_quote_in_the_path_is_escaped() {
        let text = script(Path::new(r"D:\o'brien\r.exe"));
        assert!(text.contains("o''brien"));
        assert!(!text.contains("o'brien"));
    }
}
