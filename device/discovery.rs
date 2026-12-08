//! discovery.rs: answers signed Beacon probes. Drop into meveic-monitor/src/.
//!
//! Cargo.toml of meveic-monitor needs:
//!   meveic-discovery = { path = "../meveic-discovery", features = ["server"] }
//! (tokio is already a dependency of the monitor.)
//!
//! main.rs, once, after the network cache exists:
//!   discovery::spawn(80, || network_cache_ipv4_list());

use meveic_discovery::{responder::Responder, server, Identity, DEFAULT_PORT};
use std::fs;

const KEY_FILE: &str = "/etc/dp-monitor/discovery.key";

struct Key {
    secret: String,
    serial: String,
    model: String,
}

/// KEY=VALUE lines: SECRET, SERIAL, MODEL. Comments start with '#'.
fn read_key() -> Option<Key> {
    let text = fs::read_to_string(KEY_FILE).ok()?;
    let (mut secret, mut serial, mut model) = (String::new(), String::new(), String::new());
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let v = v.trim().trim_matches('"').to_string();
            match k.trim() {
                "SECRET" => secret = v,
                "SERIAL" => serial = v,
                "MODEL" => model = v,
                _ => {}
            }
        }
    }
    (!secret.is_empty() && !serial.is_empty()).then_some(Key { secret, serial, model })
}

fn first_mac() -> String {
    for n in ["eth0", "end0", "enp0s3"] {
        if let Ok(m) = fs::read_to_string(format!("/sys/class/net/{n}/address")) {
            return m.trim().to_string();
        }
    }
    String::new()
}

/// `ips` must read from the Network tab's existing cache, never run a command.
pub fn spawn(http_port: u16, ips: impl Fn() -> Vec<String> + Send + 'static) {
    let Some(key) = read_key() else {
        eprintln!("discovery: {KEY_FILE} missing or incomplete, discovery is off");
        return;
    };
    let identity = Identity {
        product: "MEVEIC".into(),
        model: key.model,
        serial: key.serial,
        hostname: fs::read_to_string("/etc/hostname").unwrap_or_default().trim().to_string(),
        version: env!("CARGO_PKG_VERSION").into(),
        mac: first_mac(),
        ips: vec![],
        http_port,
    };
    let responder = Responder::new(key.secret.into_bytes(), identity).with_ips(ips);
    tokio::spawn(async move {
        match server::bind(&format!("0.0.0.0:{DEFAULT_PORT}")).await {
            Ok(sock) => {
                if let Err(e) = server::serve(sock, responder).await {
                    eprintln!("discovery: stopped: {e}");
                }
            }
            Err(e) => eprintln!("discovery: cannot bind UDP {DEFAULT_PORT}: {e}"),
        }
    });
}
