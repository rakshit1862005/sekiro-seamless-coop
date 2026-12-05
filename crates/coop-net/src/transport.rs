//! Datagram transports under a `Session`. The session only needs "send a datagram to an
//! address" and "give me the next datagram" (non-blocking), so a plain UDP socket, a wrapper
//! around one (`nat::NatTransport`, `lan::LanHost`) and in-memory test queues are
//! interchangeable.

use std::io;
use std::net::{Ipv6Addr, SocketAddr, UdpSocket};

/// What a `Session` sends and receives through. All calls must be non-blocking.
pub trait Datagram {
    fn send_to(&self, buf: &[u8], to: SocketAddr) -> io::Result<usize>;
    /// The next received datagram; `ErrorKind::WouldBlock` when there is none.
    fn recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)>;
    fn local_addr(&self) -> io::Result<SocketAddr>;
}

impl Datagram for UdpSocket {
    fn send_to(&self, buf: &[u8], to: SocketAddr) -> io::Result<usize> {
        UdpSocket::send_to(self, buf, to)
    }
    fn recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        UdpSocket::recv_from(self, buf)
    }
    fn local_addr(&self) -> io::Result<SocketAddr> {
        UdpSocket::local_addr(self)
    }
}

/// A transport that goes nowhere: sends vanish, nothing arrives (the in-process wolf test
/// and unit tests, where only the echo hub beside it carries data).
pub struct Inert;

impl Datagram for Inert {
    fn send_to(&self, buf: &[u8], _to: SocketAddr) -> io::Result<usize> {
        Ok(buf.len())
    }
    fn recv_from(&self, _buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        Err(io::ErrorKind::WouldBlock.into())
    }
    fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(SocketAddr::new(Ipv6Addr::UNSPECIFIED.into(), 0))
    }
}
