//! Device Sync's local-network side, kept beside the server runtime: the
//! devices discovery hears, pairing by a code both screens show, the trusted
//! devices, and the connections opened to them by themselves.
//!
//! Like `device_sync_runtime` this lives for the whole app run and never
//! waits on the interface thread: the page's poll only copies state, and
//! every blocking call (connecting, pairing, telling a device it is
//! forgotten) runs on the background executor.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use rf_device_sync::autoconnect::{self, Attempt};
use rf_device_sync::discovery::{Discovery, PeerInfo};
use rf_device_sync::trust::{self, SharedTrust, TrustedPeer};
use rf_device_sync::{Client, ClipboardText, DeviceInfo, Peer};

use crate::t;

/// How often the UDP socket is drained: beacons come every two seconds.
const POLL: Duration = Duration::from_secs(1);
/// How often trusted devices heard nearby are connected.
const AUTO_CONNECT: Duration = Duration::from_secs(5);
/// A code nobody answers gives up: a dialog put away without an answer must
/// not keep a background thread forever.
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(60);

/// A 6-digit code waiting for the user, from either side of a pairing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairingCode {
    /// The other device's id (what trust remembers it by).
    pub device: String,
    pub name: String,
    /// Empty until the pairing thread made the code.
    pub code: String,
    /// True when this device started the pairing (its dialog approves
    /// first); false when the other device asked.
    pub we_asked: bool,
    /// True when the ask came in while this device's pairing switch was off:
    /// approving it turns the switch on for the pairing.
    pub approval_off: bool,
}

struct Inner {
    trust: SharedTrust,
    nearby: Vec<PeerInfo>,
    /// A copy of the trust file for the page: read with `try_lock`, so a slow
    /// write on another thread never pauses a repaint.
    trusted: Vec<TrustedPeer>,
    /// Device ids with a connection kept open by auto-connect or pairing.
    connected: HashSet<String>,
    clients: HashMap<String, Client>,
    /// Device ids whose `Client` is temporarily checked out by `with_client`
    /// or `send_clipboard` so `is_connected` and `auto_connect` stay stable.
    in_flight: HashSet<String>,
    pairing: Option<PairingCode>,
    /// Where the pairing thread waits for the dialog's answer.
    answer: Option<mpsc::Sender<bool>>,
    auto_connecting: bool,
    last_poll: Instant,
    last_auto: Instant,
    error: Option<String>,
}

/// Shared by the page and the background calls; cheap to clone.
#[derive(Clone)]
pub struct DeviceSyncLan {
    inner: Arc<Mutex<Inner>>,
    /// Held while one background job discovers (auto-connect, unpair): the
    /// page's poll uses `try_lock`, so it never waits for a connection.
    discovery: Arc<Mutex<Option<Discovery>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The trust list without waiting: `None` while another thread writes it, so
/// the caller keeps what it has and reads again on the next tick.
fn trusted_now(trust: &SharedTrust) -> Option<Vec<TrustedPeer>> {
    match trust.try_lock() {
        Ok(store) => Some(store.entries()),
        Err(TryLockError::WouldBlock) | Err(TryLockError::Poisoned(_)) => None,
    }
}

impl DeviceSyncLan {
    /// Opens `device-sync-trusted.json` in `dir` once for the app run.
    pub fn new(dir: &Path) -> Self {
        let trust = trust::shared(dir);
        let trusted = trust::entries(&trust);
        Self {
            inner: Arc::new(Mutex::new(Inner {
                trust,
                nearby: Vec::new(),
                trusted,
                connected: HashSet::new(),
                clients: HashMap::new(),
                in_flight: HashSet::new(),
                pairing: None,
                answer: None,
                auto_connecting: false,
                // Now: the first poll waits its second, one is enough for a
                // beacon every two.
                last_poll: Instant::now(),
                last_auto: Instant::now(),
                error: None,
            })),
            discovery: Arc::new(Mutex::new(None)),
        }
    }

    /// The trusted-device store, shared with the running server so a pairing
    /// saved on one side is seen by the other.
    pub fn trust(&self) -> SharedTrust {
        lock(&self.inner).trust.clone()
    }

    /// Opens the UDP socket once for the app run. A port taken by another
    /// copy is an error for the page, not a reason to stop Device Sync.
    pub fn start_discovery(&self) -> Result<(), String> {
        let mut discovery = lock(&self.discovery);
        if discovery.is_some() {
            return Ok(());
        }
        *discovery = Some(Discovery::start()?);
        Ok(())
    }

