//! NAT traversal helpers (std only): a tiny STUN client that learns our public UDP
//! address, and "punch" packets that open a NAT mapping towards a peer.
//!
//! `NatTransport` wraps the real game socket, so STUN answers come back from the same local
//! port the game uses and the learned address is the one a friend can actually reach. STUN
//! and punch datagrams are consumed inside `recv_from`; every other datagram (all real game
//! packets start with "SKCO") is passed through unchanged. Nothing here blocks: DNS runs on
//! one short-lived thread, everything else is driven from `recv_from` (once per game frame).

use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::transport::Datagram;

/// The STUN magic cookie (RFC 5389).
pub const STUN_COOKIE: u32 = 0x2112_A442;
/// First four bytes of a punch packet.
pub const PUNCH_MAGIC: [u8; 4] = *b"SKPU";
/// STUN servers used when the user does not name any.
pub const DEFAULT_STUN_SERVERS: &[&str] = &["stun.l.google.com:19302", "stun1.l.google.com:19302", "stun.cloudflare.com:3478"];
/// Pause between two Binding Requests.
pub const STUN_RETRY_EVERY: Duration = Duration::from_millis(500);
/// Binding Requests sent to one server before giving up on it.
pub const STUN_MAX_SENDS_PER_SERVER: u32 = 6;
/// Pause between two rounds of punch packets.
pub const PUNCH_EVERY: Duration = Duration::from_secs(1);
/// Most peers we punch towards at once.
pub const MAX_PUNCH_PEERS: usize = 8;

/// Most STUN servers we keep after DNS.
const MAX_STUN_SERVERS: usize = 8;
/// Most distinct STUN server IPs we ask (two are enough to tell whether the mapping varies).
const STUN_ANSWERS_WANTED: usize = 2;
/// Most distinct punch sources we remember.
const MAX_HEARD: usize = 16;

const MSG_BINDING_REQUEST: u16 = 0x0001;
const MSG_BINDING_SUCCESS: u16 = 0x0101;
const ATTR_MAPPED_ADDRESS: u16 = 0x0001;
const ATTR_XOR_MAPPED_ADDRESS: u16 = 0x0020;

/// A STUN Binding Request (RFC 5389): type 0x0001, no attributes, our cookie and `txid`.
pub fn stun_request(txid: [u8; 12]) -> [u8; 20] {
    let mut p = [0u8; 20];
    p[0..2].copy_from_slice(&MSG_BINDING_REQUEST.to_be_bytes());
    // bytes 2..4: message length 0
    p[4..8].copy_from_slice(&STUN_COOKIE.to_be_bytes());
    p[8..20].copy_from_slice(&txid);
    p
}

/// True when `buf` looks like a STUN message: header present, top two bits clear, our
/// cookie, and a length field that is a multiple of 4 and fits in the datagram.
pub fn is_stun(buf: &[u8]) -> bool {
    if buf.len() < 20 || buf[0] & 0xC0 != 0 || buf[4..8] != STUN_COOKIE.to_be_bytes() {
        return false;
    }
    let len = u16::from_be_bytes([buf[2], buf[3]]) as usize;
    len % 4 == 0 && 20 + len <= buf.len()
}

/// The transaction id and mapped address of a Binding Success response. XOR-MAPPED-ADDRESS
/// wins over MAPPED-ADDRESS. `None` for anything else, malformed input included.
pub fn parse_binding_response(buf: &[u8]) -> Option<([u8; 12], SocketAddr)> {
    if !is_stun(buf) || u16::from_be_bytes([buf[0], buf[1]]) != MSG_BINDING_SUCCESS {
        return None;
    }
    let txid: [u8; 12] = buf[8..20].try_into().ok()?;
    let end = 20 + u16::from_be_bytes([buf[2], buf[3]]) as usize;
    let mut off = 20usize;
    let mut plain: Option<SocketAddr> = None;
    while off + 4 <= end {
        let typ = u16::from_be_bytes([buf[off], buf[off + 1]]);
        let len = u16::from_be_bytes([buf[off + 2], buf[off + 3]]) as usize;
        let start = off + 4;
        let stop = start + len;
        if stop > end {
            break;
        }
        let value = &buf[start..stop];
        match typ {
            ATTR_XOR_MAPPED_ADDRESS => {
                if let Some(a) = parse_address(value, Some(&txid)) {
                    return Some((txid, a));
                }
            }
            ATTR_MAPPED_ADDRESS => {
                if plain.is_none() {
                    plain = parse_address(value, None);
                }
            }
            _ => {}
        }
        off = start + ((len + 3) & !3);
    }
    plain.map(|a| (txid, a))
}

/// The value of a (XOR-)MAPPED-ADDRESS attribute: reserved byte, family, port, address.
fn parse_address(v: &[u8], xor_txid: Option<&[u8; 12]>) -> Option<SocketAddr> {
    if v.len() < 4 {
        return None;
    }
    let cookie = STUN_COOKIE.to_be_bytes();
    let mut port = u16::from_be_bytes([v[2], v[3]]);
    if xor_txid.is_some() {
        port ^= (STUN_COOKIE >> 16) as u16;
    }
    match v[1] {
        0x01 => {
            let mut a: [u8; 4] = v.get(4..8)?.try_into().ok()?;
            if xor_txid.is_some() {
                for (b, k) in a.iter_mut().zip(cookie) {
                    *b ^= k;
                }
            }
            Some(SocketAddr::new(Ipv4Addr::from(a).into(), port))
        }
        0x02 => {
            let mut a: [u8; 16] = v.get(4..20)?.try_into().ok()?;
            if let Some(txid) = xor_txid {
                let mut key = [0u8; 16];
                key[..4].copy_from_slice(&cookie);
                key[4..].copy_from_slice(txid);
                for (b, k) in a.iter_mut().zip(key) {
                    *b ^= k;
                }
            }
            Some(SocketAddr::new(Ipv6Addr::from(a).into(), port))
        }
        _ => None,
    }
}

