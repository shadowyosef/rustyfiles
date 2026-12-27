//! A Web Share server as a Windows drive: mapped over WebDAV (`net use`), so
//! every file operation of the app (and of Windows) works on it, and unmapped.
//!
//! A mapped WebDAV drive has two Windows limits worth saying in the page: the
//! WebClient service must run, and Basic auth over plain HTTP is off by
//! default (the registry value `BasicAuthLevel`), as is a file bigger than 50 MB
//! (`FileSizeLimitInBytes`). The commands that change them need an
//! administrator: the page shows them instead of running them.

use std::sync::{Mutex, MutexGuard, OnceLock};

/// What this app run mounted (if anything).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mounted {
    pub drive: Option<String>,
    pub url: Option<String>,
}

static MOUNTED: OnceLock<Mutex<Mounted>> = OnceLock::new();

fn state() -> MutexGuard<'static, Mounted> {
    MOUNTED.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

pub fn current() -> Mounted {
    state().clone()
}

/// The WebDAV address of a Web Share server (`http://ip:port/dav/`).
pub fn dav_url(url: &str) -> String {
    format!("{}/dav/", url.trim_end_matches('/'))
}

#[cfg(windows)]
mod win {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    /// No console window flashes for `net` and `sc`.
    const NO_WINDOW: u32 = 0x0800_0000;

    pub fn run(program: &str, args: &[&str]) -> Result<String, String> {
        let out = Command::new(program).args(args).creation_flags(NO_WINDOW).output().map_err(|e| format!("{program}: {e}"))?;
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        if out.status.success() { Ok(text.trim().to_string()) } else { Err(text.trim().to_string()) }
    }

    /// The WebClient service's state, read from `sc query`.
    pub fn webclient_running() -> bool {
        run("sc", &["query", "webclient"]).map(|t| t.to_ascii_uppercase().contains("RUNNING")).unwrap_or(false)
    }

    /// Windows' `BasicAuthLevel` (0: never, 1: only over SSL, 2: over HTTP too).
    pub fn basic_auth_level() -> Option<u32> {
        let key = windows_registry::LOCAL_MACHINE.open(r"SYSTEM\CurrentControlSet\Services\WebClient\Parameters").ok()?;
        key.get_u32("BasicAuthLevel").ok()
    }

    /// The largest file the drive takes (bytes), as Windows set it.
    pub fn size_limit() -> Option<u32> {
        let key = windows_registry::LOCAL_MACHINE.open(r"SYSTEM\CurrentControlSet\Services\WebClient\Parameters").ok()?;
        key.get_u32("FileSizeLimitInBytes").ok()
    }

    pub fn free_letter() -> Option<char> {
        // (the drives Windows shows now, whatever their state)
        let used: Vec<char> = share_core::files::drives()
            .iter()
            .filter_map(|p| p.to_string_lossy().chars().next().map(|c| c.to_ascii_uppercase()))
            .collect();
        ('D'..='Z').rev().find(|c| !used.contains(c))
    }
}

/// Maps `url` (the running server's address) as the next free drive letter.
/// `user` and `password` are the share's sign-in, when it has one.
#[cfg(windows)]
pub fn mount(url: &str, user: Option<&str>, password: Option<&str>) -> Result<String, String> {
    if url.starts_with("https://") {
        return Err("A mapped drive is plain HTTP (Windows WebDAV and the self-signed certificate do not go together). Open the HTTPS address in the browser, or turn HTTPS off for the drive.".into());
    }
    if let Some(m) = current().drive {
        return Err(format!("this app already mounted {m}: unmount it first"));
    }
    if !win::webclient_running() {
        return Err("Windows' WebClient service is not running.\nAs administrator:\n  sc config webclient start= auto\n  net start webclient".into());
    }
    if url.starts_with("http://") && win::basic_auth_level().is_some_and(|level| level < 2) {
        return Err("Windows sends a password over plain HTTP only when BasicAuthLevel is 2.\nAs administrator:\n  reg add HKLM\\SYSTEM\\CurrentControlSet\\Services\\WebClient\\Parameters /v BasicAuthLevel /t REG_DWORD /d 2 /f\n  net stop webclient & net start webclient".into());
    }
    let letter = win::free_letter().ok_or("no free drive letter")?;
    let dav = dav_url(url);
    let drive = format!("{letter}:");
    let mut args = vec!["use", drive.as_str(), dav.as_str(), "/persistent:no"];
    let login;
    if let (Some(user), Some(password)) = (user.filter(|u| !u.is_empty()), password) {
        login = format!("/user:{user}");
        args.push(&login);
        args.push(password);
    }
    let out = win::run("net", &args).map_err(|e| format!("net use {drive} {dav}:\n{e}"))?;
    log::info!("web share mounted: {drive} -> {dav}: {out}");
    *state() = Mounted { drive: Some(drive.clone()), url: Some(dav) };
    Ok(drive)
}

/// Removes the drive this app mounted.
#[cfg(windows)]
pub fn unmount() -> Result<(), String> {
    let Some(drive) = current().drive else { return Err("no drive is mounted by this app".into()) };
    win::run("net", &["use", &drive, "/delete", "/y"]).map_err(|e| format!("net use {drive} /delete:\n{e}"))?;
    *state() = Mounted::default();
    Ok(())
}

/// The commands for the file size limit, when Windows' default (50 MB) is small for what one shares.
pub fn size_limit_note() -> Option<String> {
    #[cfg(windows)]
    {
        let limit = win::size_limit().unwrap_or(50_000_000);
        (limit < u32::MAX).then(|| {
            format!(
                "WebDAV drives take files up to {} by default.\nAs administrator, for bigger ones:\n  reg add HKLM\\SYSTEM\\CurrentControlSet\\Services\\WebClient\\Parameters /v FileSizeLimitInBytes /t REG_DWORD /d 4294967295 /f\n  net stop webclient & net start webclient",
                rf_core::format::size(limit as u64)
            )
        })
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(not(windows))]
pub fn mount(_url: &str, _user: Option<&str>, _password: Option<&str>) -> Result<String, String> {
    Err("mapping a drive is a Windows feature".into())
}

#[cfg(not(windows))]
pub fn unmount() -> Result<(), String> {
    Err("mapping a drive is a Windows feature".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dav_address_has_one_slash() {
        assert_eq!(dav_url("http://1.2.3.4:8080/"), "http://1.2.3.4:8080/dav/");
        assert_eq!(dav_url("http://1.2.3.4:8080"), "http://1.2.3.4:8080/dav/");
    }
}
