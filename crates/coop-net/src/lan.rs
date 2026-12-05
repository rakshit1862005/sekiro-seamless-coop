//! Same-network play (`transport = lan`): a joiner finds the host's world by broadcast,
//! nothing is typed and nothing goes to the internet.
//!
//! The host wraps the session socket in a `LanHost`. A joiner runs a `LanSeeker`: its own
//! short-lived socket sends a small query ("SKLQ") to 255.255.255.255, to every interface's
//! directed broadcast and to 127.0.0.1 (a host on the same PC) on the game port. A host whose
//! password hash matches answers by unicast ("SKLA") with the port of its session socket and
//! its name; the joiner then connects to `sender ip : answer port`. The password is never sent,
//! only a 64-bit hash, so a host with another password stays invisible. `LanHost` consumes
//! these packets inside `recv_from`; every other datagram (all real game packets start with
//! "SKCO") is passed through unchanged. Nothing here blocks.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::transport::Datagram;

/// First four bytes of a query packet.
pub const QUERY_MAGIC: [u8; 4] = *b"SKLQ";
/// First four bytes of an answer packet.
pub const ANSWER_MAGIC: [u8; 4] = *b"SKLA";
/// Protocol version byte after the magic.
pub const LAN_VERSION: u8 = 1;
/// Pause between two rounds of queries.
pub const QUERY_EVERY: Duration = Duration::from_millis(500);
/// Longest host name carried in an answer, in UTF-8 bytes.
pub const MAX_NAME_BYTES: usize = 32;
/// After the first answer from a link-local (169.254/16) or loopback address, a joiner waits this
/// long for an answer from an ordinary LAN address before settling for it: a PC with a cable-less
/// or virtual adapter also hears the host through that adapter, at an address another PC may not
/// reach (seen live: 169.254.x.x next to 192.168.1.x).
pub const ANSWER_GRACE: Duration = Duration::from_millis(150);

/// Most targets `broadcast_targets` returns.
const MAX_TARGETS: usize = 16;
/// Length of a query packet.
const QUERY_LEN: usize = 17;
/// Length of an answer packet without the name.
const ANSWER_HEADER_LEN: usize = 20;
/// Largest datagram the seeker reads.
const RECV_BUF: usize = 512;
/// Most datagrams one `poll` reads (a flood must not stall the frame).
const MAX_DRAIN: usize = 256;

/// The key both sides compare instead of the password: FNV-1a 64 over `b"sekiro-coop-lan\0"`
/// followed by the password bytes. Never 0 (a 0 result becomes 1).
pub fn lan_key(password: &str) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut h = OFFSET_BASIS;
    for &b in b"sekiro-coop-lan\0".iter().chain(password.as_bytes()) {
        h ^= u64::from(b);
        h = h.wrapping_mul(PRIME);
    }
    if h == 0 { 1 } else { h }
}

/// A query: "SKLQ", version, key (u64 LE), nonce (u32 LE). 17 bytes.
pub fn encode_query(key: u64, nonce: u32) -> [u8; 17] {
    let mut p = [0u8; QUERY_LEN];
    p[..4].copy_from_slice(&QUERY_MAGIC);
    p[4] = LAN_VERSION;
    p[5..13].copy_from_slice(&key.to_le_bytes());
    p[13..17].copy_from_slice(&nonce.to_le_bytes());
    p
}

/// The key and nonce of a query. `None` unless the magic and version match and at least 17
/// bytes are present. Never panics.
pub fn decode_query(buf: &[u8]) -> Option<(u64, u32)> {
    if buf.len() < QUERY_LEN || buf[..4] != QUERY_MAGIC || buf[4] != LAN_VERSION {
        return None;
    }
    let key = u64::from_le_bytes(buf[5..13].try_into().ok()?);
    let nonce = u32::from_le_bytes(buf[13..17].try_into().ok()?);
    Some((key, nonce))
}

/// An answer: "SKLA", version, key (u64 LE), nonce (u32 LE), port (u16 LE), name length (u8)
/// and the name in UTF-8. The name is cut to at most `MAX_NAME_BYTES` bytes at a character
/// boundary.
pub fn encode_answer(key: u64, nonce: u32, port: u16, name: &str) -> Vec<u8> {
    let mut end = name.len().min(MAX_NAME_BYTES);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    let name = &name.as_bytes()[..end];
    let mut p = Vec::with_capacity(ANSWER_HEADER_LEN + name.len());
    p.extend_from_slice(&ANSWER_MAGIC);
    p.push(LAN_VERSION);
    p.extend_from_slice(&key.to_le_bytes());
    p.extend_from_slice(&nonce.to_le_bytes());
    p.extend_from_slice(&port.to_le_bytes());
    p.push(name.len() as u8);
    p.extend_from_slice(name);
    p
}

