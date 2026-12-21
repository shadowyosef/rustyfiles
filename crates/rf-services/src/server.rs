//! Starting and stopping the Web Share HTTP server: axum on a tokio runtime
//! that lives on its own thread, so the UI thread never waits on a request.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::oneshot;

use crate::auth::AuthCache;
use crate::config::ShareConfig;
use crate::error::ShareError;
use crate::routes;

/// What every request reads: the shared folder, the sign-in it checks, and
/// what the page says about this server.
#[derive(Clone)]
pub struct ShareState {
    pub root: PathBuf,
    pub username: String,
    pub password_hash: String,
    pub read_only: bool,
    /// This device's name, as the page and the mDNS record show it.
    pub name: String,
    /// The mDNS instance name (stable, unique on the network).
    pub device_id: String,
    /// Right headers already checked (the Argon2 check is slow on purpose).
    pub auth: Arc<AuthCache>,
}

impl ShareState {
    /// Checks that the settings are complete (a folder, a user name, a password).
    pub fn new(config: &ShareConfig, name: impl Into<String>, device_id: impl Into<String>) -> Result<Self, ShareError> {
        config.ready()?;
        Ok(Self {
            root: config.root.clone().unwrap_or_default(),
            username: config.username.clone(),
            password_hash: config.password_hash.clone(),
            read_only: config.read_only,
            name: name.into(),
            device_id: device_id.into(),
            auth: Arc::new(AuthCache::default()),
        })
    }
}

/// A running server; dropping it stops it.
pub struct RunningServer {
    addr: SocketAddr,
    shutdown: Option<oneshot::Sender<()>>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl RunningServer {
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The port it really listens on (with port 0, the one the system picked).
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Stops it and waits for its thread (a graceful shutdown: a running
    /// download finishes or its connection closes).
    pub fn stop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Binds `port` (0: any free one) on every interface, and serves until the
/// returned handle is stopped. A port already taken is said as such.
pub fn start_server(state: ShareState, port: u16) -> Result<RunningServer, ShareError> {
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, port)).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AddrInUse {
            ShareError::PortInUse(port)
        } else {
            ShareError::Io(e.to_string())
        }
    })?;
    listener.set_nonblocking(true)?;
    let addr = listener.local_addr()?;
    let (tx, rx) = oneshot::channel::<()>();
    let app = routes::router(state);
    let join = std::thread::Builder::new()
        .name("rf-services-http".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() {
                Ok(rt) => rt,
                Err(e) => {
                    log::error!("web share runtime: {e}");
                    return;
                }
            };
            rt.block_on(async move {
                let Ok(listener) = tokio::net::TcpListener::from_std(listener) else { return };
                let served = axum::serve(listener, app)
                    .with_graceful_shutdown(async {
                        let _ = rx.await;
                    })
                    .await;
                if let Err(e) = served {
                    log::warn!("web share server: {e}");
                }
            });
        })
        .map_err(|e| ShareError::Io(e.to_string()))?;
    Ok(RunningServer { addr, shutdown: Some(tx), join: Some(join) })
}
