//! LAN discovery over mDNS: every running share advertises itself as
//! `_shadowshare._tcp.local.` and clients browse for the same type.

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use serde::Serialize;

pub const SERVICE: &str = "_shadowshare._tcp.local.";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DiscoveredServer {
    pub name: String,
    pub host: String,
    pub port: u16,
}

impl DiscoveredServer {
    pub fn url(&self) -> String {
        format!("http://{}:{}/", self.host, self.port)
    }
}

/// Keeps a service registered while the server runs.
pub struct Advertisement {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Drop for Advertisement {
    fn drop(&mut self) {
        if let Ok(receiver) = self.daemon.unregister(&self.fullname) {
            let _ = receiver.recv_timeout(Duration::from_millis(250));
        }
        let _ = self.daemon.shutdown();
    }
}

/// Advertises a share on the LAN. Returns None when mDNS is unavailable.
pub fn advertise(port: u16, name: &str, ip: IpAddr) -> Option<Advertisement> {
    let daemon = ServiceDaemon::new().ok()?;
    let instance = sanitize(name);
    let host = format!("{instance}.local.");
    let info = ServiceInfo::new(SERVICE, &instance, &host, ip, port, None).ok()?;
    let fullname = info.get_fullname().to_string();
    daemon.register(info).ok()?;
    Some(Advertisement { daemon, fullname })
}

/// mDNS instance names cannot contain dots or control characters.
fn sanitize(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c == '.' || c.is_control() { '-' } else { c })
        .collect();
    if cleaned.trim().is_empty() {
        "Shadow Share".into()
    } else {
        cleaned
    }
}

/// Browses for shares for `timeout` and returns everything that answered.
pub fn discover(timeout: Duration) -> Vec<DiscoveredServer> {
    let Ok(daemon) = ServiceDaemon::new() else {
        return Vec::new();
    };
    let Ok(receiver) = daemon.browse(SERVICE) else {
        let _ = daemon.shutdown();
        return Vec::new();
    };
    let deadline = Instant::now() + timeout;
    let mut found: HashMap<String, DiscoveredServer> = HashMap::new();
    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match receiver.recv_timeout(remaining) {
            Ok(ServiceEvent::ServiceResolved(info)) => {
                let address = info
                    .get_addresses()
                    .iter()
                    .find(|ip| ip.is_ipv4())
                    .or_else(|| info.get_addresses().iter().next());
                if let Some(ip) = address {
                    let fullname = info.get_fullname().to_string();
                    let name = fullname
                        .split('.')
                        .next()
                        .unwrap_or(&fullname)
                        .to_string();
                    found.insert(
                        fullname,
                        DiscoveredServer {
                            name,
                            host: ip.to_string(),
                            port: info.get_port(),
                        },
                    );
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let _ = daemon.stop_browse(SERVICE);
    let _ = daemon.shutdown();
    let mut out = found.into_values().collect::<Vec<_>>();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, SocketAddr};

    #[test]
    fn sanitizes_instance_names() {
        assert_eq!(sanitize("Shadow.Notch"), "Shadow-Notch");
        assert_eq!(sanitize("  "), "Shadow Share");
        assert_eq!(sanitize("PC"), "PC");
    }

    #[test]
    fn builds_the_url() {
        let server = DiscoveredServer {
            name: "pc".into(),
            host: "192.168.1.5".into(),
            port: 8080,
        };
        assert_eq!(server.url(), "http://192.168.1.5:8080/");
    }

    #[test]
    #[ignore = "needs multicast on the local network"]
    fn advertises_and_discovers() {
        let handle = advertise(
            45454,
            "share-core-test",
            IpAddr::V4(Ipv4Addr::LOCALHOST),
        )
        .expect("advertise");
        std::thread::sleep(Duration::from_millis(400));
        let found = discover(Duration::from_secs(4));
        assert!(
            found.iter().any(|server| server.port == 45454),
            "{found:?}"
        );
        drop(handle);
        let _ = SocketAddr::from(([127, 0, 0, 1], 45454));
    }
}