/// The datagram that opens a NAT mapping towards a peer: "SKPU" and a version/flags tail.
pub fn punch_packet() -> [u8; 8] {
    let mut p = [0u8; 8];
    p[..4].copy_from_slice(&PUNCH_MAGIC);
    p[4] = 1;
    p
}

/// True for a punch packet (anything starting with "SKPU").
pub fn is_punch(buf: &[u8]) -> bool {
    buf.len() >= 4 && buf[..4] == PUNCH_MAGIC
}

/// Parse a list of peers typed by the user: entries separated by commas, semicolons or
/// whitespace, each `ip:port`, `[v6]:port` or a bare IP (which gets `default_port`).
/// Returns the valid unique addresses (at most `MAX_PUNCH_PEERS`) and the entries that were
/// rejected: junk, port 0, an unspecified address, or valid ones beyond the cap.
pub fn parse_peer_list(text: &str, default_port: u16) -> (Vec<SocketAddr>, Vec<String>) {
    let mut good: Vec<SocketAddr> = Vec::new();
    let mut bad: Vec<String> = Vec::new();
    for entry in text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()).filter(|s| !s.is_empty()) {
        match parse_peer(entry, default_port) {
            Some(a) if a.port() != 0 && !a.ip().is_unspecified() => {
                if good.contains(&a) {
                    continue;
                }
                if good.len() >= MAX_PUNCH_PEERS {
                    bad.push(entry.to_string());
                } else {
                    good.push(a);
                }
            }
            _ => bad.push(entry.to_string()),
        }
    }
    (good, bad)
}

fn parse_peer(entry: &str, default_port: u16) -> Option<SocketAddr> {
    if let Ok(a) = entry.parse::<SocketAddr>() {
        return Some(a);
    }
    if let Ok(ip) = entry.parse::<IpAddr>() {
        return Some(SocketAddr::new(ip, default_port));
    }
    // "[::1]" without a port
    let inner = entry.strip_prefix('[')?.strip_suffix(']')?;
    inner.parse::<Ipv6Addr>().ok().map(|ip| SocketAddr::new(ip.into(), default_port))
}

/// Where the STUN lookup stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NatStatus {
    /// No STUN servers configured.
    Disabled,
    /// Looking up the STUN server names.
    Resolving,
    /// Binding Requests sent, no answer yet.
    Querying,
    /// Our public address as seen by a STUN server. `mapping_varies` is known once two
    /// different server IPs have answered.
    Found { public: SocketAddr, mapping_varies: Option<bool> },
    /// DNS found nothing or no server answered.
    Failed(String),
}

struct PunchPeer {
    addr: SocketAddr,
    last_sent: Option<Instant>,
}

/// Everything shared between the transport, the DNS thread and the handles.
struct Inner {
    status: NatStatus,
    servers: Vec<SocketAddr>,
    sends: Vec<u32>,
    /// Outstanding requests: transaction id -> index into `servers`.
    pending: HashMap<[u8; 12], usize>,
    /// First mapped address seen per distinct server IP (at most `STUN_ANSWERS_WANTED`).
    answers: Vec<(IpAddr, SocketAddr)>,
    finished: bool,
    next_server: usize,
    last_stun_send: Option<Instant>,
    peers: Vec<PunchPeer>,
    heard: Vec<SocketAddr>,
}

impl Inner {
    fn new(status: NatStatus) -> Self {
        Inner {
            status,
            servers: Vec::new(),
            sends: Vec::new(),
            pending: HashMap::new(),
            answers: Vec::new(),
            finished: false,
            next_server: 0,
            last_stun_send: None,
            peers: Vec::new(),
            heard: Vec::new(),
        }
    }

    fn set_servers(&mut self, servers: Vec<SocketAddr>) {
        self.sends = vec![0; servers.len()];
        self.servers = servers;
    }

    fn mapping_varies(&self) -> Option<bool> {
        if self.answers.len() < 2 {
            return None;
        }
        Some(self.answers.iter().any(|(_, a)| *a != self.answers[0].1))
    }

    /// The next Binding Request to send, if one is due.
    fn plan_stun(&mut self, now: Instant, retry_every: Duration, max_sends: u32) -> Option<(SocketAddr, [u8; 12])> {
        if self.finished || self.servers.is_empty() {
            return None;
        }
        if self.answers.len() >= STUN_ANSWERS_WANTED {
            self.finished = true;
            return None;
        }
        // The first distinct server IPs that have not answered and have sends left.
        let mut cands: Vec<usize> = Vec::new();
        let mut ips: Vec<IpAddr> = Vec::new();
        for (i, s) in self.servers.iter().enumerate() {
            let ip = s.ip();
            if self.sends[i] >= max_sends || ips.contains(&ip) || self.answers.iter().any(|(a, _)| *a == ip) {
                continue;
            }
            ips.push(ip);
            cands.push(i);
            if cands.len() >= STUN_ANSWERS_WANTED {
                break;
            }
        }
        if cands.is_empty() {
            // Out of sends. Give the last request a moment to be answered, then stop.
            let quiet = self.last_stun_send.is_none_or(|t| now.saturating_duration_since(t) >= retry_every * 2);
            if !self.answers.is_empty() {
                self.finished = true;
            } else if quiet {
                self.finished = true;
                self.status = NatStatus::Failed(format!("no STUN server answered ({} tried)", self.servers.len()));
            }
            return None;
        }
        if let Some(t) = self.last_stun_send {
            if now.saturating_duration_since(t) < retry_every {
                return None;
            }
        }
        let idx = cands[self.next_server % cands.len()];
        self.next_server = self.next_server.wrapping_add(1);
        self.sends[idx] += 1;
        self.last_stun_send = Some(now);
        let txid = new_txid();
        self.pending.insert(txid, idx);
        Some((self.servers[idx], txid))
    }

