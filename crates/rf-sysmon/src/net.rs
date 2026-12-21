//! Byte counters of the network interfaces (the difference between two
//! readings is the speed the page shows).

/// One interface's running totals.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IfCounters {
    pub name: String,
    pub down: u64,
    pub up: u64,
}

/// Every interface that is up, with its totals since Windows started.
#[cfg(windows)]
pub fn counters() -> Vec<IfCounters> {
    use windows::Win32::Foundation::NO_ERROR;
    use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;

    let mut out = Vec::new();
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    unsafe {
        if GetIfTable2(&mut table) != NO_ERROR || table.is_null() {
            return out;
        }
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        for row in rows {
            if row.OperStatus != IfOperStatusUp {
                continue;
            }
            let len = row.Alias.iter().position(|c| *c == 0).unwrap_or(row.Alias.len());
            out.push(IfCounters { name: String::from_utf16_lossy(&row.Alias[..len]), down: row.InOctets, up: row.OutOctets });
        }
        FreeMibTable(table as *const _);
    }
    out
}

/// Nothing on a platform without the counters.
#[cfg(not(windows))]
pub fn counters() -> Vec<IfCounters> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    #[test]
    fn counters_never_panic() {
        // (an empty list is a fine answer where the API is not there)
        let list = super::counters();
        for c in &list {
            assert!(!c.name.is_empty() || list.is_empty());
        }
    }
}
