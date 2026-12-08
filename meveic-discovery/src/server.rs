//! Async UDP listener for the device side (feature `server`).
//! One socket that sleeps until a packet arrives: no CPU while idle.

use crate::responder::Responder;
use crate::MAX_PACKET;
use std::sync::Arc;
use std::time::Instant;
use tokio::net::UdpSocket;

/// Bind the discovery socket. Use `0.0.0.0:47117` on a device.
pub async fn bind(addr: &str) -> std::io::Result<Arc<UdpSocket>> {
    Ok(Arc::new(UdpSocket::bind(addr).await?))
}

/// Run forever. Reads at most `MAX_PACKET` bytes per datagram.
pub async fn serve(sock: Arc<UdpSocket>, mut responder: Responder) -> std::io::Result<()> {
    let mut buf = [0u8; MAX_PACKET];
    loop {
        let (n, src) = match sock.recv_from(&mut buf).await {
            Ok(v) => v,
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => continue,
            Err(e) => return Err(e),
        };
        if let Some(rep) = responder.handle(&buf[..n], src.ip(), Instant::now()) {
            let s = sock.clone();
            tokio::spawn(async move {
                tokio::time::sleep(rep.delay).await;
                let _ = s.send_to(&rep.bytes, src).await;
            });
        }
    }
}