    /// Peers whose punch packet is due.
    fn plan_punch(&mut self, now: Instant) -> Vec<SocketAddr> {
        let mut out = Vec::new();
        for p in &mut self.peers {
            let due = p.last_sent.is_none_or(|t| now.saturating_duration_since(t) >= PUNCH_EVERY);
            if due {
                p.last_sent = Some(now);
                out.push(p.addr);
            }
        }
        out
    }

    /// A Binding Success from `from`. Returns nothing; unknown or repeated answers are ignored.
    fn record_answer(&mut self, from: SocketAddr, txid: [u8; 12], mapped: SocketAddr) {
        let Some(idx) = self.pending.get(&txid).copied() else { return };
        if self.servers.get(idx) != Some(&from) {
            return;
        }
        self.pending.remove(&txid);
        let ip = from.ip();
        if self.answers.len() >= STUN_ANSWERS_WANTED || self.answers.iter().any(|(a, _)| *a == ip) {
            return;
        }
        self.answers.push((ip, mapped));
        self.status = NatStatus::Found { public: self.answers[0].1, mapping_varies: self.mapping_varies() };
        if self.answers.len() >= STUN_ANSWERS_WANTED {
            self.finished = true;
        }
    }

    fn hear_punch(&mut self, from: SocketAddr) {
        if self.heard.len() < MAX_HEARD && !self.heard.contains(&from) {
            self.heard.push(from);
        }
    }
}

/// Read side of the NAT state; cheap to clone and safe to keep after the transport is gone.
#[derive(Clone)]
pub struct NatHandle(Arc<Mutex<Inner>>);

impl NatHandle {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn status(&self) -> NatStatus {
        self.lock().status.clone()
    }

    /// The first public address a STUN server reported for our socket.
    pub fn public_addr(&self) -> Option<SocketAddr> {
        self.lock().answers.first().map(|(_, a)| *a)
    }

    /// `Some(true)`: two different STUN server IPs saw different addresses (symmetric NAT,
    /// punching will not work). `Some(false)`: they agreed. `None`: fewer than two answers.
    pub fn mapping_varies(&self) -> Option<bool> {
        self.lock().mapping_varies()
    }

    /// Replace the peers we send punch packets to (at most `MAX_PUNCH_PEERS`, duplicates
    /// dropped). New peers are punched on the next tick.
    pub fn set_punch_peers(&self, peers: Vec<SocketAddr>) {
        let mut g = self.lock();
        let mut next: Vec<PunchPeer> = Vec::new();
        for addr in peers {
            if next.len() >= MAX_PUNCH_PEERS || next.iter().any(|p| p.addr == addr) {
                continue;
            }
            let last_sent = g.peers.iter().find(|p| p.addr == addr).and_then(|p| p.last_sent);
            next.push(PunchPeer { addr, last_sent });
        }
        g.peers = next;
    }

    pub fn punch_peers(&self) -> Vec<SocketAddr> {
        self.lock().peers.iter().map(|p| p.addr).collect()
    }

    /// Distinct sources of punch packets we received and consumed (at most 16).
    pub fn heard_punch_from(&self) -> Vec<SocketAddr> {
        self.lock().heard.clone()
    }
}

/// A `Datagram` that wraps another one, speaks STUN through it and swallows STUN answers
/// and punch packets. Everything else passes through untouched.
pub struct NatTransport {
    inner: Box<dyn Datagram + Send>,
    handle: NatHandle,
    retry_every: Duration,
    max_sends: u32,
}

impl NatTransport {
    /// Wrap `inner`. With no `stun_servers` the status is `Disabled`. Otherwise the names
    /// (`host:port`) are resolved on one background thread that holds only the shared
    /// state, never the socket, so dropping the transport closes the port at once.
    pub fn new(inner: Box<dyn Datagram + Send>, stun_servers: &[String]) -> (Self, NatHandle) {
        if stun_servers.is_empty() {
            return Self::build(inner, Vec::new(), STUN_RETRY_EVERY, STUN_MAX_SENDS_PER_SERVER);
        }
        let want_v4 = inner.local_addr().map(|a| a.is_ipv4()).unwrap_or(true);
        let handle = NatHandle(Arc::new(Mutex::new(Inner::new(NatStatus::Resolving))));
        let shared = handle.0.clone();
        let names: Vec<String> = stun_servers.to_vec();
        let spawned = std::thread::Builder::new().name("nat-resolve".into()).spawn(move || {
            let mut found: Vec<SocketAddr> = Vec::new();
            for name in &names {
                let first = name.to_socket_addrs().ok().and_then(|mut it| it.find(|a| a.is_ipv4() == want_v4));
                if let Some(a) = first {
                    if !found.contains(&a) && found.len() < MAX_STUN_SERVERS {
                        found.push(a);
                    }
                }
            }
            let mut g = shared.lock().unwrap_or_else(|e| e.into_inner());
            if g.status != NatStatus::Resolving {
                return;
            }
            if found.is_empty() {
                g.status = NatStatus::Failed("could not resolve any STUN server".into());
                g.finished = true;
            } else {
                g.set_servers(found);
                g.status = NatStatus::Querying;
            }
        });
        if spawned.is_err() {
            handle.lock().status = NatStatus::Failed("could not start the DNS thread".into());
        }
        (NatTransport { inner, handle: handle.clone(), retry_every: STUN_RETRY_EVERY, max_sends: STUN_MAX_SENDS_PER_SERVER }, handle)
    }

