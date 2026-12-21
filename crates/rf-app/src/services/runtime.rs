//! The Web Share server and its mDNS discovery, kept in a GPUI global so they
//! live as long as the app and not as long as one page: leaving the Services
//! tab (or closing it) must not stop a running server.
//!
//! Everything here is in `rf-services`; this file only holds it for the UI and
//! loads/saves the settings.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use gpui_kit::*;
use rf_services::{Device, Discovery, RunningServer, ShareConfig, ShareError, ShareState, start_server};

/// The app's data folder for `services.toml` (same place as the settings).
pub fn data_dir() -> PathBuf {
    crate::settings::app_dir().unwrap_or_else(std::env::temp_dir)
}

/// This computer's name, as the page and the mDNS record show it.
pub fn device_name() -> String {
    std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_else(|_| "rustyfiles".to_string())
}

/// The mDNS instance name: the computer's name made safe, and the port, so two
/// servers on one machine (or two machines with one name) stay apart.
pub fn device_id(port: u16) -> String {
    let name: String = device_name().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' }).collect();
    format!("{}-{port}", name.trim_matches('-'))
}

#[derive(Default)]
struct Inner {
    config: Option<ShareConfig>,
    server: Option<RunningServer>,
    addr: Option<SocketAddr>,
    discovery: Option<Arc<Discovery>>,
    last_error: Option<String>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(server) = &mut self.server {
            server.stop();
        }
        if let Some(discovery) = &self.discovery {
            discovery.shutdown();
        }
    }
}

/// The global handle (cheap to clone: the state is shared).
#[derive(Clone, Default)]
pub struct ServicesRuntime(Arc<Mutex<Inner>>);

impl Global for ServicesRuntime {}

impl ServicesRuntime {
    /// The global, made when it is not there yet.
    pub fn ensure(cx: &mut App) -> Self {
        if cx.try_global::<Self>().is_none() {
            cx.set_global(Self::default());
        }
        cx.global::<Self>().clone()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The settings, read from disk once.
    pub fn config(&self) -> ShareConfig {
        if let Some(c) = self.lock().config.clone() {
            return c;
        }
        let c = ShareConfig::load(&data_dir());
        self.lock().config = Some(c.clone());
        c
    }

    /// Writes the settings to `services.toml` and keeps them in memory. A
    /// running server keeps what it started with (the page says so).
    pub fn save_config(&self, cfg: ShareConfig) -> std::io::Result<()> {
        cfg.save(&data_dir())?;
        self.lock().config = Some(cfg);
        Ok(())
    }

    pub fn is_running(&self) -> bool {
        self.lock().server.is_some()
    }

    pub fn addr(&self) -> Option<SocketAddr> {
        self.lock().addr
    }

    /// `http://<lan ip>:<port>` for the copy button and the page.
    pub fn shown_address(&self) -> Option<String> {
        let port = self.addr()?.port();
        let ip = rf_services::discovery::lan_ip().map(|i| i.to_string()).unwrap_or_else(|| "127.0.0.1".into());
        Some(format!("http://{ip}:{port}"))
    }

    /// The discovery daemon, started on first use (browsing while the server is
    /// off is fine: the devices list is there before one starts).
    fn discovery(&self) -> Result<Arc<Discovery>, ShareError> {
        if let Some(d) = self.lock().discovery.clone() {
            return Ok(d);
        }
        let d = Arc::new(Discovery::start().map_err(|e| ShareError::Other(format!("mDNS: {e}")))?);
        self.lock().discovery = Some(d.clone());
        Ok(d)
    }

    /// Starts the server (with its mDNS record) if it is not running.
    pub fn start(&self) -> Result<(), ShareError> {
        if self.is_running() {
            return Ok(());
        }
        let cfg = self.config();
        cfg.ready()?;
        let name = device_name();
        let id = device_id(cfg.shown_port());
        let state = ShareState::new(&cfg, name.clone(), id.clone())?;
        let server = start_server(state, cfg.port)?;
        let (addr, port) = (server.addr(), server.port());
        let discovery = self.discovery()?;
        if let Err(e) = discovery.advertise(&id, &name, port, true, cfg.read_only, true) {
            log::warn!("web share mDNS: {e}");
        }
        let mut inner = self.lock();
        inner.server = Some(server);
        inner.addr = Some(addr);
        inner.last_error = None;
        Ok(())
    }

    /// Stops the server and withdraws its record. May wait for running
    /// requests: the page calls it off the UI thread.
    pub fn stop(&self) {
        let (server, discovery) = {
            let mut inner = self.lock();
            (inner.server.take(), inner.discovery.clone())
        };
        if let Some(discovery) = discovery {
            let cfg = self.config();
            let port = self.addr().map(|a| a.port()).unwrap_or(cfg.shown_port());
            let _ = discovery.advertise(&device_id(cfg.shown_port()), &device_name(), port, true, cfg.read_only, false);
        }
        if let Some(mut server) = server {
            server.stop();
        }
        self.lock().addr = None;
    }

    /// The devices seen on the network (this one left out: the page shows its
    /// own server above).
    pub fn devices(&self) -> Vec<Device> {
        let own = device_id(self.config().shown_port());
        match self.discovery() {
            Ok(d) => d.devices().into_iter().filter(|d| d.id != own).collect(),
            Err(_) => Vec::new(),
        }
    }

    /// Asks the network again (the refresh button).
    pub fn refresh_devices(&self) {
        if let Ok(d) = self.discovery() {
            let _ = d.browse_again();
        }
    }
}