/// A decoded answer packet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    /// The host's `lan_key`.
    pub key: u64,
    /// The nonce of the query this answers.
    pub nonce: u32,
    /// The UDP port of the host's session socket.
    pub port: u16,
    /// The host's name (invalid UTF-8 is replaced).
    pub name: String,
}

/// Parse an answer. `None` when the magic or version is wrong, the packet is shorter than its
/// header and name, or the name length exceeds `MAX_NAME_BYTES`. Never panics.
pub fn decode_answer(buf: &[u8]) -> Option<Answer> {
    if buf.len() < ANSWER_HEADER_LEN || buf[..4] != ANSWER_MAGIC || buf[4] != LAN_VERSION {
        return None;
    }
    let key = u64::from_le_bytes(buf[5..13].try_into().ok()?);
    let nonce = u32::from_le_bytes(buf[13..17].try_into().ok()?);
    let port = u16::from_le_bytes(buf[17..19].try_into().ok()?);
    let name_len = usize::from(buf[19]);
    if name_len > MAX_NAME_BYTES {
        return None;
    }
    let name = buf.get(ANSWER_HEADER_LEN..ANSWER_HEADER_LEN + name_len)?;
    Some(Answer { key, nonce, port, name: String::from_utf8_lossy(name).into_owned() })
}

/// True for anything starting with "SKLQ" or "SKLA" (consumed by `LanHost`, never game data).
pub fn is_lan_packet(buf: &[u8]) -> bool {
    buf.len() >= 4 && (buf[..4] == QUERY_MAGIC || buf[..4] == ANSWER_MAGIC)
}

/// This PC's IPv4 interfaces as (address, netmask), from `GetIpAddrTable` (iphlpapi). Skips
/// 127.0.0.0/8 and 0.0.0.0. Empty on non-Windows targets or when the call fails.
pub fn local_ipv4s() -> Vec<(Ipv4Addr, Ipv4Addr)> {
    #[cfg(windows)]
    {
        windows_ipv4s()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[cfg(windows)]
#[link(name = "iphlpapi")]
unsafe extern "system" {
    /// `ULONG GetIpAddrTable(PMIB_IPADDRTABLE, PULONG, BOOL)`.
    fn GetIpAddrTable(table: *mut u8, size: *mut u32, order: i32) -> u32;
}

/// `MIB_IPADDRTABLE`: `DWORD dwNumEntries` followed by `dwNumEntries` rows.
#[cfg(windows)]
const TABLE_HEADER_LEN: usize = 4;
/// `MIB_IPADDRROW`: dwAddr, dwIndex, dwMask, dwBCastAddr, dwReasmSize (five DWORDs) and
/// unused1, wType (two WORDs) = 24 bytes. dwAddr and dwMask hold the octets in memory order
/// (network byte order), so `to_le_bytes()` of the DWORD is the dotted address.
#[cfg(windows)]
const ROW_LEN: usize = 24;
#[cfg(windows)]
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

#[cfg(windows)]
fn windows_ipv4s() -> Vec<(Ipv4Addr, Ipv4Addr)> {
    // The table can grow between the size query and the fetch, so retry a few times.
    let mut size: u32 = 0;
    let mut words: Vec<u32> = Vec::new();
    let mut ok = false;
    for _ in 0..4 {
        let ptr = if words.is_empty() { std::ptr::null_mut() } else { words.as_mut_ptr().cast::<u8>() };
        // SAFETY: `ptr` is null with size 0 (a size query) or points to a writable buffer of
        // at least `size` bytes (`words` was sized from the size the API itself reported).
        let rc = unsafe { GetIpAddrTable(ptr, &mut size, 0) };
        if rc == 0 && !words.is_empty() {
            ok = true;
            break;
        }
        if rc != 0 && rc != ERROR_INSUFFICIENT_BUFFER {
            return Vec::new();
        }
        words = vec![0u32; (size as usize).div_ceil(4).max(1)];
    }
    if !ok {
        return Vec::new();
    }
    // SAFETY: `words` owns at least `size` initialised bytes (u32 -> u8 view has no alignment need).
    let bytes = unsafe { std::slice::from_raw_parts(words.as_ptr().cast::<u8>(), (size as usize).min(words.len() * 4)) };
    parse_ip_table(bytes)
}

/// Rows of a `MIB_IPADDRTABLE` image, bounds-checked against the buffer.
#[cfg(windows)]
fn parse_ip_table(bytes: &[u8]) -> Vec<(Ipv4Addr, Ipv4Addr)> {
    let mut out = Vec::new();
    let Some(count) = bytes.get(..TABLE_HEADER_LEN).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes) else {
        return out;
    };
    for i in 0..count as usize {
        let off = TABLE_HEADER_LEN + i * ROW_LEN;
        let Some(row) = bytes.get(off..off + ROW_LEN) else { break };
        let addr = Ipv4Addr::new(row[0], row[1], row[2], row[3]);
        let mask = Ipv4Addr::new(row[8], row[9], row[10], row[11]);
        if addr.is_loopback() || addr.is_unspecified() {
            continue;
        }
        out.push((addr, mask));
    }
    out
}

/// Where a joiner sends its query on `port`: 255.255.255.255, each interface's directed
/// broadcast (`addr | !mask`, except for masks 255.255.255.255 and 255.255.255.254) and
/// 127.0.0.1 (a host on the same PC). Deduplicated, at most 16, loopback always last.
pub fn broadcast_targets(port: u16) -> Vec<SocketAddr> {
    let mut out = vec![SocketAddr::new(Ipv4Addr::BROADCAST.into(), port)];
    let loopback = SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port);
    for (addr, mask) in local_ipv4s() {
        let mask = u32::from(mask);
        if mask >= 0xFFFF_FFFE {
            continue;
        }
        let target = SocketAddr::new(Ipv4Addr::from(u32::from(addr) | !mask).into(), port);
        if out.len() < MAX_TARGETS - 1 && !out.contains(&target) && target != loopback {
            out.push(target);
        }
    }
    out.push(loopback);
    out
}