    /// Like `new` with the servers already resolved (no DNS thread). `Disabled` when empty.
    pub fn with_resolved(inner: Box<dyn Datagram + Send>, servers: Vec<SocketAddr>) -> (Self, NatHandle) {
        Self::build(inner, servers, STUN_RETRY_EVERY, STUN_MAX_SENDS_PER_SERVER)
    }

    fn build(inner: Box<dyn Datagram + Send>, servers: Vec<SocketAddr>, retry_every: Duration, max_sends: u32) -> (Self, NatHandle) {
        let mut state = Inner::new(if servers.is_empty() { NatStatus::Disabled } else { NatStatus::Querying });
        let mut unique: Vec<SocketAddr> = Vec::new();
        for s in servers {
            if !unique.contains(&s) && unique.len() < MAX_STUN_SERVERS {
                unique.push(s);
            }
        }
        state.set_servers(unique);
        let handle = NatHandle(Arc::new(Mutex::new(state)));
        (NatTransport { inner, handle: handle.clone(), retry_every, max_sends }, handle)
    }

    /// Same as `with_resolved` with shorter timings, so tests finish quickly.
    #[cfg(test)]
    fn with_limits(inner: Box<dyn Datagram + Send>, servers: Vec<SocketAddr>, retry_every: Duration, max_sends: u32) -> (Self, NatHandle) {
        Self::build(inner, servers, retry_every, max_sends)
    }

    pub fn handle(&self) -> NatHandle {
        self.handle.clone()
    }

    /// Send whatever STUN and punch packets are due at `now`. Send errors are ignored.
    pub fn tick(&self, now: Instant) {
        let (stun, punch) = {
            let mut g = self.handle.lock();
            (g.plan_stun(now, self.retry_every, self.max_sends), g.plan_punch(now))
        };
        if let Some((to, txid)) = stun {
            let _ = self.inner.send_to(&stun_request(txid), to);
        }
        for to in punch {
            let _ = self.inner.send_to(&punch_packet(), to);
        }
    }
}

impl Datagram for NatTransport {
    fn send_to(&self, buf: &[u8], to: SocketAddr) -> io::Result<usize> {
        self.inner.send_to(buf, to)
    }

    fn recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        loop {
            match self.inner.recv_from(buf) {
                Ok((n, from)) => {
                    let data = &buf[..n.min(buf.len())];
                    if is_stun(data) {
                        let mut g = self.handle.lock();
                        if g.servers.contains(&from) {
                            if let Some((txid, mapped)) = parse_binding_response(data) {
                                g.record_answer(from, txid, mapped);
                            }
                            continue;
                        }
                    } else if is_punch(data) {
                        self.handle.lock().hear_punch(from);
                        continue;
                    }
                    return Ok((n, from));
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    self.tick(Instant::now());
                    return Err(e);
                }
                Err(e) => return Err(e),
            }
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.inner.local_addr()
    }
}