    /// Drains the UDP socket once a second and refreshes the trusted list.
    /// Returns whether the page has something new to draw. `local_device` is
    /// left out: a broadcast comes back to its own listener. Never waits: a
    /// running auto-connect holds the discovery lock, and the next tick
    /// catches its beacons.
    pub fn tick(&self, local_device: &str) -> bool {
        let poll_due = lock(&self.inner).last_poll.elapsed() >= POLL;
        let mut changed = false;
        if poll_due
            && let Ok(mut guard) = self.discovery.try_lock()
            && let Some(discovery) = guard.as_mut()
        {
            discovery.poll();
            let nearby: Vec<PeerInfo> = discovery
                .peers()
                .into_iter()
                .filter(|info| info.device != local_device)
                .collect();
            let mut inner = lock(&self.inner);
            inner.last_poll = Instant::now();
            if inner.nearby != nearby {
                inner.nearby = nearby;
                changed = true;
            }
        }
        let mut inner = lock(&self.inner);
        let list = trusted_now(&inner.trust);
        if let Some(list) = list
            && inner.trusted != list
        {
            inner.trusted = list;
            changed = true;
        }
        changed
    }

    pub fn nearby(&self) -> Vec<PeerInfo> {
        lock(&self.inner).nearby.clone()
    }

    pub fn trusted(&self) -> Vec<TrustedPeer> {
        lock(&self.inner).trusted.clone()
    }

    /// The trusted devices with a connection kept open now.
    pub fn connected(&self) -> Vec<String> {
        let mut connected: Vec<String> = lock(&self.inner).connected.iter().cloned().collect();
        connected.sort();
        connected
    }

    /// Whether a connection to `device` is kept open (or temporarily in use).
    pub fn is_connected(&self, device: &str) -> bool {
        let inner = lock(&self.inner);
        inner.clients.contains_key(device) || inner.in_flight.contains(device)
    }

fn is_connection_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("10054")
        || lower.contains("10053")
        || lower.contains("broken pipe")
        || lower.contains("connection reset")
        || lower.contains("connection aborted")
        || lower.contains("unexpected eof")
        || lower.contains("eof")
        || lower.contains("not connected")
}

    /// Runs `work` on the kept-open connection to `device` with no lock held
    /// (the call may wait on the network for as long as the other device takes).
    pub fn with_client<T>(&self, device: &str, work: impl FnOnce(&mut Client) -> Result<T, String>) -> Result<T, String> {
        let mut client = {
            let mut inner = lock(&self.inner);
            let client = inner.clients.remove(device).ok_or_else(|| t!("Connect to the device first").to_string())?;
            inner.in_flight.insert(device.to_string());
            client
        };
        let result = work(&mut client);
        let drop_dead = matches!(&result, Err(e) if Self::is_connection_error(e));
        let mut inner = lock(&self.inner);
        inner.in_flight.remove(device);
        if drop_dead {
            inner.connected.remove(device);
        } else {
            inner.clients.insert(device.to_string(), client);
        }
        result
    }

    /// What the kept-open connection to `device` announced about it.
    pub fn peer_info(&self, device: &str) -> Option<DeviceInfo> {
        lock(&self.inner).clients.get(device).map(|client| client.peer_info().clone())
    }

    /// Sends clipboard text on the connection kept open to `device`; 1 when
    /// it took it. Blocking (it waits for the echo).
    pub fn send_clipboard_to(&self, device: &str, text: &str) -> usize {
        usize::from(self.with_client(device, |client| client.send_clipboard(text)).is_ok())
    }

    /// Sends clipboard text on every kept-open connection; how many took it.
    /// Blocking (each waits for its echo): run it off the interface thread.
    pub fn send_clipboard(&self, text: &str) -> usize {
        let clients: Vec<(String, Client)> = {
            let mut inner = lock(&self.inner);
            let taken = std::mem::take(&mut inner.clients);
            for id in taken.keys() {
                inner.in_flight.insert(id.clone());
            }
            taken.into_iter().collect()
        };
        let mut sent = 0;
        for (device, mut client) in clients {
            let result = client.send_clipboard(text);
            let drop_dead = matches!(&result, Err(e) if Self::is_connection_error(e));
            if result.is_ok() {
                sent += 1;
            }
            let mut inner = lock(&self.inner);
            inner.in_flight.remove(&device);
            if drop_dead {
                inner.connected.remove(&device);
            } else {
                inner.clients.insert(device, client);
            }
        }
        sent
    }

    /// The clipboard rings of the kept-open connections, for the page's history.
    pub fn clipboard_rings(&self) -> Vec<Vec<ClipboardText>> {
        lock(&self.inner).clients.values().map(Client::clipboard_history).collect()
    }

