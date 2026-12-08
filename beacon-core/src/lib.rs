//! Beacon scanner engine: signed probes by broadcast and unicast sweep,
//! verified replies, devices merged by serial number.

use ipnet::IpNet;
use meveic_discovery::{build_probe, new_nonce, parse_reply, reply_nonce, Identity, Nonce};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::net::UdpSocket;
use tokio::time::{sleep, Instant};

/// Never sweep more addresses than this per range (a /16).
const MAX_HOSTS_PER_RANGE: usize = 65_536;
const BATCH: usize = 256;

#[derive(Debug, Clone)]
pub struct ScanConfig {
    pub secret: Vec<u8>,
    pub port: u16,
    /// Extra ranges (other VLANs) swept by unicast, e.g. `10.20.0.0/24`.
    pub ranges: Vec<IpNet>,
    /// Broadcast on every local interface.
    pub broadcast: bool,
    pub bursts: u32,
    pub burst_gap: Duration,
    /// How long to keep listening after the last burst.
    pub listen: Duration,
}

impl ScanConfig {
    pub fn new(secret: impl Into<Vec<u8>>) -> Self {
        Self {
            secret: secret.into(),
            port: meveic_discovery::DEFAULT_PORT,
            ranges: vec![],
            broadcast: true,
            bursts: 3,
            burst_gap: Duration::from_millis(300),
            listen: Duration::from_secs(2),
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Device {
    pub identity: Identity,
    /// Address the reply actually came from; use this to open the web UI.
    pub addr: IpAddr,
    /// Seconds since the Unix epoch.
    pub last_seen: u64,
}

impl Device {
    pub fn url(&self) -> String {
        let host = match self.addr {
            IpAddr::V6(a) => format!("[{a}]"),
            a => a.to_string(),
        };
        if self.identity.http_port == 80 {
            format!("http://{host}/")
        } else {
            format!("http://{host}:{}/", self.identity.http_port)
        }
    }
}

/// Broadcast addresses of every local IPv4 interface (plus limited broadcast).
pub fn broadcast_targets() -> Vec<Ipv4Addr> {
    let mut v: Vec<Ipv4Addr> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(a) => a.broadcast,
            _ => None,
        })
        .collect();
    v.push(Ipv4Addr::BROADCAST);
    v.sort();
    v.dedup();
    v
}

fn sweep_targets(ranges: &[IpNet]) -> Vec<IpAddr> {
    let mut out = Vec::new();
    for r in ranges {
        out.extend(r.hosts().take(MAX_HOSTS_PER_RANGE));
    }
    out
}

/// Run one scan and return the verified devices, one per serial number.
pub async fn scan(cfg: &ScanConfig) -> std::io::Result<Vec<Device>> {
    scan_with(cfg, None).await
}

/// Like `scan`, but each device is also sent on `on_found` the moment its first
/// verified reply arrives (once per serial per scan), so a screen can show devices
/// while the scan is still running.
pub async fn scan_with(
    cfg: &ScanConfig,
    on_found: Option<tokio::sync::mpsc::UnboundedSender<Device>>,
) -> std::io::Result<Vec<Device>> {
    let sock = Arc::new(UdpSocket::bind("0.0.0.0:0").await?);
    sock.set_broadcast(true)?;

    let sweep = sweep_targets(&cfg.ranges);
    let bcast = if cfg.broadcast { broadcast_targets() } else { vec![] };
    let total = cfg.burst_gap * cfg.bursts.saturating_sub(1) + cfg.listen;

    // nonces we sent this scan; a reply must match one of them
    let nonces: Arc<std::sync::Mutex<HashSet<Nonce>>> = Default::default();

    let sender = {
        let (sock, nonces, cfg) = (sock.clone(), nonces.clone(), cfg.clone());
        async move {
            for b in 0..cfg.bursts {
                let nonce = new_nonce();
                nonces.lock().unwrap().insert(nonce);
                let probe = build_probe(&cfg.secret, &nonce);
                for a in &bcast {
                    let _ = sock.send_to(&probe, SocketAddr::new((*a).into(), cfg.port)).await;
                }
                for (i, ip) in sweep.iter().enumerate() {
                    let _ = sock.send_to(&probe, SocketAddr::new(*ip, cfg.port)).await;
                    if (i + 1) % BATCH == 0 {
                        sleep(Duration::from_millis(20)).await;
                    }
                }
                if b + 1 < cfg.bursts {
                    sleep(cfg.burst_gap).await;
                }
            }
        }
    };

    let receiver = {
        let (sock, nonces, secret) = (sock.clone(), nonces.clone(), cfg.secret.clone());
        let on_found = on_found.clone();
        async move {
            let mut found: HashMap<String, Device> = HashMap::new();
            let mut buf = [0u8; 2048];
            let end = Instant::now() + total;
            loop {
                let left = end.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                let Ok(Ok((n, from))) = tokio::time::timeout(left, sock.recv_from(&mut buf)).await
                else {
                    break;
                };
                let data = &buf[..n];
                let Some(nonce) = reply_nonce(data) else { continue };
                if !nonces.lock().unwrap().contains(&nonce) {
                    continue;
                }
                let Ok(identity) = parse_reply(&secret, data, &nonce) else { continue };
                let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                match found.get_mut(&identity.serial) {
                    Some(d) => d.last_seen = now,
                    None => {
                        let dev = Device { identity, addr: from.ip(), last_seen: now };
                        if let Some(tx) = &on_found {
                            let _ = tx.send(dev.clone());
                        }
                        found.insert(dev.identity.serial.clone(), dev);
                    }
                }
            }
            found
        }
    };

    let ((), found) = tokio::join!(sender, receiver);
    let mut v: Vec<Device> = found.into_values().collect();
    v.sort_by(|a, b| a.identity.serial.cmp(&b.identity.serial));
    Ok(v)
}