/// A fresh transaction id. std has no random source, so this mixes the per-process random
/// hasher keys with the clock and a counter; STUN only needs it to be hard to guess blindly.
fn new_txid() -> [u8; 12] {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    let state = RandomState::new();
    let mut out = [0u8; 12];
    for (i, chunk) in out.chunks_mut(8).enumerate() {
        let mut h = state.build_hasher();
        h.write_u64(count);
        h.write_u64(nanos);
        h.write_u64(i as u64);
        chunk.copy_from_slice(&h.finish().to_be_bytes()[..chunk.len()]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::UdpSocket;
    use std::sync::atomic::AtomicBool;
    use std::thread::JoinHandle;

    const TXID: [u8; 12] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];

    fn attr(typ: u16, value: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&typ.to_be_bytes());
        v.extend_from_slice(&(value.len() as u16).to_be_bytes());
        v.extend_from_slice(value);
        while v.len() % 4 != 0 {
            v.push(0);
        }
        v
    }

    fn message(typ: u16, txid: [u8; 12], attrs: &[Vec<u8>]) -> Vec<u8> {
        let body: Vec<u8> = attrs.concat();
        let mut m = Vec::new();
        m.extend_from_slice(&typ.to_be_bytes());
        m.extend_from_slice(&(body.len() as u16).to_be_bytes());
        m.extend_from_slice(&STUN_COOKIE.to_be_bytes());
        m.extend_from_slice(&txid);
        m.extend_from_slice(&body);
        m
    }

    fn address_value(addr: SocketAddr, xor_txid: Option<[u8; 12]>) -> Vec<u8> {
        let cookie = STUN_COOKIE.to_be_bytes();
        let mut port = addr.port();
        if xor_txid.is_some() {
            port ^= (STUN_COOKIE >> 16) as u16;
        }
        let mut v = vec![0u8, if addr.is_ipv4() { 1 } else { 2 }];
        v.extend_from_slice(&port.to_be_bytes());
        let mut ip: Vec<u8> = match addr.ip() {
            IpAddr::V4(a) => a.octets().to_vec(),
            IpAddr::V6(a) => a.octets().to_vec(),
        };
        if let Some(txid) = xor_txid {
            let mut key = cookie.to_vec();
            key.extend_from_slice(&txid);
            for (b, k) in ip.iter_mut().zip(key) {
                *b ^= k;
            }
        }
        v.extend_from_slice(&ip);
        v
    }

    fn xor_response(txid: [u8; 12], addr: SocketAddr) -> Vec<u8> {
        message(MSG_BINDING_SUCCESS, txid, &[attr(ATTR_XOR_MAPPED_ADDRESS, &address_value(addr, Some(txid)))])
    }

    #[test]
    fn request_encoding() {
        let r = stun_request(TXID);
        assert_eq!(&r[..8], &[0x00, 0x01, 0x00, 0x00, 0x21, 0x12, 0xA4, 0x42]);
        assert_eq!(&r[8..], &TXID);
        assert!(is_stun(&r));
    }

    #[test]
    fn xor_mapped_ipv4_round_trip() {
        let addr: SocketAddr = "203.0.113.7:54321".parse().unwrap();
        let resp = xor_response(TXID, addr);
        assert!(is_stun(&resp));
        assert_eq!(parse_binding_response(&resp), Some((TXID, addr)));
        // Known wire bytes: port 0x1234 ^ 0x2112 = 0x3326, 192.0.2.1 ^ cookie = e1 12 a6 43
        let known = message(
            MSG_BINDING_SUCCESS,
            TXID,
            &[attr(ATTR_XOR_MAPPED_ADDRESS, &[0, 1, 0x33, 0x26, 0xE1, 0x12, 0xA6, 0x43])],
        );
        assert_eq!(parse_binding_response(&known), Some((TXID, "192.0.2.1:4660".parse().unwrap())));
    }

    #[test]
    fn xor_mapped_ipv6_round_trip() {
        let addr: SocketAddr = "[2001:db8::1234:5678]:40000".parse().unwrap();
        let resp = xor_response(TXID, addr);
        assert_eq!(parse_binding_response(&resp), Some((TXID, addr)));
        // A different txid must not decode to the same address.
        let mut other = resp.clone();
        other[19] ^= 0xFF;
        assert_ne!(parse_binding_response(&other).map(|(_, a)| a), Some(addr));
    }

    #[test]
    fn mapped_address_fallback() {
        let addr: SocketAddr = "198.51.100.9:6000".parse().unwrap();
        let resp = message(MSG_BINDING_SUCCESS, TXID, &[attr(ATTR_MAPPED_ADDRESS, &address_value(addr, None))]);
        assert_eq!(parse_binding_response(&resp), Some((TXID, addr)));
        let v6: SocketAddr = "[2001:db8::9]:7".parse().unwrap();
        let resp = message(MSG_BINDING_SUCCESS, TXID, &[attr(ATTR_MAPPED_ADDRESS, &address_value(v6, None))]);
        assert_eq!(parse_binding_response(&resp), Some((TXID, v6)));
    }

    #[test]
    fn xor_wins_over_mapped() {
        let plain: SocketAddr = "10.0.0.1:1".parse().unwrap();
        let real: SocketAddr = "203.0.113.5:2222".parse().unwrap();
        let resp = message(
            MSG_BINDING_SUCCESS,
            TXID,
            &[attr(ATTR_MAPPED_ADDRESS, &address_value(plain, None)), attr(ATTR_XOR_MAPPED_ADDRESS, &address_value(real, Some(TXID)))],
        );
        assert_eq!(parse_binding_response(&resp), Some((TXID, real)));
    }

    #[test]
    fn unknown_attributes_are_skipped() {
        let addr: SocketAddr = "203.0.113.7:5000".parse().unwrap();
        let resp = message(
            MSG_BINDING_SUCCESS,
            TXID,
            &[
                attr(0x8022, b"sekiro"),   // SOFTWARE-like, 6 bytes, padded
                attr(0x0006, b"x"),        // 1 byte, padded to 4
                attr(ATTR_XOR_MAPPED_ADDRESS, &address_value(addr, Some(TXID))),
                attr(0x8028, &[0u8; 4]),
            ],
        );
        assert_eq!(parse_binding_response(&resp), Some((TXID, addr)));
    }

    #[test]
    fn other_message_types_are_not_answers() {
        let addr: SocketAddr = "203.0.113.7:5000".parse().unwrap();
        let err = message(0x0111, TXID, &[attr(ATTR_XOR_MAPPED_ADDRESS, &address_value(addr, Some(TXID)))]);
        assert_eq!(parse_binding_response(&err), None);
        assert_eq!(parse_binding_response(&stun_request(TXID)), None);
        // unknown address family
        let weird = message(MSG_BINDING_SUCCESS, TXID, &[attr(ATTR_XOR_MAPPED_ADDRESS, &[0, 9, 0, 1, 1, 2, 3, 4])]);
        assert_eq!(parse_binding_response(&weird), None);
    }

    #[test]
    fn truncated_and_garbage_input_never_panics() {
        let addr: SocketAddr = "[2001:db8::1]:40000".parse().unwrap();
        let resp = xor_response(TXID, addr);
        for cut in 0..resp.len() {
            assert_eq!(parse_binding_response(&resp[..cut]), None, "cut {cut}");
        }
        // Lying attribute lengths inside a well-formed header.
        let mut lying = resp.clone();
        lying[22] = 0xFF;
        lying[23] = 0xFF;
        assert_eq!(parse_binding_response(&lying), None);
        // Short attribute value.
        let short = message(MSG_BINDING_SUCCESS, TXID, &[attr(ATTR_XOR_MAPPED_ADDRESS, &[0, 2, 0, 1, 1, 2])]);
        assert_eq!(parse_binding_response(&short), None);
        // Pseudo-random bytes, some with a valid header grafted on.
        let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for i in 0..2000 {
            let len = (next() % 80) as usize;
            let mut b: Vec<u8> = (0..len).map(|_| next() as u8).collect();
            if i % 2 == 0 && b.len() >= 20 {
                b[0] = 0x01;
                b[1] = 0x01;
                b[4..8].copy_from_slice(&STUN_COOKIE.to_be_bytes());
                let l = ((b.len() - 20) / 4 * 4) as u16;
                b[2..4].copy_from_slice(&l.to_be_bytes());
            }
            let _ = is_stun(&b);
            let _ = parse_binding_response(&b);
            let _ = is_punch(&b);
        }
    }

    #[test]
    fn game_packets_are_not_stun() {
        let mut p = b"SKCO".to_vec();
        p.extend_from_slice(&[0u8; 40]);
        assert!(!is_stun(&p));
        assert!(!is_punch(&p));
        assert!(!is_stun(&[]));
        assert!(!is_stun(&stun_request(TXID)[..19]));
        // Length not a multiple of 4, or longer than the datagram.
        let mut r = stun_request(TXID).to_vec();
        r[3] = 3;
        r.extend_from_slice(&[0, 0, 0, 0]);
        assert!(!is_stun(&r));
        r[3] = 8;
        assert!(!is_stun(&r));
    }

    #[test]
    fn punch_detection() {
        let p = punch_packet();
        assert_eq!(&p[..4], b"SKPU");
        assert_eq!(&p[4..], &[1, 0, 0, 0]);
        assert!(is_punch(&p));
        assert!(is_punch(b"SKPU"));
        assert!(!is_punch(b"SKP"));
        assert!(!is_punch(b"SKCO1234"));
        assert!(!is_stun(&p));
    }

    #[test]
    fn peer_list_parsing() {
        let (ok, bad) = parse_peer_list("203.0.113.5", 28100);
        assert_eq!(ok, vec!["203.0.113.5:28100".parse::<SocketAddr>().unwrap()]);
        assert!(bad.is_empty());

        let (ok, bad) = parse_peer_list("1.2.3.4:5, [::1]:5;  [2001:db8::2]  2001:db8::3\n9.9.9.9:77", 28100);
        let want: Vec<SocketAddr> =
            ["1.2.3.4:5", "[::1]:5", "[2001:db8::2]:28100", "[2001:db8::3]:28100", "9.9.9.9:77"].iter().map(|s| s.parse().unwrap()).collect();
        assert_eq!(ok, want);
        assert!(bad.is_empty());

        let (ok, bad) = parse_peer_list("junk, 1.2.3.4:99999 ,1.2.3.4:0, 0.0.0.0:5, 5.6.7.8:9 hello:1", 28100);
        assert_eq!(ok, vec!["5.6.7.8:9".parse::<SocketAddr>().unwrap()]);
        assert_eq!(bad, vec!["junk", "1.2.3.4:99999", "1.2.3.4:0", "0.0.0.0:5", "hello:1"]);

        let (ok, bad) = parse_peer_list("", 1);
        assert!(ok.is_empty() && bad.is_empty());
        let (ok, bad) = parse_peer_list("1.2.3.4", 0);
        assert!(ok.is_empty());
        assert_eq!(bad, vec!["1.2.3.4"]);
    }

    #[test]
    fn peer_list_dedupes_and_caps() {
        let (ok, bad) = parse_peer_list("1.1.1.1:1, 1.1.1.1:1;1.1.1.1:2", 5);
        assert_eq!(ok.len(), 2);
        assert!(bad.is_empty());

        let many: Vec<String> = (1..=12).map(|i| format!("10.0.0.{i}:9")).collect();
        let (ok, bad) = parse_peer_list(&many.join(","), 5);
        assert_eq!(ok.len(), MAX_PUNCH_PEERS);
        assert_eq!(bad.len(), 12 - MAX_PUNCH_PEERS);
        assert_eq!(ok[0], "10.0.0.1:9".parse::<SocketAddr>().unwrap());
    }

    // ---- integration with real sockets ----

    /// A STUN server that answers every Binding Request with the request's source address
    /// (port shifted by `port_add`).
    struct FakeStun {
        addr: SocketAddr,
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl FakeStun {
        fn start(ip: &str, port_add: u16) -> FakeStun {
            let sock = UdpSocket::bind((ip, 0)).unwrap();
            sock.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
            let addr = sock.local_addr().unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let flag = stop.clone();
            let thread = std::thread::spawn(move || {
                let mut buf = [0u8; 512];
                while !flag.load(Ordering::Relaxed) {
                    // Timeouts and Windows ConnectionReset both land here; just go round again.
                    let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
                    if n == 20 && is_stun(&buf[..n]) && buf[0] == 0 && buf[1] == 1 {
                        let txid: [u8; 12] = buf[8..20].try_into().unwrap();
                        let mapped = SocketAddr::new(from.ip(), from.port().wrapping_add(port_add));
                        let _ = sock.send_to(&xor_response(txid, mapped), from);
                    }
                }
            });
            FakeStun { addr, stop, thread: Some(thread) }
        }
    }

    impl Drop for FakeStun {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    fn nonblocking_socket() -> UdpSocket {
        let s = UdpSocket::bind("127.0.0.1:0").unwrap();
        s.set_nonblocking(true).unwrap();
        s
    }

    /// One `recv_from`, with ConnectionReset and WouldBlock treated as "nothing".
    fn pump(t: &NatTransport) -> Option<(Vec<u8>, SocketAddr)> {
        let mut buf = [0u8; 1500];
        match t.recv_from(&mut buf) {
            Ok((n, from)) => Some((buf[..n].to_vec(), from)),
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::ConnectionReset) => None,
            Err(e) => panic!("unexpected recv error: {e}"),
        }
    }

    fn wait_until(what: &str, t: &NatTransport, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            while pump(t).is_some() {}
            if done() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("timed out waiting for: {what}");
    }

    #[test]
    fn learns_public_address_from_one_server() {
        let server = FakeStun::start("127.0.0.1", 0);
        let sock = nonblocking_socket();
        let local = sock.local_addr().unwrap();
        let (t, h) = NatTransport::with_resolved(Box::new(sock), vec![server.addr]);
        assert_eq!(h.status(), NatStatus::Querying);
        assert_eq!(h.public_addr(), None);
        wait_until("Found", &t, || matches!(h.status(), NatStatus::Found { .. }));
        assert_eq!(h.status(), NatStatus::Found { public: local, mapping_varies: None });
        assert_eq!(h.public_addr(), Some(local));
        assert_eq!(h.mapping_varies(), None);
        // Once found, more ticks keep it that way.
        for _ in 0..20 {
            pump(&t);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(matches!(h.status(), NatStatus::Found { .. }));
    }

    #[test]
    fn same_mapping_from_two_servers_is_stable() {
        let a = FakeStun::start("127.0.0.1", 0);
        let b = FakeStun::start("127.0.0.2", 0);
        let sock = nonblocking_socket();
        let local = sock.local_addr().unwrap();
        let (t, h) = NatTransport::with_limits(Box::new(sock), vec![a.addr, b.addr], Duration::from_millis(20), 6);
        wait_until("two answers", &t, || h.mapping_varies().is_some());
        assert_eq!(h.mapping_varies(), Some(false));
        assert_eq!(h.status(), NatStatus::Found { public: local, mapping_varies: Some(false) });
    }

    #[test]
    fn different_mapping_from_two_servers_is_symmetric() {
        let a = FakeStun::start("127.0.0.1", 0);
        let b = FakeStun::start("127.0.0.2", 1);
        let sock = nonblocking_socket();
        let local = sock.local_addr().unwrap();
        let (t, h) = NatTransport::with_limits(Box::new(sock), vec![a.addr, b.addr], Duration::from_millis(20), 6);
        wait_until("two answers", &t, || h.mapping_varies().is_some());
        assert_eq!(h.mapping_varies(), Some(true));
        // The first answer stays the public address.
        assert_eq!(h.public_addr(), Some(local));
        assert!(matches!(h.status(), NatStatus::Found { mapping_varies: Some(true), .. }));
    }

    #[test]
    fn unresponsive_server_ends_in_failed() {
        let dead = UdpSocket::bind("127.0.0.1:0").unwrap();
        let dead_addr = dead.local_addr().unwrap();
        let (t, h) = NatTransport::with_limits(Box::new(nonblocking_socket()), vec![dead_addr], Duration::from_millis(20), 3);
        assert_eq!(h.status(), NatStatus::Querying);
        wait_until("Failed", &t, || matches!(h.status(), NatStatus::Failed(_)));
        // Exactly max_sends requests reached the dead server.
        dead.set_nonblocking(true).unwrap();
        let mut got = 0;
        let mut buf = [0u8; 64];
        while let Ok((n, _)) = dead.recv_from(&mut buf) {
            assert!(is_stun(&buf[..n]));
            got += 1;
        }
        assert_eq!(got, 3);
        assert_eq!(h.public_addr(), None);
    }

    #[test]
    fn no_servers_means_disabled() {
        let (t, h) = NatTransport::new(Box::new(nonblocking_socket()), &[]);
        assert_eq!(h.status(), NatStatus::Disabled);
        let (_t2, h2) = NatTransport::with_resolved(Box::new(nonblocking_socket()), vec![]);
        assert_eq!(h2.status(), NatStatus::Disabled);
        assert!(pump(&t).is_none());
        assert_eq!(h.status(), NatStatus::Disabled);
    }

    #[test]
    fn dns_thread_resolves_numeric_servers() {
        let server = FakeStun::start("127.0.0.1", 0);
        let sock = nonblocking_socket();
        let local = sock.local_addr().unwrap();
        // The duplicate and the IPv6 entry must be dropped for an IPv4 socket.
        let names = vec![server.addr.to_string(), server.addr.to_string(), "[::1]:3478".to_string()];
        let (t, h) = NatTransport::new(Box::new(sock), &names);
        assert!(matches!(h.status(), NatStatus::Resolving | NatStatus::Querying | NatStatus::Found { .. }));
        wait_until("Found", &t, || matches!(h.status(), NatStatus::Found { .. }));
        assert_eq!(h.public_addr(), Some(local));
    }

    #[test]
    fn unresolvable_name_fails() {
        let (t, h) = NatTransport::new(Box::new(nonblocking_socket()), &["nonexistent.invalid:3478".to_string()]);
        wait_until("Failed", &t, || matches!(h.status(), NatStatus::Failed(_)));
    }

    #[test]
    fn punch_is_consumed_and_remembered_game_packets_pass() {
        let sa = nonblocking_socket();
        let sb = nonblocking_socket();
        let a_addr = sa.local_addr().unwrap();
        let b_addr = sb.local_addr().unwrap();
        let (a, ha) = NatTransport::with_resolved(Box::new(sa), vec![]);
        let (b, hb) = NatTransport::with_resolved(Box::new(sb), vec![]);
        ha.set_punch_peers(vec![b_addr, b_addr]);
        assert_eq!(ha.punch_peers(), vec![b_addr]);

        let deadline = Instant::now() + Duration::from_secs(5);
        while hb.heard_punch_from().is_empty() {
            assert!(Instant::now() < deadline, "punch never arrived");
            assert!(pump(&a).is_none());
            assert!(pump(&b).is_none(), "punch packet leaked to the caller");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(hb.heard_punch_from(), vec![a_addr]);

        let payload = b"SKCO\x01\x02\x03 hello";
        a.send_to(payload, b_addr).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            assert!(Instant::now() < deadline, "game packet never arrived");
            if let Some((data, from)) = pump(&b) {
                assert_eq!(data, payload);
                assert_eq!(from, a_addr);
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(hb.heard_punch_from(), vec![a_addr]);
    }

    #[test]
    fn punch_peers_are_replaced_and_capped() {
        let (_t, h) = NatTransport::with_resolved(Box::new(nonblocking_socket()), vec![]);
        let many: Vec<SocketAddr> = (1..=12).map(|i| format!("10.0.0.{i}:9").parse().unwrap()).collect();
        h.set_punch_peers(many.clone());
        assert_eq!(h.punch_peers(), many[..MAX_PUNCH_PEERS].to_vec());
        h.set_punch_peers(vec![many[10]]);
        assert_eq!(h.punch_peers(), vec![many[10]]);
        h.set_punch_peers(vec![]);
        assert!(h.punch_peers().is_empty());
    }

    #[test]
    fn stun_lookalike_from_a_stranger_passes_through() {
        let sa = nonblocking_socket();
        let sb = nonblocking_socket();
        let a_addr = sa.local_addr().unwrap();
        let b_addr = sb.local_addr().unwrap();
        let server = FakeStun::start("127.0.0.1", 0);
        let (b, _hb) = NatTransport::with_resolved(Box::new(sb), vec![server.addr]);
        let fake = xor_response(TXID, "1.2.3.4:5".parse().unwrap());
        sa.send_to(&fake, b_addr).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            assert!(Instant::now() < deadline, "datagram never arrived");
            if let Some((data, from)) = pump(&b) {
                assert_eq!(data, fake);
                assert_eq!(from, a_addr);
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn dropping_the_transport_frees_the_port() {
        let probe = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        let sock = UdpSocket::bind(("127.0.0.1", port)).unwrap();
        sock.set_nonblocking(true).unwrap();
        let (t, h) = NatTransport::with_resolved(Box::new(sock), vec!["127.0.0.1:9".parse().unwrap()]);
        drop(t);
        let again = UdpSocket::bind(("127.0.0.1", port)).expect("port still held after dropping the transport");
        drop(again);

        // Same while the DNS thread is (probably) still looking up a name.
        let sock = UdpSocket::bind(("127.0.0.1", port)).unwrap();
        sock.set_nonblocking(true).unwrap();
        let (t, h2) = NatTransport::new(Box::new(sock), &["nonexistent.invalid:3478".to_string()]);
        drop(t);
        let again = UdpSocket::bind(("127.0.0.1", port)).expect("port still held while DNS runs");
        drop(again);
        // Handles outlive the transport.
        let _ = (h.status(), h2.status());
    }

    /// The whole co-op handshake (Hello, Welcome, heartbeats) works through the NAT layer on
    /// both sides, with the host punching toward the joiner the whole time.
    #[test]
    fn sessions_connect_through_nat_transports() {
        use crate::session::{Role, Session, State};
        let host_sock = nonblocking_socket();
        let host_addr = host_sock.local_addr().unwrap();
        let join_sock = nonblocking_socket();
        let join_addr = join_sock.local_addr().unwrap();
        let (host_t, host_nat) = NatTransport::new(Box::new(host_sock), &[]);
        let (join_t, join_nat) = NatTransport::new(Box::new(join_sock), &[]);
        host_nat.set_punch_peers(vec![join_addr]);
        let mut host = Session::with_transport(Box::new(host_t), Role::Host, "pw", "host");
        let mut join = Session::with_transport(Box::new(join_t), Role::Client { host: host_addr }, "pw", "joiner");
        host.set_uid(1);
        join.set_uid(2);
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !(host.state() == State::Connected && join.state() == State::Connected) {
            let now = Instant::now();
            host.poll(now);
            join.poll(now);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(host.state(), State::Connected);
        assert_eq!(join.state(), State::Connected);
        assert_eq!(join_nat.heard_punch_from(), vec![host_addr]);
        assert_eq!(host_nat.status(), NatStatus::Disabled);
    }

    /// Live check against the real default STUN servers (needs internet; run with --ignored).
    #[test]
    #[ignore]
    fn live_default_stun_servers_answer() {
        let sock = UdpSocket::bind("0.0.0.0:0").unwrap();
        sock.set_nonblocking(true).unwrap();
        let servers: Vec<String> = DEFAULT_STUN_SERVERS.iter().map(|s| (*s).to_owned()).collect();
        let (t, h) = NatTransport::new(Box::new(sock), &servers);
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline && h.mapping_varies().is_none() {
            let _ = pump(&t);
            std::thread::sleep(Duration::from_millis(10));
        }
        let status = h.status();
        assert!(matches!(status, NatStatus::Found { .. }), "{status:?}");
        // Only the shape is printed: the address itself is private.
        let public = h.public_addr().unwrap();
        println!("live STUN: found an {} address, mapping_varies = {:?}", if public.is_ipv4() { "IPv4" } else { "IPv6" }, h.mapping_varies());
    }
}
