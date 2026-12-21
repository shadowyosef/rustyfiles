//! The share server: binds the port, runs the request loop and tracks stats.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::archive::ArchiveCache;
use crate::approvals::Approvals;
use crate::audit::AuditLog;
use crate::auth::Auth;
use crate::config::ShareConfig;
use crate::discovery::Advertisement;
use crate::files::RootEntry;
use crate::index::SearchSet;
use crate::links::ShareLinks;
use crate::router;
use crate::sessions::Sessions;
use crate::thumb::ThumbCache;
use crate::upload::Uploads;

/// Shared by every request thread of one running server.
pub struct AppState {
    pub config: ShareConfig,
    pub roots: Vec<RootEntry>,
    pub auth: Auth,
    pub sessions: Sessions,
    pub search: SearchSet,
    pub archives: ArchiveCache,
    pub thumbs: ThumbCache,
    pub uploads: Uploads,
    pub links: ShareLinks,
    pub audit: AuditLog,
    pub approvals: Approvals,
    pub started_at: DateTime<Utc>,
    pub requests: AtomicU64,
    pub active: AtomicU64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServerStatus {
    pub running: bool,
    pub url: String,
    pub port: u16,
    pub roots: Vec<String>,
    pub sessions: usize,
    pub requests: u64,
    pub started_at: String,
    pub expires_at: Option<String>,
    pub open: bool,
    pub uploads: usize,
}

/// Keeps one server alive; dropping it stops the server.
pub struct ServerHandle {
    http: Arc<tiny_http::Server>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    pub state: Arc<AppState>,
    addr: SocketAddr,
    _advertisement: Option<Advertisement>,
}

impl ServerHandle {
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// LAN URL, preferring the real interface over 0.0.0.0.
    pub fn url(&self) -> String {
        let host = match self.addr.ip() {
            IpAddr::V4(v4) if v4.is_unspecified() => {
                lan_ip().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
            }
            ip => ip,
        };
        let scheme = if self.state.config.https { "https" } else { "http" };
        match host {
            IpAddr::V6(v6) => format!("{scheme}://[{}]:{}/", v6, self.port()),
            IpAddr::V4(v4) => format!("{scheme}://{}:{}/", v4, self.port()),
        }
    }

    pub fn is_running(&self) -> bool {
        !self.stop.load(Ordering::Relaxed)
            && self
                .thread
                .as_ref()
                .map(|thread| !thread.is_finished())
                .unwrap_or(false)
    }

    pub fn status(&self) -> ServerStatus {
        let state = &self.state;
        ServerStatus {
            running: self.is_running(),
            url: self.url(),
            port: self.port(),
            roots: state.roots.iter().map(|root| root.label.clone()).collect(),
            sessions: state.sessions.count(),
            requests: state.requests.load(Ordering::Relaxed),
            started_at: state.started_at.to_rfc3339(),
            expires_at: state.config.expires_at.map(|at| at.to_rfc3339()),
            open: state.config.access.is_open(),
            uploads: state.uploads.active(),
        }
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.http.unblock();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct Server;

impl Server {
    /// Binds and starts serving on a background thread.
    pub fn start(config: ShareConfig) -> io::Result<ServerHandle> {
        let roots = RootEntry::prepare(&config.roots, &config.remotes);
        if roots.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no shareable root folder",
            ));
        }
        let address = format!("{}:{}", config.bind, config.port);
        let http = if config.https {
            let mut names = Vec::new();
            if let Some(ip) = lan_ip() {
                names.push(ip.to_string());
            }
            let tls = crate::tls::ensure(&config.cache_dir.join("tls"), &names)
                .map_err(io::Error::other)?;
            tiny_http::Server::https(
                &address,
                tiny_http::SslConfig {
                    certificate: tls.cert_pem,
                    private_key: tls.key_pem,
                },
            )
        } else {
            tiny_http::Server::http(&address)
        }
        .map_err(|error| io::Error::other(error.to_string()))?;
        let addr = http
            .server_addr()
            .to_ip()
            .ok_or_else(|| io::Error::other("not a TCP listener"))?;

        let cache = config.cache_dir.clone();
        let tools = crate::tools::Tools::detect(config.ffmpeg_path.as_deref());
        let search = crate::index::SearchStore::open(&cache.join("search.sqlite"))
            .ok()
            .map(Arc::new);
        let state = Arc::new(AppState {
            auth: Auth::new(config.access.clone()),
            sessions: Sessions::new(config.idle_timeout),
            search: SearchSet::with_store(search),
            archives: ArchiveCache::new(),
            thumbs: ThumbCache::new(cache.clone(), tools.ffmpeg.clone()),
            uploads: Uploads::new(cache.join("uploads")),
            links: ShareLinks::new(),
            audit: AuditLog::new(),
            approvals: Approvals::open(&cache.join("trusted.json")),
            roots,
            started_at: Utc::now(),
            requests: AtomicU64::new(0),
            active: AtomicU64::new(0),
            config,
        });

        let http = Arc::new(http);
        let stop = Arc::new(AtomicBool::new(false));
        let advertisement = crate::discovery::advertise(
            addr.port(),
            &state.config.device_name,
            lan_ip().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        );

        if let Some(expires) = state.config.expires_at {
            let http = http.clone();
            let stop = stop.clone();
            std::thread::spawn(move || {
                let wait = (expires - Utc::now()).num_milliseconds().max(0) as u64;
                std::thread::sleep(std::time::Duration::from_millis(wait));
                stop.store(true, Ordering::Relaxed);
                http.unblock();
            });
        }

        let thread_http = http.clone();
        let thread_stop = stop.clone();
        let thread_state = state.clone();
        let thread = std::thread::Builder::new()
            .name("share-server".into())
            .spawn(move || {
                for request in thread_http.incoming_requests() {
                    if thread_stop.load(Ordering::Relaxed) {
                        break;
                    }
                    if thread_state.active.load(Ordering::Relaxed) >= 64 {
                        let _ = request.respond(tiny_http::Response::empty(503));
                        continue;
                    }
                    thread_state.active.fetch_add(1, Ordering::Relaxed);
                    let state = thread_state.clone();
                    std::thread::spawn(move || {
                        router::handle(state.clone(), request);
                        state.active.fetch_sub(1, Ordering::Relaxed);
                    });
                }
            })?;

        Ok(ServerHandle {
            http,
            stop,
            thread: Some(thread),
            state,
            addr,
            _advertisement: advertisement,
        })
    }
}

/// Best-effort primary LAN address (no packet is sent).
pub fn lan_ip() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    socket.local_addr().ok().map(|addr| addr.ip())
}
