//! Finding Device Sync peers on the local network.
//!
//! Each device broadcasts a small JSON beacon on a fixed UDP port every two
//! seconds; a listener keeps the last beacon of each device and drops one it
//! has not heard from for a while. The beacon is neither secret nor an
//! authentication: it only says who is around and where to connect. Trust is
//! decided later, over TCP.
//!
//! Everything here is plain `std` UDP, so it works the same on Windows and
//! Android, and tests can run it on loopback.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// The UDP port every Device Sync device beacons on.
pub const PORT: u16 = 45801;

/// Marks a datagram as ours; anything else on the port is ignored.
pub const MAGIC: &str = "DSYNC1";

/// How often a beacon goes out.
pub const BEACON_INTERVAL: Duration = Duration::from_secs(2);

/// A peer not heard from for this long is gone: a few missed beacons.
pub const PEER_TTL: Duration = Duration::from_secs(10);

/// What one device announces. No address or token: the address is where the
/// datagram came from and trust comes later.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Beacon {
    pub magic: String,
    pub name: String,
    pub platform: String,
    /// The TCP port of its Device Sync server.
    pub port: u16,
    /// Its random device id (32 hex).
    pub device: String,
    /// The short fingerprint of that id, shown to the user.
    pub fingerprint: String,
}

impl Beacon {
    /// This device's announcement for a server on `port`.
    pub fn new(name: impl Into<String>, port: u16, device: &str) -> Self {
        Self {
            magic: MAGIC.to_string(),
            name: name.into(),
            platform: std::env::consts::OS.to_string(),
            port,
            device: device.to_string(),
            fingerprint: crate::identity::fingerprint(device),
        }
    }

    /// The datagram bytes.
    pub fn message(&self) -> Vec<u8> {
        // A struct of strings and numbers always serializes.
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// Reads a datagram, ignoring anything that is not one of our beacons
    /// (another program may use the port).
    pub fn parse(data: &[u8]) -> Option<Self> {
        let beacon: Self = serde_json::from_slice(data).ok()?;
        (beacon.magic == MAGIC && !beacon.device.is_empty()).then_some(beacon)
    }

    /// Sends one beacon to `target`.
    pub fn send_to(&self, socket: &UdpSocket, target: SocketAddr) -> std::io::Result<()> {
        socket.send_to(&self.message(), target).map(|_| ())
    }
}

/// One device heard by discovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerInfo {
    pub name: String,
    pub platform: String,
    /// The address the beacon came from.
    pub addr: IpAddr,
    /// The TCP port its server listens on.
    pub port: u16,
    pub device: String,
    pub fingerprint: String,
    pub last_seen: Instant,
}

impl PeerInfo {
    /// Where to open the TCP connection.
    pub fn socket_addr(&self) -> SocketAddr {
        SocketAddr::new(self.addr, self.port)
    }
}

/// The listening side: a UDP socket and what it heard recently.
pub struct Discovery {
    socket: UdpSocket,
    peers: HashMap<String, PeerInfo>,
    ttl: Duration,
}

impl Discovery {
    /// Listens on the standard beacon port, every interface.
    pub fn start() -> Result<Self, String> {
        Self::bind(PORT)
    }

    /// Listens on `port` (0 picks a free one, as the tests use).
    pub fn bind(port: u16) -> Result<Self, String> {
        Self::bind_at(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))
    }

    /// Listens on exactly `addr`: the loopback tests use this.
    pub fn bind_at(addr: impl ToSocketAddrs) -> Result<Self, String> {
        let socket = UdpSocket::bind(addr).map_err(|error| format!("cannot listen: {error}"))?;
        // `poll` drains what is waiting; it must never block the app's timer.
        socket
            .set_nonblocking(true)
            .map_err(|error| format!("cannot set non-blocking: {error}"))?;
        Ok(Self {
            socket,
            peers: HashMap::new(),
            ttl: PEER_TTL,
        })
    }

    /// How long a silent peer stays listed (the tests shrink it).
    pub fn with_ttl(mut self, ttl: Duration) -> Self {
        self.ttl = ttl;
        self
    }

    pub fn local_addr(&self) -> Result<SocketAddr, String> {
        self.socket
            .local_addr()
            .map_err(|error| error.to_string())
    }

    /// Reads every waiting datagram without blocking and keeps the newest
    /// beacon of each device. Returns how many beacons were accepted.
    pub fn poll(&mut self) -> usize {
        let mut buffer = [0u8; 2048];
        let mut heard = 0;
        loop {
            match self.socket.recv_from(&mut buffer) {
                Ok((len, from)) => {
                    if let Some(beacon) = Beacon::parse(&buffer[..len]) {
                        self.keep(beacon, from.ip());
                        heard += 1;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                // A transient error (an ICMP reset on Windows, say) ends this
                // drain; the next poll tries again instead of spinning here.
                Err(_) => break,
            }
        }
        heard
    }

    fn keep(&mut self, beacon: Beacon, addr: IpAddr) {
        // The same device seen from a new address (DHCP): the newest wins.
        self.peers.insert(
            beacon.device.clone(),
            PeerInfo {
                name: beacon.name,
                platform: beacon.platform,
                addr,
                port: beacon.port,
                device: beacon.device,
                fingerprint: beacon.fingerprint,
                last_seen: Instant::now(),
            },
        );
    }

    /// The live peers, oldest entries dropped, by name.
    pub fn peers(&mut self) -> Vec<PeerInfo> {
        self.expire();
        let mut peers: Vec<PeerInfo> = self.peers.values().cloned().collect();
        peers.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.device.cmp(&b.device))
        });
        peers
    }

    /// One live peer by device id.
    pub fn peer(&mut self, device: &str) -> Option<PeerInfo> {
        self.expire();
        self.peers.get(device).cloned()
    }

    fn expire(&mut self) {
        let now = Instant::now();
        self.peers
            .retain(|_, peer| now.duration_since(peer.last_seen) <= self.ttl);
    }
}

