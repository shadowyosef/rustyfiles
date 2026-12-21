//! The relay daemon: `notch-relay [bind-address]`.

fn main() {
    let addr = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "0.0.0.0:45790".to_string());
    match notch_relay::Relay::bind(&addr) {
        Ok(relay) => {
            println!("shadow relay listening on {addr}");
            relay.run();
        }
        Err(err) => {
            eprintln!("cannot bind {addr}: {err}");
            std::process::exit(1);
        }
    }
}
