//! What paired devices said about themselves, kept per device id.

use std::collections::BTreeMap;
use std::sync::Mutex;

use crate::proto::DeviceInfo;

/// The info of every device that named itself on a connection this run: on a
/// mutual pairing (the ask carries the device id) or on a token auth (the
/// trusted entry names it). A device that reconnects refreshes its entry.
#[derive(Default)]
pub(crate) struct PeerRegistry {
    by_device: Mutex<BTreeMap<String, DeviceInfo>>,
}

impl PeerRegistry {
    /// Keeps the latest info a device sent; an empty id names nobody.
    pub(crate) fn remember(&self, device: &str, info: &DeviceInfo) {
        if device.is_empty() {
            return;
        }
        self.by_device
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(device.to_string(), info.clone());
    }

    /// One device's last info, if it connected this run.
    pub(crate) fn get(&self, device: &str) -> Option<DeviceInfo> {
        self.by_device
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(device)
            .cloned()
    }

    /// Every known device's info, ordered by device id.
    pub(crate) fn all(&self) -> Vec<(String, DeviceInfo)> {
        self.by_device
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .map(|(device, info)| (device.clone(), info.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_latest_info_per_device() {
        let registry = PeerRegistry::default();
        registry.remember("b", &DeviceInfo::basic("phone", "android"));
        registry.remember("a", &DeviceInfo::basic("laptop", "windows"));
        let mut newer = DeviceInfo::basic("phone 2", "android");
        newer.set_battery(90);
        registry.remember("b", &newer);

        assert_eq!(registry.get("b").unwrap().model, "phone 2");
        assert_eq!(registry.get("b").unwrap().battery, 90);
        assert!(registry.get("missing").is_none());
        let all = registry.all();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].0, "a", "ordered by device id");
        assert_eq!(all[1].0, "b");
        // An empty id names nobody.
        registry.remember("", &newer);
        assert_eq!(registry.all().len(), 2);
    }
}