/// A fresh query nonce. std has no random source, so this mixes the per-process random
/// hasher keys with the clock and a counter.
fn new_nonce() -> u32 {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    let mut h = RandomState::new().build_hasher();
    h.write_u64(count);
    h.write_u64(nanos);
    let v = h.finish();
    (v ^ (v >> 32)) as u32
}

/// How many queries a `LanHost` has handled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LanStats {
    /// Queries with our key that were answered.
    pub answered: u32,
    /// Queries with another key (another password) that were ignored.
    pub other_key: u32,
}

#[derive(Debug, Default)]
struct StatsCells {
    answered: AtomicU32,
    other_key: AtomicU32,
}

/// A cheap clone of a `LanHost`'s counters that stays usable after the transport is boxed.
#[derive(Clone, Debug, Default)]
pub struct LanStatsHandle(Arc<StatsCells>);

impl LanStatsHandle {
    /// The counters right now.
    pub fn get(&self) -> LanStats {
        LanStats { answered: self.0.answered.load(Ordering::Relaxed), other_key: self.0.other_key.load(Ordering::Relaxed) }
    }
}

/// Host side: wraps the session's socket. A query with our key is answered by unicast to its
/// sender (our name and the session's port) and consumed; a query with another key is
/// consumed silently (a host with another password stays invisible); any answer packet is
/// consumed; everything else passes through unchanged. Errors other than `WouldBlock` are
/// returned as they are (including `ConnectionReset`).
pub struct LanHost {
    inner: Box<dyn Datagram + Send>,
    key: u64,
    name: String,
    stats: LanStatsHandle,
}

impl LanHost {
    /// Wrap `inner`; `password` is the room password ("" for none), `name` is shown to joiners.
    pub fn new(inner: Box<dyn Datagram + Send>, password: &str, name: &str) -> Self {
        LanHost { inner, key: lan_key(password), name: name.to_string(), stats: LanStatsHandle::default() }
    }

    /// Queries answered so far (with our key) and ignored (other key).
    pub fn stats(&self) -> LanStats {
        self.stats.get()
    }

    /// A clone of the counters the caller keeps after boxing the transport.
    pub fn stats_handle(&self) -> LanStatsHandle {
        self.stats.clone()
    }

    fn answer(&self, nonce: u32, to: SocketAddr) {
        let Ok(local) = self.inner.local_addr() else { return };
        let packet = encode_answer(self.key, nonce, local.port(), &self.name);
        if self.inner.send_to(&packet, to).is_ok() {
            self.stats.0.answered.fetch_add(1, Ordering::Relaxed);
        }
    }
}

impl Datagram for LanHost {
    fn send_to(&self, buf: &[u8], to: SocketAddr) -> io::Result<usize> {
        self.inner.send_to(buf, to)
    }

    fn recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        loop {
            let (n, from) = self.inner.recv_from(buf)?;
            let packet = &buf[..n.min(buf.len())];
            if !is_lan_packet(packet) {
                return Ok((n, from));
            }
            match decode_query(packet) {
                Some((key, nonce)) if key == self.key => self.answer(nonce, from),
                Some(_) => {
                    self.stats.0.other_key.fetch_add(1, Ordering::Relaxed);
                }
                // an answer (another seeker's host) or a malformed LAN packet: dropped
                None => {}
            }
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.inner.local_addr()
    }
}

/// A host found by a `LanSeeker`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// Where to connect: the answer's sender IP and the port it announced.
    pub host: SocketAddr,
    /// The host's name.
    pub name: String,
}

/// Joiner side: its own short-lived socket (bound 0.0.0.0:0, non-blocking, broadcast on).
pub struct LanSeeker {
    sock: UdpSocket,
    key: u64,
    nonce: u32,
    targets: Vec<SocketAddr>,
    last_query: Option<Instant>,
    /// The best answer so far (`address_rank`, then the lowest address) and when the first came.
    best: Option<Found>,
    first_answer: Option<Instant>,
}

