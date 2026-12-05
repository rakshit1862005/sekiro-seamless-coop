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

/// Kernel send / receive buffers of a game socket: 1 MiB each instead of Windows' 64 KiB, so a
/// burst (the world dump when someone joins, several peers' snapshots at once) is queued
/// instead of dropped and resent later.
pub const SOCKET_BUFFER_BYTES: i32 = 1 << 20;

/// Sets `SO_RCVBUF` / `SO_SNDBUF` of `sock` to `bytes`. Windows only (elsewhere a no-op).
pub fn set_socket_buffers(sock: &UdpSocket, bytes: i32) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        #[link(name = "ws2_32")]
        unsafe extern "system" {
            fn setsockopt(s: usize, level: i32, optname: i32, optval: *const u8, optlen: i32) -> i32;
        }
        const SOL_SOCKET: i32 = 0xFFFF;
        const SO_SNDBUF: i32 = 0x1001;
        const SO_RCVBUF: i32 = 0x1002;
        let raw = sock.as_raw_socket() as usize;
        for opt in [SO_RCVBUF, SO_SNDBUF] {
            let value = bytes.to_ne_bytes();
            if unsafe { setsockopt(raw, SOL_SOCKET, opt, value.as_ptr(), 4) } != 0 {
                return Err(io::Error::last_os_error());
            }
        }
    }
    #[cfg(not(windows))]
    let _ = (sock, bytes);
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The buffers really grow (read back with getsockopt).
    #[cfg(windows)]
    #[test]
    fn socket_buffers_are_set() {
        use std::os::windows::io::AsRawSocket;
        #[link(name = "ws2_32")]
        unsafe extern "system" {
            fn getsockopt(s: usize, level: i32, optname: i32, optval: *mut u8, optlen: *mut i32) -> i32;
        }
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        set_socket_buffers(&sock, SOCKET_BUFFER_BYTES).unwrap();
        for opt in [0x1002, 0x1001] {
            let mut value = [0u8; 4];
            let mut len = 4i32;
            let r = unsafe { getsockopt(sock.as_raw_socket() as usize, 0xFFFF, opt, value.as_mut_ptr(), &mut len) };
            assert_eq!(r, 0);
            assert!(i32::from_ne_bytes(value) >= SOCKET_BUFFER_BYTES, "option {opt:#x}");
        }
    }
}