    /// Reads what the kept-open connections already received (a clipboard
    /// push arrives while this side is idle), without blocking.
    pub fn poll_clients(&self) {
        let mut inner = lock(&self.inner);
        for client in inner.clients.values_mut() {
            let _ = client.poll();
        }
    }

    /// The code waiting for Approve / Reject, if any.
    pub fn pairing(&self) -> Option<PairingCode> {
        lock(&self.inner).pairing.clone()
    }

    /// The dialog's answer for this device's pairing; false when none waits
    /// (already answered or given up).
    pub fn answer_pairing(&self, approve: bool) -> bool {
        let sender = lock(&self.inner).answer.take();
        let answered = sender.is_some_and(|sender| sender.send(approve).is_ok());
        log::info!("device sync: pairing answer approve={approve} delivered={answered}");
        answered
    }

    /// Pairs with a nearby device by the code both screens show, keeping the
    /// authenticated connection open. The dialog's answer comes from
    /// [`answer_pairing`](Self::answer_pairing); blocking, so the page runs
    /// it in the background.
    pub fn pair(&self, device: &str, local_device: &str, local: &Peer) -> Result<TrustedPeer, String> {
        let (addr, name) = {
            let inner = lock(&self.inner);
            let info = inner
                .nearby
                .iter()
                .find(|info| info.device == device)
                .ok_or_else(|| t!("The device is not nearby any more").to_string())?;
            (info.socket_addr(), info.name.clone())
        };
        let trust = self.trust();
        let (sender, answer) = mpsc::channel::<bool>();
        log::info!("device sync: pairing with nearby {device} at {addr}");
        {
            let mut inner = lock(&self.inner);
            inner.pairing = Some(PairingCode {
                device: device.to_string(),
                name,
                code: String::new(),
                we_asked: true,
                approval_off: false,
            });
            inner.answer = Some(sender);
        }
        let result = Client::connect(addr, local.clone()).and_then(|mut client| {
            let trusted = client.pair_mutual(local_device, &trust, |code| {
                log::info!("device sync: pairing code {code} made; waiting for the user");
                {
                    let mut inner = lock(&self.inner);
                    if let Some(pairing) = inner.pairing.as_mut() {
                        pairing.code = code.to_string();
                    }
                }
                // The page shows the code and answers; a dialog put away
                // without one gives up instead of waiting forever.
                let approved = answer.recv_timeout(APPROVAL_TIMEOUT).unwrap_or(false);
                log::info!("device sync: the user approved={approved}");
                approved
            })?;
            Ok((trusted, client))
        });
        let mut inner = lock(&self.inner);
        inner.pairing = None;
        inner.answer = None;
        match result {
            Ok((trusted, client)) => {
                log::info!("device sync: paired with {}", trusted.device);
                inner.clients.insert(trusted.device.clone(), client);
                inner.connected.insert(trusted.device.clone());
                let list = trusted_now(&inner.trust);
                if let Some(list) = list {
                    inner.trusted = list;
                }
                Ok(trusted)
            }
            Err(error) => {
                log::warn!("device sync: pairing with {device} failed: {error}");
                Err(error)
            }
        }
    }

    /// Whether the 5-second auto-connect tick is due, marking it: the page
    /// then runs [`auto_connect`](Self::auto_connect) in the background, one
    /// at a time.
    pub fn auto_connect_due(&self) -> bool {
        let mut inner = lock(&self.inner);
        if inner.auto_connecting || inner.last_auto.elapsed() < AUTO_CONNECT {
            return false;
        }
        inner.last_auto = Instant::now();
        inner.auto_connecting = true;
        true
    }

    /// Connects to every trusted device discovery hears and keeps the
    /// clients open (`auto_connect_due` must have said yes). Blocking.
    pub fn auto_connect(&self, local: &Peer) {
        let trust = self.trust();
        let mut connected: HashSet<String> = {
            let mut inner = lock(&self.inner);
            let live: HashSet<String> = inner
                .clients
                .keys()
                .chain(inner.in_flight.iter())
                .cloned()
                .collect();
            inner.connected.retain(|id| live.contains(id));
            inner.connected.clone()
        };
        let result = {
            let mut guard = lock(&self.discovery);
            match guard.as_mut() {
                Some(discovery) => {
                    autoconnect::auto_connect(discovery, &trust, local, &mut connected)
                }
                // No discovery this run: nothing to connect to.
                None => Ok(Vec::new()),
            }
        };
        let mut inner = lock(&self.inner);
        inner.auto_connecting = false;
        match result {
            Ok(attempts) => {
                for attempt in attempts {
                    match attempt {
                        Attempt::Connected { peer, client } => {
                            log::info!("device sync: auto-connected to {}", peer.device);
                            inner.connected.insert(peer.device.clone());
                            inner.clients.insert(peer.device, *client);
                        }
                        // Worth a log line, not a dialog: the next tick retries.
                        Attempt::Failed { peer, reason } => {
                            log::debug!("device sync: auto-connect to {} failed: {reason}", peer.device)
                        }
                    }
                }
            }
            Err(error) => inner.error = Some(error),
        }
    }

