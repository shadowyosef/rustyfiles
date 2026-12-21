//! GPU use, from Windows' own performance counters (`\GPU Engine(*)\Utilization
//! Percentage`), summed over the engines. No administrator needed, and no
//! vendor library: the counters are what Task Manager reads.

#[cfg(windows)]
mod win {
    use windows::Win32::System::Performance::{
        PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
        PdhExpandWildCardPathW, PdhGetFormattedCounterValue, PdhOpenQueryW,
    };
    use windows::core::PCWSTR;

    /// The counters of one process-wide query, collected at every sample (the
    /// values belong to the interval since the last collect).
    pub struct Gpu {
        query: PDH_HQUERY,
        counters: Vec<PDH_HCOUNTER>,
    }

    // The query is a process-wide handle, used only behind the runtime's mutex.
    unsafe impl Send for Gpu {}

    impl Gpu {
        pub fn new() -> Option<Self> {
            unsafe {
                let mut query = PDH_HQUERY::default();
                if PdhOpenQueryW(None, 0, &mut query) != 0 {
                    return None;
                }
                let path: Vec<u16> = r"\GPU Engine(*)\Utilization Percentage\0".encode_utf16().collect();
                let mut size = 0u32;
                // (the first call says how long the list is: PDH_MORE_DATA)
                let _ = PdhExpandWildCardPathW(None, PCWSTR(path.as_ptr()), None, &mut size, 0);
                if size == 0 {
                    let _ = PdhCloseQuery(query);
                    return None;
                }
                let mut list = vec![0u16; size as usize];
                if PdhExpandWildCardPathW(None, PCWSTR(path.as_ptr()), Some(windows::core::PWSTR(list.as_mut_ptr())), &mut size, 0) != 0 {
                    let _ = PdhCloseQuery(query);
                    return None;
                }
                let mut counters = Vec::new();
                for name in list.split(|c| *c == 0).filter(|s| !s.is_empty()) {
                    let mut counter = PDH_HCOUNTER::default();
                    if PdhAddEnglishCounterW(query, PCWSTR(name.as_ptr()), 0, &mut counter) == 0 {
                        counters.push(counter);
                    }
                }
                if counters.is_empty() {
                    let _ = PdhCloseQuery(query);
                    return None;
                }
                // the first collect: the second one has an interval to measure
                let _ = PdhCollectQueryData(query);
                Some(Self { query, counters })
            }
        }

        /// The GPU use since the last call, percent (summed over the engines, kept to 100).
        pub fn usage(&mut self) -> Option<f32> {
            unsafe {
                if PdhCollectQueryData(self.query) != 0 {
                    return None;
                }
                let mut total = 0.0f64;
                for counter in &self.counters {
                    let mut value = PDH_FMT_COUNTERVALUE::default();
                    if PdhGetFormattedCounterValue(*counter, PDH_FMT_DOUBLE, None, &mut value) == 0 && value.CStatus == 0 {
                        total += value.Anonymous.doubleValue;
                    }
                }
                Some((total as f32).clamp(0., 100.))
            }
        }
    }

    impl Drop for Gpu {
        fn drop(&mut self) {
            unsafe {
                let _ = PdhCloseQuery(self.query);
            }
        }
    }
}

#[cfg(windows)]
pub use win::Gpu;

/// A platform without the counters: nothing to read.
#[cfg(not(windows))]
#[derive(Default)]
pub struct Gpu;

#[cfg(not(windows))]
impl Gpu {
    pub fn new() -> Option<Self> {
        None
    }

    pub fn usage(&mut self) -> Option<f32> {
        None
    }
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[test]
    fn the_gpu_counters_read_without_panicking() {
        // (on a machine without the counters this is None: the field is then hidden)
        if let Some(mut gpu) = super::Gpu::new() {
            let _ = gpu.usage();
        }
    }
}
