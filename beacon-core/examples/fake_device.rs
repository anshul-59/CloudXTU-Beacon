//! Fake device for testing: cargo run -p beacon-core --example fake_device -- <bind> <secret> <serial>
use meveic_discovery::{responder::Responder, server, Identity};

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let bind = a.get(1).map(String::as_str).unwrap_or("0.0.0.0:47117");
    let secret = a.get(2).map(String::as_str).unwrap_or("dev-secret");
    let serial = a.get(3).map(String::as_str).unwrap_or("SN0001");
    let id = Identity {
        product: "MEVEIC".into(),
        model: "SP2004".into(),
        serial: serial.into(),
        hostname: format!("meveic-{}", serial.to_lowercase()),
        version: "0.0.1".into(),
        mac: "aa:bb:cc:00:00:01".into(),
        ips: vec![],
        http_port: 80,
    };
    let sock = server::bind(bind).await?;
    eprintln!("fake device {serial} listening on {bind}");
    server::serve(sock, Responder::new(secret.as_bytes().to_vec(), id)).await
}
