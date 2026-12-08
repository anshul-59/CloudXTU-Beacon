//! beacon-responder: standalone discovery responder for manual testing on a device.
//! Same protocol code the final meveic-monitor module uses.
//!
//!   beacon-responder                       # reads /etc/dp-monitor/discovery.key
//!   beacon-responder --secret S --serial SN0001 --model SP2004
//!   options: --key FILE  --port 47117  --http-port 80  --hostname NAME

use meveic_discovery::{responder::Responder, server, Identity, DEFAULT_PORT};
use std::{
    fs,
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

/// KEY=VALUE lines: SECRET, SERIAL, MODEL (same file the setup step writes).
fn read_key(path: &str) -> (String, String, String) {
    let (mut s, mut n, mut m) = Default::default();
    if let Ok(t) = fs::read_to_string(path) {
        for l in t.lines().map(str::trim).filter(|l| !l.starts_with('#')) {
            if let Some((k, v)) = l.split_once('=') {
                let v = v.trim().trim_matches('"').to_string();
                match k.trim() {
                    "SECRET" => s = v,
                    "SERIAL" => n = v,
                    "MODEL" => m = v,
                    _ => {}
                }
            }
        }
    }
    (s, n, m)
}

/// IPv4 addresses via `ip`, parsed loosely so it works with iproute2 and BusyBox.
fn local_ips() -> Vec<String> {
    let out = Command::new("ip").args(["-4", "-o", "addr", "show"]).output();
    let text = match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).to_string(),
        _ => match Command::new("ip").args(["-4", "addr", "show"]).output() {
            Ok(o) => String::from_utf8_lossy(&o.stdout).to_string(),
            Err(_) => return vec![],
        },
    };
    let mut v = Vec::new();
    for line in text.lines() {
        let mut it = line.split_whitespace();
        while let Some(t) = it.next() {
            if t == "inet" {
                if let Some(a) = it.next() {
                    let ip = a.split('/').next().unwrap_or("").to_string();
                    if !ip.is_empty() && !ip.starts_with("127.") && !v.contains(&ip) {
                        v.push(ip);
                    }
                }
            }
        }
    }
    v
}

fn first_mac() -> String {
    let mut names: Vec<String> = fs::read_dir("/sys/class/net")
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect())
        .unwrap_or_default();
    names.sort();
    for n in names.into_iter().filter(|n| n != "lo") {
        if let Ok(m) = fs::read_to_string(format!("/sys/class/net/{n}/address")) {
            let m = m.trim().to_string();
            if m.len() == 17 && m != "00:00:00:00:00:00" {
                return m;
            }
        }
    }
    String::new()
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let key_path = arg(&args, "--key").unwrap_or_else(|| "/etc/dp-monitor/discovery.key".into());
    let (fs_, fn_, fm_) = read_key(&key_path);
    let secret = arg(&args, "--secret").unwrap_or(fs_);
    let serial = arg(&args, "--serial").unwrap_or(fn_);
    let model = arg(&args, "--model").unwrap_or(fm_);
    if secret.is_empty() || serial.is_empty() {
        eprintln!("beacon-responder: need a secret and serial.\n  Put SECRET= and SERIAL= in {key_path}, or pass --secret S --serial SN --model M");
        std::process::exit(2);
    }
    let port: u16 = arg(&args, "--port").and_then(|p| p.parse().ok()).unwrap_or(DEFAULT_PORT);
    let http_port: u16 = arg(&args, "--http-port").and_then(|p| p.parse().ok()).unwrap_or(80);
    let hostname = arg(&args, "--hostname")
        .or_else(|| fs::read_to_string("/etc/hostname").ok().map(|h| h.trim().to_string()))
        .unwrap_or_default();

    let identity = Identity {
        product: "MEVEIC".into(),
        model,
        serial: serial.clone(),
        hostname,
        version: env!("CARGO_PKG_VERSION").into(),
        mac: first_mac(),
        ips: vec![],
        http_port,
    };

    // address cache, refreshed every 30 s; a probe never runs a command
    let cache = Arc::new(Mutex::new(local_ips()));
    {
        let c = cache.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                if let Ok(v) = tokio::task::spawn_blocking(local_ips).await {
                    *c.lock().unwrap() = v;
                }
            }
        });
    }
    let c = cache.clone();
    let responder = Responder::new(secret.into_bytes(), identity).with_ips(move || c.lock().unwrap().clone());

    let sock = match server::bind(&format!("0.0.0.0:{port}")).await {
        Ok(s) => s,
        Err(e) => {
            eprintln!("beacon-responder: cannot bind UDP {port}: {e}");
            std::process::exit(1);
        }
    };
    eprintln!("beacon-responder: serial {serial} answering on UDP {port} (ips: {:?})", cache.lock().unwrap());
    if let Err(e) = server::serve(sock, responder).await {
        eprintln!("beacon-responder: stopped: {e}");
        std::process::exit(1);
    }
}