    /// Forgets a trusted device here and tells it, so it forgets us too when
    /// it is reachable. Blocking: the page runs it in the background.
    pub fn unpair(&self, device: &str, local_device: &str, local: &Peer) -> Result<bool, String> {
        let trust = self.trust();
        let removed = {
            let mut guard = lock(&self.discovery);
            match guard.as_mut() {
                Some(discovery) => {
                    autoconnect::unpair(discovery, &trust, local_device, local, device)
                }
                // No discovery this run: the local entry still goes.
                None => trust::remove(&trust, device).map(|entry| entry.is_some()),
            }
        };
        self.forget_local(device);
        removed
    }

    /// Drops what this run kept for a device (its open client, its place in
    /// the connected set) and re-reads the trust list.
    pub fn forget_local(&self, device: &str) {
        let mut inner = lock(&self.inner);
        inner.clients.remove(device);
        inner.connected.remove(device);
        let list = trusted_now(&inner.trust);
        if let Some(list) = list {
            inner.trusted = list;
        }
    }

    /// Re-reads the trust file (the server thread saved or removed an entry).
    pub fn refresh_trusted(&self) {
        let mut inner = lock(&self.inner);
        let list = trusted_now(&inner.trust);
        if let Some(list) = list {
            inner.trusted = list;
        }
    }

    /// The last error of a background call, taken once.
    pub fn take_error(&self) -> Option<String> {
        lock(&self.inner).error.take()
    }

    fn set_error(&self, error: String) {
        lock(&self.inner).error = Some(error);
    }

    /// Kept for the runtime to report a discovery failure on the page.
    pub fn report(&self, error: String) {
        self.set_error(error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("rf-ds-lan-{tag}-{}", std::process::id()))
    }

    fn lan(tag: &str) -> DeviceSyncLan {
        let dir = temp_dir(tag);
        let _ = std::fs::remove_dir_all(&dir);
        DeviceSyncLan::new(&dir)
    }

    #[test]
    fn a_pairing_answer_reaches_the_waiting_side_once() {
        let lan = lan("answer");
        let (sender, receiver) = mpsc::channel::<bool>();
        {
            let mut inner = lock(&lan.inner);
            inner.pairing = Some(PairingCode {
                device: "aaa".into(),
                name: "phone".into(),
                code: "123456".into(),
                we_asked: true,
                approval_off: false,
            });
            inner.answer = Some(sender);
        }
        assert_eq!(lan.pairing().unwrap().code, "123456");
        assert!(lan.answer_pairing(true));
        assert_eq!(receiver.recv().unwrap(), true);
        assert!(!lan.answer_pairing(false), "there is nothing left to answer");
    }

    #[test]
    fn a_trust_write_in_progress_does_not_block_the_reader() {
        let lan = lan("trust");
        let trust = lan.trust();
        let held = trust.lock().unwrap();
        assert!(trusted_now(&trust).is_none(), "the writer holds it: keep the old list");
        drop(held);
        assert!(trusted_now(&trust).is_some());
    }

    #[test]
    fn auto_connect_is_due_one_tick_at_a_time() {
        let lan = lan("auto");
        {
            // As if the page had been open for a while.
            let mut inner = lock(&lan.inner);
            inner.last_auto = Instant::now() - AUTO_CONNECT;
        }
        assert!(lan.auto_connect_due());
        assert!(!lan.auto_connect_due(), "one run at a time, and five seconds apart");
        // Finishing the run (no discovery: it ends at once) lets the next
        // one wait for its five seconds.
        lan.auto_connect(&Peer::local("test"));
        assert!(!lan.auto_connect_due());
    }

    #[test]
    fn nothing_is_drawn_before_discovery_starts() {
        let lan = lan("empty");
        assert!(!lan.tick(""));
        assert!(lan.nearby().is_empty());
        assert!(lan.trusted().is_empty());
        assert!(lan.connected().is_empty());
        assert!(lan.pairing().is_none());
    }
}
