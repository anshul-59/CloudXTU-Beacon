use meveic_discovery::{responder::Responder, server, Identity};
use beacon_core::{scan, ScanConfig};
use std::time::Duration;

const PORT: u16 = 47199;

fn id(serial: &str) -> Identity {
    Identity {
        product: "MEVEIC".into(),
        model: "SP2004".into(),
        serial: serial.into(),
        hostname: format!("meveic-{serial}"),
        version: "1".into(),
        mac: "m".into(),
        ips: vec![],
        http_port: 8080,
    }
}

async fn start(ip: &str, secret: &str, serial: &str) {
    let sock = server::bind(&format!("{ip}:{PORT}")).await.unwrap();
    let r = Responder::new(secret.as_bytes().to_vec(), id(serial));
    tokio::spawn(server::serve(sock, r));
}

fn cfg(secret: &str) -> ScanConfig {
    let mut c = ScanConfig::new(secret.as_bytes().to_vec());
    c.port = PORT;
    c.broadcast = false;
    c.ranges = vec!["127.0.0.0/29".parse().unwrap()];
    c.listen = Duration::from_millis(600);
    c
}

#[tokio::test]
async fn full_flow() {
    start("127.0.0.1", "fleet", "SN1").await;
    start("127.0.0.2", "fleet", "SN2").await;
    start("127.0.0.3", "other-fleet", "SN3").await; // wrong secret: must stay invisible

    // two devices, each listed once even though 3 bursts hit them
    let found = scan(&cfg("fleet")).await.unwrap();
    let serials: Vec<_> = found.iter().map(|d| d.identity.serial.as_str()).collect();
    assert_eq!(serials, ["SN1", "SN2"]);
    assert_eq!(found[0].url(), "http://127.0.0.1:8080/");

    // a scanner with the wrong secret sees nothing
    assert!(scan(&cfg("wrong")).await.unwrap().is_empty());

    // a plain unsigned UDP packet gets no reply: the port looks closed
    let raw = tokio::net::UdpSocket::bind("127.0.0.9:0").await.unwrap();
    raw.send_to(&[0u8; 512], ("127.0.0.1", PORT)).await.unwrap();
    raw.send_to(b"hello", ("127.0.0.1", PORT)).await.unwrap();
    let mut b = [0u8; 600];
    let r = tokio::time::timeout(Duration::from_millis(400), raw.recv_from(&mut b)).await;
    assert!(r.is_err(), "unsigned probe must not be answered");
}

#[tokio::test]
async fn devices_stream_while_scan_runs() {
    use std::time::Instant;
    start("127.0.0.11", "stream", "S1").await;
    start("127.0.0.12", "stream", "S2").await;
    let mut c = cfg("stream");
    c.ranges = vec!["127.0.0.8/29".parse().unwrap()];
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let t0 = Instant::now();
    let done = tokio::spawn(async move { let r = beacon_core::scan_with(&c, Some(tx)).await.unwrap(); (r, Instant::now()) });
    let mut got = vec![];
    let mut first_at = None;
    while let Some(d) = rx.recv().await {
        first_at.get_or_insert_with(Instant::now);
        got.push(d.identity.serial);
    }
    got.sort();
    assert_eq!(got, ["S1", "S2"], "each device streamed once");
    let (final_list, end) = done.await.unwrap();
    assert_eq!(final_list.len(), 2);
    let first = first_at.unwrap();
    assert!(end.duration_since(first) > Duration::from_millis(500), "first device must show well before the scan ends");
    assert!(first.duration_since(t0) < Duration::from_millis(700));
}