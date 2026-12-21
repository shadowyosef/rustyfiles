//! Dev server for the web client.
//!
//! `cargo run -p share-core --example serve -- <folder> [port]`

use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let root = args.next().unwrap_or_else(|| ".".into());
    let port: u16 = args
        .next()
        .and_then(|value| value.parse().ok())
        .unwrap_or(8080);
    let password = args.next();
    let mut config = if root == "drives" {
        let drives = share_core::files::drives();
        let first = drives
            .first()
            .cloned()
            .unwrap_or_else(|| PathBuf::from("C:\\"));
        let mut config = share_core::ShareConfig::for_root(first);
        config.roots = drives.into_iter().map(share_core::ShareRoot::new).collect();
        config
    } else if root.contains(';') {
        // Several folders at once: "C:\a;D:\b".
        let roots = root.split(';').map(PathBuf::from).collect::<Vec<_>>();
        let mut config = share_core::ShareConfig::for_root(roots[0].clone());
        config.roots = roots.into_iter().map(share_core::ShareRoot::new).collect();
        config
    } else {
        share_core::ShareConfig::for_root(PathBuf::from(&root))
    };
    config.bind = "127.0.0.1".into();
    config.port = port;
    if std::env::var("SHARE_HTTPS").is_ok() {
        config.https = true;
    }
    if let Some(password) = &password {
        config.access = if password == "approval" {
            share_core::AccessMode::Approval
        } else {
            share_core::AccessMode::Password(password.clone())
        };
    }
    config.cache_dir = std::env::temp_dir().join("shadow-notch-share-dev");
    let handle = share_core::Server::start(config).expect("start share server");
    println!("Shadow Share: {}", handle.url());
    println!("Folder: {root}");
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}
