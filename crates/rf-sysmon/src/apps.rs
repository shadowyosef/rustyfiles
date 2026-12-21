//! Which programs have network connections open, counted from Windows' own
//! TCP/UDP tables (no administrator needed).
//!
//! This is not traffic: how many bytes a program sends or receives needs ETW
//! with administrator rights (or a driver). The page says so.

use std::collections::HashMap;

/// One program with connections.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppConn {
    pub name: String,
    pub tcp: usize,
    pub udp: usize,
    pub pids: Vec<u32>,
}

impl AppConn {
    pub fn total(&self) -> usize {
        self.tcp + self.udp
    }
}

#[cfg(windows)]
mod win {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCPTABLE_OWNER_PID, MIB_UDPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
    };
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    use windows::core::PWSTR;

    const AF_INET: u32 = 2;

    /// The owning pid of every TCP row.
    pub fn tcp_pids() -> Vec<u32> {
        let mut size = 0u32;
        unsafe {
            let _ = GetExtendedTcpTable(None, &mut size, false, AF_INET, TCP_TABLE_OWNER_PID_ALL, 0);
            if size == 0 {
                return Vec::new();
            }
            let mut buf = vec![0u8; size as usize];
            if GetExtendedTcpTable(Some(buf.as_mut_ptr() as *mut _), &mut size, false, AF_INET, TCP_TABLE_OWNER_PID_ALL, 0) != 0 {
                return Vec::new();
            }
            let table = &*(buf.as_ptr() as *const MIB_TCPTABLE_OWNER_PID);
            std::slice::from_raw_parts(table.table.as_ptr(), table.dwNumEntries as usize)
                .iter()
                .map(|row| row.dwOwningPid)
                .collect()
        }
    }

    /// The owning pid of every UDP row.
    pub fn udp_pids() -> Vec<u32> {
        let mut size = 0u32;
        unsafe {
            let _ = GetExtendedUdpTable(None, &mut size, false, AF_INET, UDP_TABLE_OWNER_PID, 0);
            if size == 0 {
                return Vec::new();
            }
            let mut buf = vec![0u8; size as usize];
            if GetExtendedUdpTable(Some(buf.as_mut_ptr() as *mut _), &mut size, false, AF_INET, UDP_TABLE_OWNER_PID, 0) != 0 {
                return Vec::new();
            }
            let table = &*(buf.as_ptr() as *const MIB_UDPTABLE_OWNER_PID);
            std::slice::from_raw_parts(table.table.as_ptr(), table.dwNumEntries as usize)
                .iter()
                .map(|row| row.dwOwningPid)
                .collect()
        }
    }

    /// The file name of a process (`chrome.exe`), or empty when it is gone or
    /// not readable.
    pub fn exe_name(pid: u32) -> String {
        unsafe {
            let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let read = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
            let _ = CloseHandle(handle);
            if read.is_err() {
                return String::new();
            }
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            path.rsplit('\\').next().unwrap_or(&path).to_string()
        }
    }
}

/// The programs with open connections, busiest first.
#[cfg(windows)]
pub fn connections() -> Vec<AppConn> {
    use std::sync::Mutex;
    use std::sync::OnceLock;
    // One name lookup per pid is enough for a moment of the list.
    static NAMES: OnceLock<Mutex<std::collections::HashMap<u32, String>>> = OnceLock::new();
    let names = NAMES.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    let name_of = |pid: u32| -> String {
        if pid == 0 {
            return String::new();
        }
        {
            let cache = names.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(name) = cache.get(&pid) {
                return name.clone();
            }
        }
        let name = win::exe_name(pid);
        names.lock().unwrap_or_else(|e| e.into_inner()).insert(pid, name.clone());
        name
    };
    let mut map: HashMap<String, AppConn> = HashMap::new();
    for pid in win::tcp_pids() {
        let name = name_of(pid);
        let row = map.entry(name.clone()).or_insert_with(|| AppConn { name, ..Default::default() });
        row.tcp += 1;
        if !row.pids.contains(&pid) {
            row.pids.push(pid);
        }
    }
    for pid in win::udp_pids() {
        let name = name_of(pid);
        let row = map.entry(name.clone()).or_insert_with(|| AppConn { name, ..Default::default() });
        row.udp += 1;
        if !row.pids.contains(&pid) {
            row.pids.push(pid);
        }
    }
    let mut out: Vec<AppConn> = map.into_values().filter(|a| !a.name.is_empty()).collect();
    out.sort_by(|a, b| b.total().cmp(&a.total()).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

#[cfg(not(windows))]
pub fn connections() -> Vec<AppConn> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_table_reads_without_panicking() {
        // (the machine's own connections: however many, the rows are valid pids)
        let list = super::connections();
        for app in &list {
            assert!(!app.name.is_empty());
            assert!(app.total() > 0);
        }
    }
}
