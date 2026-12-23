//! Connecting to trusted devices as discovery finds them, with no user step.
//!
//! The app calls [`auto_connect`] from a timer with the devices it already has
//! open: every trusted device now on the network gets a connection that is
//! authenticated with this device's token. Trust is the permission - a device
//! that was never paired is ignored, however loudly it beacons.

use std::collections::HashSet;

use crate::client::Client;
use crate::discovery::Discovery;
use crate::proto::Peer;
use crate::trust::{self, SharedTrust, TrustedPeer};

/// What one attempt did. `Connected` carries the open, authenticated client;
/// `Failed` is worth a log line and a retry on the next tick.
pub enum Attempt {
    // The client is boxed: it is much larger than a failure, and a tick
    // usually has a handful of attempts at most.
    Connected {
        peer: TrustedPeer,
        client: Box<Client>,
    },
    Failed {
        peer: TrustedPeer,
        reason: String,
    },
}

impl Attempt {
    /// The device this attempt was for.
    pub fn device(&self) -> &str {
        match self {
            Self::Connected { peer, .. } | Self::Failed { peer, .. } => &peer.device,
        }
    }
}

/// Connects to every trusted device discovery sees and `connected` does not
/// already hold. Successful device ids are added to `connected`; a failed one
/// stays out so the next tick tries again. One attempt per new device.
///
/// It blocks while connecting, so a UI calls it from a timer thread.
pub fn auto_connect(
    discovery: &mut Discovery,
    trust: &SharedTrust,
    local: &Peer,
    connected: &mut HashSet<String>,
) -> Result<Vec<Attempt>, String> {
    // Our own token is what a trusted peer accepts from us.
    let own_token = trust::ensure_own_token(trust)?;
    let trusted = trust::entries(trust);
    let mut attempts = Vec::new();
    for info in discovery.peers() {
        if connected.contains(&info.device) {
            continue;
        }
        let Some(peer) = trusted
            .iter()
            .find(|peer| peer.device == info.device)
            .cloned()
        else {
            continue;
        };
        let result = Client::connect(info.socket_addr(), local.clone())
            .and_then(|mut client| match client.auth(&own_token) {
                Ok(()) => Ok(client),
                Err(reason) => Err(reason),
            });
        match result {
            Ok(client) => {
                connected.insert(info.device.clone());
                attempts.push(Attempt::Connected {
                    peer,
                    client: Box::new(client),
                });
            }
            Err(reason) => attempts.push(Attempt::Failed { peer, reason }),
        }
    }
    Ok(attempts)
}

