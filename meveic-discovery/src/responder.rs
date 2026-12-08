//! Device-side decision logic, free of sockets so it is easy to test.
//!
//! `Responder::handle` takes a received datagram and says whether to reply,
//! with what bytes, and after how long. Rate limits: at most 10 replies per
//! second overall and 2 per second per source address.

use crate::{build_reply, parse_probe, Identity};
use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

pub const GLOBAL_PER_SEC: u32 = 10;
pub const PER_SOURCE_PER_SEC: u32 = 2;
const MAX_TRACKED_SOURCES: usize = 256;

pub struct Reply {
    pub bytes: Vec<u8>,
    /// Random 0..200 ms delay to spread out answers to a broadcast.
    pub delay: Duration,
}

/// Service recovery address; never reported to a scanner.
pub const RECOVERY_IP: &str = "10.91.10.245";

pub struct Responder {
    secret: Vec<u8>,
    identity: Identity,
    ips_fn: Option<Box<dyn Fn() -> Vec<String> + Send>>,
    window_start: Instant,
    global: u32,
    per_src: HashMap<IpAddr, u32>,
}

impl Responder {
    pub fn new(secret: Vec<u8>, identity: Identity) -> Self {
        Self {
            secret,
            identity,
            ips_fn: None,
            window_start: Instant::now(),
            global: 0,
            per_src: HashMap::new(),
        }
    }

    /// Supply current addresses (read from a cache, never by running a command).
    /// Called only for probes that passed every check.
    pub fn with_ips(mut self, f: impl Fn() -> Vec<String> + Send + 'static) -> Self {
        self.ips_fn = Some(Box::new(f));
        self
    }

    /// Replace the identity (for example when addresses change).
    pub fn set_identity(&mut self, identity: Identity) {
        self.identity = identity;
    }

    pub fn handle(&mut self, buf: &[u8], src: IpAddr, now: Instant) -> Option<Reply> {
        // 1. validate first, so strangers cost no bookkeeping at all
        let nonce = parse_probe(&self.secret, buf).ok()?;

        // 2. rate limit (one-second window)
        if now.duration_since(self.window_start) >= Duration::from_secs(1) {
            self.window_start = now;
            self.global = 0;
            self.per_src.clear();
        }
        if self.global >= GLOBAL_PER_SEC {
            return None;
        }
        if self.per_src.len() >= MAX_TRACKED_SOURCES && !self.per_src.contains_key(&src) {
            return None;
        }
        let c = self.per_src.entry(src).or_insert(0);
        if *c >= PER_SOURCE_PER_SEC {
            return None;
        }

        // 3. refresh addresses, always hiding the recovery alias
        if let Some(f) = &self.ips_fn {
            self.identity.ips = f();
        }
        self.identity.ips.retain(|ip| ip != RECOVERY_IP);

        // 4. build the reply, never larger than the probe
        let bytes = build_reply(&self.secret, &nonce, &self.identity, buf.len()).ok()?;
        *c += 1;
        self.global += 1;
        let ms = rand::random::<u64>() % 200;
        Some(Reply { bytes, delay: Duration::from_millis(ms) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{build_probe, new_nonce, parse_reply};

    fn id() -> Identity {
        Identity {
            product: "MEVEIC".into(),
            model: "SP2004".into(),
            serial: "SN1".into(),
            hostname: "h".into(),
            version: "1".into(),
            mac: "m".into(),
            ips: vec!["10.0.0.2".into()],
            http_port: 80,
        }
    }
    fn ip(n: u8) -> IpAddr {
        IpAddr::from([10, 0, 0, n])
    }

    #[test]
    fn unsigned_probe_gets_no_reply() {
        let mut r = Responder::new(b"s".to_vec(), id());
        assert!(r.handle(&[0u8; 512], ip(1), Instant::now()).is_none());
        assert!(r.handle(b"GET / HTTP/1.1", ip(1), Instant::now()).is_none());
    }

    #[test]
    fn wrong_secret_gets_no_reply() {
        let mut r = Responder::new(b"s".to_vec(), id());
        let p = build_probe(b"nope", &new_nonce());
        assert!(r.handle(&p, ip(1), Instant::now()).is_none());
    }

    #[test]
    fn valid_probe_gets_valid_reply_with_its_nonce() {
        let mut r = Responder::new(b"s".to_vec(), id());
        let n = new_nonce();
        let p = build_probe(b"s", &n);
        let rep = r.handle(&p, ip(1), Instant::now()).unwrap();
        assert!(rep.bytes.len() <= p.len());
        assert!(rep.delay < Duration::from_millis(200));
        assert_eq!(parse_reply(b"s", &rep.bytes, &n).unwrap(), id());
    }

    #[test]
    fn two_nonces_two_valid_replies_and_old_fails_new() {
        let mut r = Responder::new(b"s".to_vec(), id());
        let (n1, n2) = (new_nonce(), new_nonce());
        let t = Instant::now();
        let r1 = r.handle(&build_probe(b"s", &n1), ip(1), t).unwrap();
        let r2 = r.handle(&build_probe(b"s", &n2), ip(1), t).unwrap();
        assert!(parse_reply(b"s", &r1.bytes, &n1).is_ok());
        assert!(parse_reply(b"s", &r2.bytes, &n2).is_ok());
        assert!(parse_reply(b"s", &r1.bytes, &n2).is_err());
    }

    #[test]
    fn recovery_alias_never_in_reply() {
        let mut r = Responder::new(b"s".to_vec(), id())
            .with_ips(|| vec!["10.0.0.2".into(), RECOVERY_IP.into()]);
        let n = new_nonce();
        let rep = r.handle(&build_probe(b"s", &n), ip(1), Instant::now()).unwrap();
        let got = parse_reply(b"s", &rep.bytes, &n).unwrap();
        assert_eq!(got.ips, vec!["10.0.0.2".to_string()]);
    }

    #[test]
    fn per_source_limit_is_two_per_second() {
        let mut r = Responder::new(b"s".to_vec(), id());
        let t = Instant::now();
        let got = (0..10)
            .filter(|_| r.handle(&build_probe(b"s", &new_nonce()), ip(1), t).is_some())
            .count();
        assert_eq!(got, PER_SOURCE_PER_SEC as usize);
        // a new second frees the budget again
        let later = t + Duration::from_millis(1100);
        assert!(r.handle(&build_probe(b"s", &new_nonce()), ip(1), later).is_some());
    }

    #[test]
    fn flood_from_many_sources_capped_at_ten_per_second() {
        let mut r = Responder::new(b"s".to_vec(), id());
        let t = Instant::now();
        let mut got = 0;
        for n in 1..=200u8 {
            if r.handle(&build_probe(b"s", &new_nonce()), ip(n), t).is_some() {
                got += 1;
            }
        }
        assert_eq!(got, GLOBAL_PER_SEC as usize);
    }
}