/// How good a host address is to connect to: 0 = an ordinary LAN (or other) address,
/// 1 = link-local (169.254/16, fe80::/10), 2 = loopback (only this PC).
pub fn address_rank(ip: IpAddr) -> u8 {
    match ip {
        IpAddr::V4(v4) if v4.is_loopback() => 2,
        IpAddr::V6(v6) if v6.is_loopback() => 2,
        IpAddr::V4(v4) if v4.is_link_local() => 1,
        IpAddr::V6(v6) if (v6.segments()[0] & 0xffc0) == 0xfe80 => 1,
        _ => 0,
    }
}

/// True when `a` is a better host address than `b` (lower rank, then the lower address).
fn better(a: SocketAddr, b: SocketAddr) -> bool {
    (address_rank(a.ip()), a) < (address_rank(b.ip()), b)
}

impl LanSeeker {
    /// `port` is the game port hosts listen on (`udp_port`); `extra` targets (for example a
    /// typed address) are added to `broadcast_targets(port)`.
    pub fn new(password: &str, port: u16, extra: &[SocketAddr]) -> io::Result<Self> {
        let mut targets = broadcast_targets(port);
        for &t in extra {
            if !targets.contains(&t) {
                targets.push(t);
            }
        }
        Self::with_targets(password, targets)
    }

    fn with_targets(password: &str, targets: Vec<SocketAddr>) -> io::Result<Self> {
        let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        sock.set_nonblocking(true)?;
        sock.set_broadcast(true)?;
        Ok(LanSeeker { sock, key: lan_key(password), nonce: new_nonce(), targets, last_query: None, best: None, first_answer: None })
    }

    /// Every address a query is sent to.
    pub fn targets(&self) -> &[SocketAddr] {
        &self.targets
    }

