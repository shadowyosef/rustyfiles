//! One reading of the machine: CPU, memory, disks, network speed and (when a
//! sensor answers) temperature.

use std::time::Instant;

use sysinfo::{Components, Disks, System};

use crate::net;

/// The reading the page draws.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// Percent, 0..=100.
    pub cpu: f32,
    pub ram_used: u64,
    pub ram_total: u64,
    pub disk_used: u64,
    pub disk_total: u64,
    /// Bytes a second since the last reading.
    pub down_bps: f64,
    pub up_bps: f64,
    /// The bytes since the last reading (what a quota counts).
    pub down_delta: u64,
    pub up_delta: u64,
    /// The interfaces Windows lists now (for the settings).
    pub interfaces: Vec<String>,
    /// None where no sensor answers (Windows usually needs one, and admin).
    pub temperature: Option<f32>,
    /// None where Windows has no GPU counters.
    pub gpu: Option<f32>,
}

impl Snapshot {
    pub fn ram_percent(&self) -> f32 {
        percent(self.ram_used, self.ram_total)
    }

    pub fn disk_percent(&self) -> f32 {
        percent(self.disk_used, self.disk_total)
    }

    pub fn down_text(&self) -> String {
        rate(self.down_bps)
    }

    pub fn up_text(&self) -> String {
        rate(self.up_bps)
    }
}

/// Took: one reading at a time (the page asks for one every `Prefs::period`).
pub struct Monitor {
    sys: System,
    disks: Disks,
    /// Temperature sensors, where the system has any (Windows: often none without admin).
    components: Option<Components>,
    gpu: Option<crate::gpu::Gpu>,
    last: Option<(Instant, u64, u64)>,
}

impl Monitor {
    pub fn new() -> Option<Self> {
        let mut sys = System::new().ok()?;
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        let disks = Disks::new_with_refreshed_list().ok()?;
        let components = Components::new_with_refreshed_list().ok();
        let gpu = crate::gpu::Gpu::new();
        Some(Self { sys, disks, components, gpu, last: None })
    }

    /// The interfaces Windows has now (for the settings list).
    pub fn interfaces(&self) -> Vec<String> {
        net::counters().into_iter().map(|c| c.name).collect()
    }

    /// One reading; `chosen` is the interfaces to count (empty: all of them).
    pub fn sample(&mut self, chosen: &[String]) -> Snapshot {
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        self.disks.refresh(true);
        let (mut disk_used, mut disk_total) = (0u64, 0u64);
        for disk in &self.disks {
            disk_total = disk_total.saturating_add(disk.total_space());
            disk_used = disk_used.saturating_add(disk.total_space().saturating_sub(disk.available_space()));
        }
        let counters = net::counters();
        let interfaces: Vec<String> = counters.iter().map(|c| c.name.clone()).collect();
        let (down, up) = counters
            .iter()
            .filter(|c| chosen.is_empty() || chosen.iter().any(|name| name == &c.name))
            .fold((0u64, 0u64), |(d, u), c| (d.saturating_add(c.down), u.saturating_add(c.up)));
        let now = Instant::now();
        let (down_bps, up_bps, down_delta, up_delta) = match self.last {
            Some((then, last_down, last_up)) => {
                let secs = now.duration_since(then).as_secs_f64().max(0.001);
                let (down_delta, up_delta) = (down.saturating_sub(last_down), up.saturating_sub(last_up));
                (down_delta as f64 / secs, up_delta as f64 / secs, down_delta, up_delta)
            }
            None => (0., 0., 0, 0),
        };
        self.last = Some((now, down, up));
        let temperature = self.components.as_mut().and_then(|components| {
            components.refresh(true);
            components.iter().filter_map(|c| c.temperature()).reduce(f32::max)
        });
        let gpu = self.gpu.as_mut().and_then(|gpu| gpu.usage());
        Snapshot {
            cpu: self.sys.global_cpu_usage(),
            ram_used: self.sys.used_memory(),
            ram_total: self.sys.total_memory(),
            disk_used,
            disk_total,
            down_bps,
            up_bps,
            down_delta,
            up_delta,
            interfaces,
            temperature,
            gpu,
        }
    }
}

pub fn percent(used: u64, total: u64) -> f32 {
    if total == 0 { 0. } else { used as f32 / total as f32 * 100. }
}

/// Seconds since the machine started, 0 when the system does not say.
pub fn uptime_secs() -> u64 {
    System::uptime().unwrap_or(0)
}

/// Free and total bytes of all the disks, one reading (what Device Sync
/// announces to the other side). (0, 0) when the disks cannot be read.
pub fn storage() -> (u64, u64) {
    let Ok(disks) = Disks::new_with_refreshed_list() else { return (0, 0) };
    disks.iter().fold((0u64, 0u64), |(free, total), disk| {
        (free.saturating_add(disk.available_space()), total.saturating_add(disk.total_space()))
    })
}

/// Bytes a second as a short text ("820 KB/s").
pub fn rate(bytes_per_sec: f64) -> String {
    let v = bytes_per_sec.max(0.);
    if v < 1024. {
        format!("{v:.0} B/s")
    } else if v < 1024. * 1024. {
        format!("{:.0} KB/s", v / 1024.)
    } else if v < 1024. * 1024. * 1024. {
        format!("{:.1} MB/s", v / (1024. * 1024.))
    } else {
        format!("{:.2} GB/s", v / (1024. * 1024. * 1024.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentages_never_divide_by_zero() {
        assert_eq!(percent(0, 0), 0.);
        assert_eq!(percent(1, 4), 25.);
    }

    #[test]
    fn storage_never_reports_more_free_than_total() {
        let (free, total) = storage();
        assert!(free <= total);
    }

    #[test]
    fn rates_read_well() {
        assert_eq!(rate(0.), "0 B/s");
        assert_eq!(rate(2048.), "2 KB/s");
        assert_eq!(rate(1.5 * 1024. * 1024.), "1.5 MB/s");
        assert!(rate(3. * 1024. * 1024. * 1024.).ends_with("GB/s"));
    }
}
