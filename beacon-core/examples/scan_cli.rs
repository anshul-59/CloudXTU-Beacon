//! cargo run -p beacon-core --example scan_cli -- <secret> [cidr ...]
use beacon_core::{scan, ScanConfig};

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let mut a = std::env::args().skip(1);
    let secret = a.next().unwrap_or_else(|| "dev-secret".into());
    let mut cfg = ScanConfig::new(secret.into_bytes());
    cfg.ranges = a.filter_map(|r| r.parse().ok()).collect();
    for d in scan(&cfg).await? {
        println!("{:<10} {:<8} {:<16} {:<16} {}", d.identity.serial, d.identity.model, d.identity.hostname, d.addr, d.url());
    }
    Ok(())
}