/// Broadcasts `beacon` to `target` every `interval` until `stop` is set.
///
/// The socket is made here (an ephemeral port); a network without broadcast
/// only means nobody finds us automatically, so send errors are ignored.
pub fn spawn_beacon(
    beacon: Beacon,
    target: SocketAddr,
    interval: Duration,
    stop: Arc<AtomicBool>,
) -> std::io::Result<JoinHandle<()>> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.set_broadcast(true)?;
    Ok(std::thread::spawn(move || {
        while !stop.load(Ordering::SeqCst) {
            let _ = beacon.send_to(&socket, target);
            // Sleep in short steps so a stop is seen quickly (a server's
            // Drop joins this thread).
            let until = Instant::now() + interval;
            while Instant::now() < until && !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }))
}

/// The address a beacon is broadcast to.
pub fn broadcast_addr() -> SocketAddr {
    SocketAddr::from((Ipv4Addr::BROADCAST, PORT))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEVICE: &str = "0123456789abcdef0123456789abcdef";

    fn sender() -> UdpSocket {
        UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap()
    }

    /// Waits for a datagram: loopback is fast, but not instant.
    fn poll_until_heard(discovery: &mut Discovery) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while discovery.poll() == 0 {
            assert!(Instant::now() < deadline, "no beacon heard");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_beacon_roundtrips_and_junk_is_ignored() {
        let beacon = Beacon::new("phone", 45800, DEVICE);
        let parsed = Beacon::parse(&beacon.message()).unwrap();
        assert_eq!(parsed, beacon);
        assert_eq!(parsed.fingerprint, crate::identity::fingerprint(DEVICE));
        assert!(Beacon::parse(b"not json").is_none());
        let mut other = beacon.clone();
        other.magic = "OTHER".into();
        assert!(Beacon::parse(&other.message()).is_none());
    }

    #[test]
    fn hears_a_peer_on_loopback() {
        let mut discovery = Discovery::bind_at((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = discovery.local_addr().unwrap();
        let socket = sender();
        Beacon::new("phone", 45800, DEVICE)
            .send_to(&socket, addr)
            .unwrap();
        poll_until_heard(&mut discovery);

        let peers = discovery.peers();
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].name, "phone");
        assert_eq!(peers[0].addr, IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert_eq!(peers[0].port, 45800);
        assert_eq!(peers[0].device, DEVICE);
        assert_eq!(peers[0].fingerprint, crate::identity::fingerprint(DEVICE));
        assert_eq!(
            peers[0].socket_addr(),
            SocketAddr::from((Ipv4Addr::LOCALHOST, 45800))
        );
        assert!(discovery.peer(DEVICE).is_some());
        assert!(discovery.peer("nope").is_none());
    }

    #[test]
    fn junk_datagrams_are_not_peers() {
        let mut discovery = Discovery::bind_at((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = discovery.local_addr().unwrap();
        sender().send_to(b"hello there", addr).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(discovery.poll(), 0);
        assert!(discovery.peers().is_empty());
    }

    #[test]
    fn a_newer_beacon_of_the_same_device_wins() {
        let mut discovery = Discovery::bind_at((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = discovery.local_addr().unwrap();
        let socket = sender();
        Beacon::new("phone", 45800, DEVICE)
            .send_to(&socket, addr)
            .unwrap();
        poll_until_heard(&mut discovery);
        Beacon::new("phone renamed", 45900, DEVICE)
            .send_to(&socket, addr)
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while discovery.peers()[0].port != 45900 {
            assert!(Instant::now() < deadline);
            discovery.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        let peers = discovery.peers();
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].name, "phone renamed");
    }

    #[test]
    fn a_silent_peer_expires() {
        let mut discovery = Discovery::bind_at((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .with_ttl(Duration::from_millis(30));
        let addr = discovery.local_addr().unwrap();
        Beacon::new("phone", 45800, DEVICE)
            .send_to(&sender(), addr)
            .unwrap();
        poll_until_heard(&mut discovery);
        assert_eq!(discovery.peers().len(), 1);
        std::thread::sleep(Duration::from_millis(60));
        assert!(discovery.peers().is_empty());
    }

    #[test]
    fn the_beacon_thread_announces_until_stopped() {
        let mut discovery = Discovery::bind_at((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = discovery.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let thread = spawn_beacon(
            Beacon::new("phone", 45800, DEVICE),
            addr,
            Duration::from_millis(20),
            Arc::clone(&stop),
        )
        .unwrap();
        poll_until_heard(&mut discovery);
        stop.store(true, Ordering::SeqCst);
        thread.join().unwrap();
        assert!(discovery.peer(DEVICE).is_some());
    }
}