/// Forgets a trusted device here and, when discovery can reach it, on the
/// other side too. The local entry goes even when the peer is away (the user
/// asked to forget it); the error then reports only the failed telling.
///
/// `local_device` is this device's id and `local` its `Hello`: the peer
/// removes exactly this device, nothing else.
pub fn unpair(
    discovery: &mut Discovery,
    trust: &SharedTrust,
    local_device: &str,
    local: &Peer,
    device: &str,
) -> Result<bool, String> {
    let mut told = Ok(());
    if let Some(info) = discovery.peer(device) {
        let own_token = trust::own_token(trust);
        let sent = Client::connect(info.socket_addr(), local.clone()).and_then(|mut client| {
            client.auth(&own_token)?;
            client.unpair(local_device)
        });
        if let Err(reason) = sent {
            told = Err(reason);
        }
    }
    let removed = trust::remove(trust, device)?.is_some();
    told.map(|()| removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::UdpSocket;
    use std::path::Path;
    use std::time::{Duration, Instant};

    use crate::discovery::Beacon;
    use crate::server::{Server, ServerHandle};
    use crate::settings::Settings;
    use crate::trust::TrustedPeer;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn start(device: &str, trust: SharedTrust) -> ServerHandle {
        Server::start_with_trust(
            Settings {
                port: 0,
                name: device.to_string(),
                device: device.to_string(),
                ..Settings::default()
            },
            trust,
            |_| {},
            |_| {},
            |_| {},
        )
        .unwrap()
    }

    fn entry(device: &str, token: &str) -> TrustedPeer {
        TrustedPeer {
            device: device.to_string(),
            name: device.to_string(),
            token: token.to_string(),
            fingerprint: String::new(),
        }
    }

    /// Two trust files that trust each other, with their own tokens.
    fn mutual_trust(
        dir_a: &Path,
        dir_b: &Path,
    ) -> (SharedTrust, SharedTrust, String, String) {
        let trust_a = trust::shared(dir_a);
        let trust_b = trust::shared(dir_b);
        let token_a = trust::ensure_own_token(&trust_a).unwrap();
        let token_b = trust::ensure_own_token(&trust_b).unwrap();
        trust::save(&trust_a, entry(B, &token_b)).unwrap();
        trust::save(&trust_b, entry(A, &token_a)).unwrap();
        (trust_a, trust_b, token_a, token_b)
    }

    fn announce(discovery: &Discovery, device: &str, port: u16) {
        let target = discovery.local_addr().unwrap();
        let socket = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
        Beacon::new(device, port, device)
            .send_to(&socket, target)
            .unwrap();
    }

    fn wait_for(discovery: &mut Discovery, device: &str) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while discovery.peer(device).is_none() {
            assert!(Instant::now() < deadline, "beacon of {device} not heard");
            discovery.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn connected_client(attempts: Vec<Attempt>) -> Client {
        assert_eq!(attempts.len(), 1);
        match attempts.into_iter().next().unwrap() {
            Attempt::Connected { client, .. } => *client,
            Attempt::Failed { reason, .. } => panic!("not connected: {reason}"),
        }
    }

    #[test]
    fn two_instances_on_loopback_connect_without_a_user_step() {
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let (trust_a, trust_b, token_a, token_b) = mutual_trust(dir_a.path(), dir_b.path());
        assert_ne!(token_a, token_b);
        let server_a = start(A, trust_a.clone());
        let server_b = start(B, trust_b.clone());

        // A sees B and opens an authenticated connection.
        let mut discovery_a = Discovery::bind_at(("127.0.0.1", 0)).unwrap();
        announce(&discovery_a, B, server_b.port());
        wait_for(&mut discovery_a, B);
        let mut connected_a = HashSet::new();
        let client = connected_client(
            auto_connect(&mut discovery_a, &trust_a, &Peer::local("a"), &mut connected_a).unwrap(),
        );
        let mut client = client;
        assert!(client.roots().is_ok(), "the client is authenticated");
        assert_eq!(connected_a.len(), 1);
        // A second tick has nothing new to open.
        assert!(
            auto_connect(&mut discovery_a, &trust_a, &Peer::local("a"), &mut connected_a)
                .unwrap()
                .is_empty()
        );

        // And the same the other way: both sides accept the other's token.
        let mut discovery_b = Discovery::bind_at(("127.0.0.1", 0)).unwrap();
        announce(&discovery_b, A, server_a.port());
        wait_for(&mut discovery_b, A);
        let mut connected_b = HashSet::new();
        let mut client = connected_client(
            auto_connect(&mut discovery_b, &trust_b, &Peer::local("b"), &mut connected_b).unwrap(),
        );
        assert!(client.roots().is_ok());
    }

    #[test]
    fn an_untrusted_or_absent_device_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let trust = trust::shared(dir.path());
        trust::ensure_own_token(&trust).unwrap();
        let server = start(A, trust.clone());
        let mut discovery = Discovery::bind_at(("127.0.0.1", 0)).unwrap();
        // Heard, but not trusted.
        announce(&discovery, B, server.port());
        wait_for(&mut discovery, B);
        let mut connected = HashSet::new();
        assert!(
            auto_connect(&mut discovery, &trust, &Peer::local("a"), &mut connected)
                .unwrap()
                .is_empty()
        );
        assert!(connected.is_empty());
    }

    #[test]
    fn unpair_forgets_on_both_sides_and_refuses_the_old_token() {
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let (trust_a, trust_b, token_a, token_b) = mutual_trust(dir_a.path(), dir_b.path());
        let server_a = start(A, trust_a.clone());
        let server_b = start(B, trust_b.clone());
        let mut discovery = Discovery::bind_at(("127.0.0.1", 0)).unwrap();
        announce(&discovery, B, server_b.port());
        wait_for(&mut discovery, B);

        assert!(
            unpair(&mut discovery, &trust_a, A, &Peer::local("a"), B).unwrap(),
            "an entry was removed"
        );
        assert!(trust::get(&trust_a, B).is_none());
        assert!(trust::get(&trust_b, A).is_none(), "the peer forgot us too");

        // The old tokens are refused on both sides: a new connection must
        // pair again.
        assert!(
            Client::connect(("127.0.0.1", server_b.port()), Peer::local("a"))
                .unwrap()
                .auth(&token_a)
                .is_err()
        );
        assert!(
            Client::connect(("127.0.0.1", server_a.port()), Peer::local("b"))
                .unwrap()
                .auth(&token_b)
                .is_err()
        );
    }
}