    /// The seeker's own socket address (answers come back here).
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.sock.local_addr()
    }

    /// Call every frame: sends a query to every target when `QUERY_EVERY` has passed (per-target
    /// send errors are ignored), then drains the socket (`ConnectionReset` is skipped). Returns
    /// the host whose answer carries our key and nonce, at `sender ip : answer port`: an
    /// ordinary address at once, a link-local or loopback one only after `ANSWER_GRACE` without
    /// a better one. Several answers: the lowest `address_rank`, then the lowest address.
    pub fn poll(&mut self, now: Instant) -> Option<Found> {
        if self.last_query.is_none_or(|t| now.saturating_duration_since(t) >= QUERY_EVERY) {
            let query = encode_query(self.key, self.nonce);
            for target in &self.targets {
                let _ = self.sock.send_to(&query, target);
            }
            self.last_query = Some(now);
        }
        let mut buf = [0u8; RECV_BUF];
        for _ in 0..MAX_DRAIN {
            match self.sock.recv_from(&mut buf) {
                Ok((n, from)) => {
                    let Some(answer) = decode_answer(&buf[..n]) else { continue };
                    if answer.key != self.key || answer.nonce != self.nonce || answer.port == 0 {
                        continue;
                    }
                    let host = SocketAddr::new(from.ip(), answer.port);
                    if self.best.as_ref().is_none_or(|b| better(host, b.host)) {
                        self.best = Some(Found { host, name: answer.name });
                    }
                    self.first_answer.get_or_insert(now);
                }
                Err(e) if e.kind() == io::ErrorKind::ConnectionReset => continue,
                Err(_) => break,
            }
        }
        let settled = match (&self.best, self.first_answer) {
            (Some(b), _) if address_rank(b.host.ip()) == 0 => true,
            (Some(_), Some(t)) => now.saturating_duration_since(t) >= ANSWER_GRACE,
            _ => false,
        };
        if settled { self.best.take() } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The whole LAN join: a host session behind `LanHost`, a joiner that knows nothing but the
    /// password finds it with `LanSeeker` and then connects a normal client session to it.
    #[test]
    fn discovery_leads_to_a_connected_session() {
        use crate::session::{Role, Session, State};
        let host_sock = sock(LOOPBACK);
        let host_addr = host_sock.local_addr().unwrap();
        let lan_host = LanHost::new(Box::new(host_sock), "susi", "Host Wolf");
        let stats = lan_host.stats_handle();
        let mut host = Session::with_transport(Box::new(lan_host), Role::Host, "susi", "Host Wolf");
        let mut seeker = LanSeeker::with_targets("susi", vec![host_addr]).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut found = None;
        while found.is_none() && Instant::now() < deadline {
            let now = Instant::now();
            host.poll(now);
            found = seeker.poll(now);
            std::thread::sleep(Duration::from_millis(5));
        }
        let found = found.expect("the joiner found the host");
        assert_eq!(found, Found { host: host_addr, name: "Host Wolf".into() });
        assert_eq!(stats.get().answered, 1);
        let mut join = Session::new(SocketAddr::new(LOOPBACK.into(), 0), Role::Client { host: found.host }, "susi", "Joiner").unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !(host.state() == State::Connected && join.state() == State::Connected) {
            let now = Instant::now();
            host.poll(now);
            join.poll(now);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(host.state(), State::Connected);
        assert_eq!(join.state(), State::Connected);
    }

    #[test]
    fn real_lan_addresses_beat_link_local_and_loopback() {
        let at = |ip: &str| SocketAddr::new(ip.parse().unwrap(), 28100);
        assert_eq!(address_rank("192.168.1.15".parse().unwrap()), 0);
        assert_eq!(address_rank("10.0.0.2".parse().unwrap()), 0);
        assert_eq!(address_rank("169.254.83.107".parse().unwrap()), 1);
        assert_eq!(address_rank("127.0.0.1".parse().unwrap()), 2);
        assert_eq!(address_rank("fe80::1".parse().unwrap()), 1);
        // The live case: the host heard through a link-local adapter and the real LAN.
        assert!(better(at("192.168.1.15"), at("169.254.83.107")));
        assert!(!better(at("169.254.83.107"), at("192.168.1.15")));
        assert!(better(at("169.254.83.107"), at("127.0.0.1")));
        assert!(better(at("10.0.0.2"), at("192.168.1.15")), "same rank: lower address");
    }

    const LOOPBACK: Ipv4Addr = Ipv4Addr::LOCALHOST;

    fn plain_fnv(password: &str) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for &b in password.as_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h
    }

    fn sock(addr: Ipv4Addr) -> UdpSocket {
        let s = UdpSocket::bind((addr, 0)).unwrap();
        s.set_nonblocking(true).unwrap();
        s
    }

    fn pump(host: &LanHost, buf: &mut [u8]) -> Option<(usize, SocketAddr)> {
        match host.recv_from(buf) {
            Ok(r) => Some(r),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => None,
            Err(e) => panic!("recv_from: {e}"),
        }
    }

    /// Pump `host` and read `client` for up to `wait`; returns the first datagram the client got.
    fn exchange(host: &LanHost, client: &UdpSocket, wait: Duration) -> Option<Vec<u8>> {
        let deadline = Instant::now() + wait;
        let mut hb = [0u8; 1500];
        let mut cb = [0u8; 1500];
        while Instant::now() < deadline {
            assert!(pump(host, &mut hb).is_none(), "a LAN packet reached the session");
            if let Ok((n, _)) = client.recv_from(&mut cb) {
                return Some(cb[..n].to_vec());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }

    fn lan_host(password: &str, name: &str) -> (LanHost, SocketAddr) {
        let s = sock(LOOPBACK);
        let addr = s.local_addr().unwrap();
        (LanHost::new(Box::new(s), password, name), addr)
    }

    #[test]
    fn key_is_deterministic_and_nonzero() {
        assert_eq!(lan_key("abc"), lan_key("abc"));
        assert_ne!(lan_key("abc"), lan_key("abd"));
        assert_ne!(lan_key(""), lan_key("a"));
        for pw in ["", "a", "abc", "hunter2", "ünïcödé", "x".repeat(300).as_str()] {
            assert_ne!(lan_key(pw), 0);
            assert_ne!(lan_key(pw), plain_fnv(pw), "salt must change the hash for {pw:?}");
        }
    }

    #[test]
    fn query_round_trip_and_length() {
        let p = encode_query(0x0123_4567_89ab_cdef, 0xdead_beef);
        assert_eq!(p.len(), 17);
        assert_eq!(&p[..4], b"SKLQ");
        assert_eq!(p[4], LAN_VERSION);
        assert_eq!(decode_query(&p), Some((0x0123_4567_89ab_cdef, 0xdead_beef)));
        // trailing bytes are fine, a wrong version or magic is not
        let mut longer = p.to_vec();
        longer.push(0);
        assert!(decode_query(&longer).is_some());
        let mut bad = p;
        bad[4] = LAN_VERSION + 1;
        assert!(decode_query(&bad).is_none());
        let mut bad = p;
        bad[0] = b'X';
        assert!(decode_query(&bad).is_none());
    }

    #[test]
    fn answer_round_trip() {
        let p = encode_answer(42, 7, 27015, "Wolf");
        assert_eq!(p.len(), 20 + 4);
        assert_eq!(&p[..4], b"SKLA");
        assert_eq!(decode_answer(&p), Some(Answer { key: 42, nonce: 7, port: 27015, name: "Wolf".into() }));
        let empty = encode_answer(1, 2, 3, "");
        assert_eq!(empty.len(), 20);
        assert_eq!(decode_answer(&empty).unwrap().name, "");
        // a query is not an answer and vice versa
        assert!(decode_answer(&encode_query(1, 2)).is_none());
        assert!(decode_query(&p).is_none());
    }

    #[test]
    fn answer_name_is_cut_at_a_char_boundary() {
        // 2-byte chars: 20 of them = 40 bytes -> 16 chars = 32 bytes
        let name = "é".repeat(20);
        let a = decode_answer(&encode_answer(1, 2, 3, &name)).unwrap();
        assert_eq!(a.name, "é".repeat(16));
        // 3-byte chars: 11 chars = 33 bytes -> 10 chars = 30 bytes
        let name = "日".repeat(11);
        let p = encode_answer(1, 2, 3, &name);
        assert_eq!(p.len(), 20 + 30);
        assert_eq!(decode_answer(&p).unwrap().name, "日".repeat(10));
        // 4-byte emoji after one ASCII byte: 1 + 4*8 = 33 bytes -> 1 + 4*7 = 29
        let name = format!("a{}", "😀".repeat(8));
        let a = decode_answer(&encode_answer(1, 2, 3, &name)).unwrap();
        assert_eq!(a.name, format!("a{}", "😀".repeat(7)));
        // exactly 32 ASCII bytes stay whole
        let name = "n".repeat(32);
        assert_eq!(decode_answer(&encode_answer(1, 2, 3, &name)).unwrap().name, name);
    }

    #[test]
    fn invalid_utf8_name_is_lossy() {
        let mut p = encode_answer(1, 2, 3, "abcd");
        p[22] = 0xff;
        let a = decode_answer(&p).unwrap();
        assert!(a.name.starts_with("ab"));
        assert!(a.name.contains('\u{fffd}'));
    }

    #[test]
    fn truncated_and_garbage_input_never_panics() {
        let q = encode_query(9, 9);
        let a = encode_answer(9, 9, 9, "some name");
        for len in 0..=q.len() {
            let r = decode_query(&q[..len]);
            assert_eq!(r.is_some(), len == q.len());
            let _ = decode_answer(&q[..len]);
            let _ = is_lan_packet(&q[..len]);
        }
        for len in 0..=a.len() {
            let r = decode_answer(&a[..len]);
            assert_eq!(r.is_some(), len == a.len(), "len {len}");
            let _ = decode_query(&a[..len]);
        }
        // an answer claiming a longer name than it carries, or than allowed
        let mut lying = encode_answer(1, 2, 3, "ab");
        lying[19] = 30;
        assert!(decode_answer(&lying).is_none());
        lying[19] = 255;
        assert!(decode_answer(&lying).is_none());
        // pseudo-random bytes, half of them with a valid magic
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        for i in 0..4000 {
            let len = (i % 64) as usize;
            let mut buf = vec![0u8; len];
            for b in buf.iter_mut() {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                *b = x as u8;
            }
            if i % 2 == 0 && len >= 5 {
                buf[..4].copy_from_slice(if i % 4 == 0 { &QUERY_MAGIC } else { &ANSWER_MAGIC });
                buf[4] = LAN_VERSION;
            }
            let _ = decode_query(&buf);
            let _ = decode_answer(&buf);
            let _ = is_lan_packet(&buf);
        }
    }

    #[test]
    fn lan_packet_detection() {
        assert!(is_lan_packet(&encode_query(1, 1)));
        assert!(is_lan_packet(&encode_answer(1, 1, 1, "")));
        assert!(is_lan_packet(b"SKLQ"));
        assert!(!is_lan_packet(b"SKL"));
        assert!(!is_lan_packet(b"SKCO\x01\x02\x03\x04"));
        assert!(!is_lan_packet(b"SKPU\x01"));
        assert!(!is_lan_packet(&[]));
    }

    #[test]
    fn host_answers_a_query_with_our_key() {
        let (host, host_addr) = lan_host("pw", "Host One");
        let client = sock(LOOPBACK);
        client.send_to(&encode_query(lan_key("pw"), 77), host_addr).unwrap();
        let got = exchange(&host, &client, Duration::from_secs(2)).expect("no answer");
        let a = decode_answer(&got).expect("answer decodes");
        assert_eq!(a, Answer { key: lan_key("pw"), nonce: 77, port: host_addr.port(), name: "Host One".into() });
        assert_eq!(host.stats(), LanStats { answered: 1, other_key: 0 });
    }

    #[test]
    fn host_ignores_a_query_with_another_key() {
        let (host, host_addr) = lan_host("pw", "Host");
        let client = sock(LOOPBACK);
        client.send_to(&encode_query(lan_key("other"), 5), host_addr).unwrap();
        assert!(exchange(&host, &client, Duration::from_millis(300)).is_none());
        assert_eq!(host.stats(), LanStats { answered: 0, other_key: 1 });
    }

    #[test]
    fn host_consumes_answers_and_passes_game_packets() {
        let (host, host_addr) = lan_host("pw", "Host");
        let client = sock(LOOPBACK);
        client.send_to(&encode_answer(1, 2, 3, "x"), host_addr).unwrap();
        let game = b"SKCO\x01hello world".to_vec();
        client.send_to(&game, host_addr).unwrap();
        let punch = b"SKPU\x01\0\0\0".to_vec();
        client.send_to(&punch, host_addr).unwrap();
        let mut buf = [0u8; 1500];
        let mut got: Vec<Vec<u8>> = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(2);
        while got.len() < 2 && Instant::now() < deadline {
            match pump(&host, &mut buf) {
                Some((n, from)) => {
                    assert_eq!(from, client.local_addr().unwrap());
                    got.push(buf[..n].to_vec());
                }
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        assert_eq!(got, vec![game, punch]);
        assert_eq!(host.stats(), LanStats::default());
    }

    #[test]
    fn host_sends_and_reports_local_addr_through() {
        let (host, host_addr) = lan_host("pw", "Host");
        assert_eq!(host.local_addr().unwrap(), host_addr);
        let client = sock(LOOPBACK);
        host.send_to(b"SKCO-out", client.local_addr().unwrap()).unwrap();
        let mut buf = [0u8; 64];
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match client.recv_from(&mut buf) {
                Ok((n, from)) => {
                    assert_eq!(&buf[..n], b"SKCO-out");
                    assert_eq!(from, host_addr);
                    break;
                }
                Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
                Err(e) => panic!("nothing arrived: {e}"),
            }
        }
    }

    #[test]
    fn stats_handle_survives_boxing() {
        let (host, host_addr) = lan_host("pw", "Host");
        let handle = host.stats_handle();
        let boxed: Box<dyn Datagram + Send> = Box::new(host);
        let client = sock(LOOPBACK);
        client.send_to(&encode_query(lan_key("pw"), 1), host_addr).unwrap();
        client.send_to(&encode_query(lan_key("nope"), 2), host_addr).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut buf = [0u8; 1500];
        while handle.get() != (LanStats { answered: 1, other_key: 1 }) && Instant::now() < deadline {
            match boxed.recv_from(&mut buf) {
                Ok(_) => panic!("LAN packet leaked"),
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        assert_eq!(handle.get(), LanStats { answered: 1, other_key: 1 });
    }

    /// Run a host and a seeker in one thread until the seeker finds something or `wait` passes.
    fn seek(host: &LanHost, seeker: &mut LanSeeker, wait: Duration) -> Option<Found> {
        let deadline = Instant::now() + wait;
        let mut buf = [0u8; 1500];
        while Instant::now() < deadline {
            let _ = pump(host, &mut buf);
            if let Some(f) = seeker.poll(Instant::now()) {
                return Some(f);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    }

    #[test]
    fn seeker_finds_a_host_on_loopback() {
        let (host, host_addr) = lan_host("secret", "Kuro");
        let mut seeker = LanSeeker::new("secret", host_addr.port(), &[host_addr]).unwrap();
        assert!(seeker.targets().contains(&host_addr));
        assert_eq!(seeker.targets().iter().filter(|t| **t == host_addr).count(), 1);
        assert!(seeker.local_addr().unwrap().port() != 0);
        let found = seek(&host, &mut seeker, Duration::from_secs(3)).expect("host not found");
        assert_eq!(found, Found { host: host_addr, name: "Kuro".into() });
        assert!(host.stats().answered >= 1);
    }

    #[test]
    fn seeker_finds_a_host_without_extra_targets() {
        let (host, host_addr) = lan_host("secret", "Kuro");
        let mut seeker = LanSeeker::new("secret", host_addr.port(), &[]).unwrap();
        let found = seek(&host, &mut seeker, Duration::from_secs(3)).expect("host not found");
        assert_eq!(found.host, host_addr);
    }

    #[test]
    fn seeker_with_the_wrong_password_finds_nothing() {
        let (host, host_addr) = lan_host("secret", "Kuro");
        let mut seeker = LanSeeker::new("wrong", host_addr.port(), &[host_addr]).unwrap();
        assert!(seek(&host, &mut seeker, Duration::from_millis(1500)).is_none());
        assert!(host.stats().other_key >= 1);
        assert_eq!(host.stats().answered, 0);
    }

    #[test]
    fn seeker_ignores_answers_with_a_foreign_nonce_or_key() {
        let mut seeker = LanSeeker::new("pw", 1, &[]).unwrap();
        let me = SocketAddr::new(LOOPBACK.into(), seeker.local_addr().unwrap().port());
        let spoofer = sock(LOOPBACK);
        spoofer.send_to(&encode_answer(lan_key("pw"), seeker.nonce ^ 1, 4000, "bad nonce"), me).unwrap();
        spoofer.send_to(&encode_answer(lan_key("other"), seeker.nonce, 4000, "bad key"), me).unwrap();
        spoofer.send_to(&encode_answer(lan_key("pw"), seeker.nonce, 0, "bad port"), me).unwrap();
        spoofer.send_to(b"garbage", me).unwrap();
        let deadline = Instant::now() + Duration::from_millis(300);
        while Instant::now() < deadline {
            assert!(seeker.poll(Instant::now()).is_none());
            std::thread::sleep(Duration::from_millis(10));
        }
        // and a good one is taken: the sender IP plus the announced port
        spoofer.send_to(&encode_answer(lan_key("pw"), seeker.nonce, 4000, "good"), me).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(f) = seeker.poll(Instant::now()) {
                assert_eq!(f, Found { host: SocketAddr::new(LOOPBACK.into(), 4000), name: "good".into() });
                break;
            }
            assert!(Instant::now() < deadline, "good answer not seen");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn seeker_queries_only_every_interval() {
        let target = sock(LOOPBACK);
        let target_addr = target.local_addr().unwrap();
        let mut seeker = LanSeeker::with_targets("pw", vec![target_addr]).unwrap();
        let t0 = Instant::now();
        let nonce = seeker.nonce;
        let count = |target: &UdpSocket| {
            let mut n = 0;
            let mut buf = [0u8; 64];
            std::thread::sleep(Duration::from_millis(50));
            while let Ok((len, _)) = target.recv_from(&mut buf) {
                assert_eq!(decode_query(&buf[..len]), Some((lan_key("pw"), nonce)));
                n += 1;
            }
            n
        };
        seeker.poll(t0);
        assert_eq!(count(&target), 1);
        seeker.poll(t0 + Duration::from_millis(100));
        assert_eq!(count(&target), 0);
        seeker.poll(t0 + QUERY_EVERY);
        assert_eq!(count(&target), 1);
    }

    #[test]
    fn broadcast_targets_are_sane() {
        let port = 27015;
        let targets = broadcast_targets(port);
        assert!(targets.len() <= 16);
        assert!(targets.contains(&SocketAddr::new(Ipv4Addr::BROADCAST.into(), port)));
        assert!(targets.contains(&SocketAddr::new(LOOPBACK.into(), port)));
        assert!(targets.iter().all(|t| t.port() == port));
        for (i, t) in targets.iter().enumerate() {
            assert!(!targets[i + 1..].contains(t), "duplicate {t}");
        }
        let locals = local_ipv4s();
        for (addr, _) in &locals {
            assert!(!addr.is_loopback() && !addr.is_unspecified());
        }
        for t in &targets {
            let SocketAddr::V4(t) = t else { panic!("v6 target {t}") };
            let ip = *t.ip();
            if ip == Ipv4Addr::BROADCAST || ip == LOOPBACK {
                continue;
            }
            assert!(
                locals.iter().any(|(a, m)| u32::from(*a) | !u32::from(*m) == u32::from(ip)),
                "{ip} is not the directed broadcast of any interface in {locals:?}"
            );
        }
        println!("local interfaces: {locals:?}\ntargets: {targets:?}");
    }

    #[cfg(windows)]
    #[test]
    fn local_ipv4s_parses_a_table_image() {
        let mut img = Vec::new();
        img.extend_from_slice(&3u32.to_le_bytes());
        for (a, m) in [([127u8, 0, 0, 1], [255u8, 0, 0, 0]), ([192, 168, 1, 20], [255, 255, 255, 0]), ([0, 0, 0, 0], [0, 0, 0, 0])] {
            let mut row = [0u8; ROW_LEN];
            row[..4].copy_from_slice(&a);
            row[8..12].copy_from_slice(&m);
            img.extend_from_slice(&row);
        }
        assert_eq!(parse_ip_table(&img), vec![(Ipv4Addr::new(192, 168, 1, 20), Ipv4Addr::new(255, 255, 255, 0))]);
        // a count larger than the buffer, and a short buffer, are tolerated
        img[..4].copy_from_slice(&1000u32.to_le_bytes());
        assert_eq!(parse_ip_table(&img).len(), 1);
        assert!(parse_ip_table(&img[..3]).is_empty());
    }

    /// Needs the OS to deliver real broadcasts to a socket on this PC (a firewall may block it).
    #[test]
    #[ignore]
    fn live_broadcast_reaches_a_local_host() {
        let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        s.set_nonblocking(true).unwrap();
        let port = s.local_addr().unwrap().port();
        let host = LanHost::new(Box::new(s), "live", "Live Host");
        let targets: Vec<SocketAddr> =
            broadcast_targets(port).into_iter().filter(|t| t.ip() != std::net::IpAddr::V4(LOOPBACK)).collect();
        let mut seeker = LanSeeker::with_targets("live", targets.clone()).unwrap();
        let found = seek(&host, &mut seeker, Duration::from_secs(3));
        println!("targets used: {targets:?}");
        println!("host port: {port}, host stats: {:?}", host.stats());
        println!("found: {found:?}");
        let found = found.expect("no host found through real broadcasts");
        assert_eq!(found.host.port(), port);
        assert_eq!(found.name, "Live Host");
    }
}
