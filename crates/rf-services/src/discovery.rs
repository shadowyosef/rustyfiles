//! Finding the other devices running Web Share on the same network: this
//! server advertises itself over mDNS / DNS-SD as
//! `<id>._rustyfiles-webshare._tcp.local.` and browses for the others. No
//! account, no cloud: what is seen is what the network answers.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard};

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};

/// The service type of Web Share (the same on every device).
pub const SERVICE_TYPE: &str = "_rustyfiles-webshare._tcp.local.";

/// One device seen on the network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// Stable name of the device (the mDNS instance name).
    pub id: String,
    /// What it calls itself.
    pub name: String,
    pub addrs: Vec<IpAddr>,
    pub port: u16,
    /// It asks for a user name and password.
    pub auth: bool,
    pub read_only: bool,
}

impl Device {
    /// `http://<ip>:<port>`, or None when it has no address.
    pub fn http_base(&self) -> Option<String> {
        let addr = self
            .addrs
            .iter()
            .find(|a| matches!(a, IpAddr::V4(v) if !v.is_loopback()))
            .or_else(|| self.addrs.iter().find(|a| !a.is_loopback()))
            .or(self.addrs.first())?;
        let addr = match addr {
            IpAddr::V6(v) => format!("[{v}]"),
            a => a.to_string(),
        };
        Some(format!("http://{addr}:{}", self.port))
    }
}

/// A local IPv4 address of this machine, as a peer on the LAN reaches it
/// (the UDP connect sends nothing; it only asks Windows which interface).
pub fn lan_ip() -> Option<IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("8.8.8.8:80").ok()?;
    s.local_addr().ok().map(|a| a.ip())
}

pub struct Discovery {
    daemon: ServiceDaemon,
    registered: Mutex<Option<String>>,
    /// Shared with the listener thread: it is the map that fills up.
    devices: std::sync::Arc<Mutex<HashMap<String, Device>>>,
}

impl Discovery {
    /// Starts browsing; the devices found are kept in a map that
    /// [`devices`](Self::devices) reads. The listener runs on its own thread.
    pub fn start() -> anyhow::Result<Self> {
        let daemon = ServiceDaemon::new()?;
        let rx = daemon.browse(SERVICE_TYPE)?;
        let devices: std::sync::Arc<Mutex<HashMap<String, Device>>> = Default::default();
        listen(rx, devices.clone())?;
        Ok(Self { daemon, registered: Mutex::new(None), devices })
    }

    /// The devices seen now, by name.
    pub fn devices(&self) -> Vec<Device> {
        let mut v: Vec<Device> = self.lock().values().cloned().collect();
        v.sort_by_key(|a| a.name.to_lowercase());
        v
    }

    /// Advertises this server (an earlier advertisement is replaced), or
    /// withdraws it with `false`.
    pub fn advertise(&self, id: &str, name: &str, port: u16, auth: bool, read_only: bool, on: bool) -> anyhow::Result<()> {
        let mut reg = self.registered.lock().unwrap_or_else(|e| e.into_inner());
        if !on {
            if let Some(full) = reg.take() {
                let _ = self.daemon.unregister(&full);
            }
            return Ok(());
        }
        let mut props = HashMap::new();
        props.insert("id".to_string(), id.to_string());
        props.insert("name".to_string(), name.to_string());
        props.insert("v".to_string(), "1".to_string());
        props.insert("auth".to_string(), if auth { "1" } else { "0" }.to_string());
        props.insert("ro".to_string(), if read_only { "1" } else { "0" }.to_string());
        let host = format!("{id}.local.");
        let info = ServiceInfo::new(SERVICE_TYPE, id, &host, "", port, props)?.enable_addr_auto();
        let full = info.get_fullname().to_string();
        self.daemon.register(info)?;
        *reg = Some(full);
        Ok(())
    }

    /// Asks the network again at once (a refresh button), instead of waiting
    /// for the daemon's next periodic query.
    pub fn browse_again(&self) -> anyhow::Result<()> {
        let _ = self.daemon.stop_browse(SERVICE_TYPE);
        let rx = self.daemon.browse(SERVICE_TYPE)?;
        listen(rx, self.devices.clone())?;
        Ok(())
    }

    pub fn shutdown(&self) {
        let _ = self.advertise("", "", 0, false, true, false);
        let _ = self.daemon.shutdown();
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Device>> {
        self.devices.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        let _ = self.daemon.shutdown();
    }
}

fn listen(rx: mdns_sd::Receiver<ServiceEvent>, devices: std::sync::Arc<Mutex<HashMap<String, Device>>>) -> anyhow::Result<()> {
    std::thread::Builder::new().name("rf-services-mdns".into()).spawn(move || {
        while let Ok(event) = rx.recv() {
            match event {
                ServiceEvent::ServiceResolved(info) => {
                    if let Some(d) = parse(&info) {
                        devices.lock().unwrap_or_else(|e| e.into_inner()).insert(d.id.clone(), d);
                    }
                }
                ServiceEvent::ServiceRemoved(_, fullname) => {
                    let id = fullname.split('.').next().unwrap_or_default().to_string();
                    devices.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
                }
                ServiceEvent::SearchStopped(_) => break,
                _ => {}
            }
        }
    })?;
    Ok(())
}

fn parse(info: &ServiceInfo) -> Option<Device> {
    let get = |k: &str| info.get_property_val_str(k).map(str::to_string);
    let id = get("id").unwrap_or_else(|| info.get_fullname().split('.').next().unwrap_or_default().to_string());
    if id.is_empty() {
        return None;
    }
    Some(Device {
        name: get("name").unwrap_or_else(|| id.clone()),
        auth: get("auth").is_some_and(|a| a == "1"),
        read_only: get("ro").is_none_or(|r| r == "1"),
        addrs: info.get_addresses().iter().copied().collect(),
        port: info.get_port(),
        id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_url_prefers_the_lan_ipv4() {
        let d = Device {
            id: "pc".into(),
            name: "PC".into(),
            addrs: vec!["127.0.0.1".parse().unwrap(), "192.168.1.5".parse().unwrap()],
            port: 47800,
            auth: true,
            read_only: true,
        };
        assert_eq!(d.http_base().as_deref(), Some("http://192.168.1.5:47800"));
    }

    #[test]
    fn no_address_no_url() {
        let d = Device { id: "x".into(), name: "x".into(), addrs: vec![], port: 1, auth: false, read_only: false };
        assert_eq!(d.http_base(), None);
    }
}
