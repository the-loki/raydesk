use anyhow::Result;
use socket2::{Domain, Protocol, Socket, Type};
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::{Duration, Instant},
};
use tokio::net::UdpSocket;

const UDP_SOCKET_BUFFER: usize = 4 * 1024 * 1024;
const ERRORS_BEFORE_PAUSE: u32 = 64;
const ERROR_PAUSE: Duration = Duration::from_millis(1);

pub(crate) fn bind_udp_socket() -> Result<UdpSocket> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_nonblocking(true)?;
    let _ = sock.set_recv_buffer_size(UDP_SOCKET_BUFFER);
    let _ = sock.set_send_buffer_size(UDP_SOCKET_BUFFER);
    let addr: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0);
    sock.bind(&addr.into())?;
    let std_sock: std::net::UdpSocket = sock.into();
    Ok(UdpSocket::from_std(std_sock)?)
}

pub(crate) fn discover_local_candidates(
    local_port: u16,
    relay_addr: Option<SocketAddr>,
    signaling_is_loopback: bool,
) -> Vec<SocketAddr> {
    let mut non_loopback = Vec::new();
    let mut has_loopback = false;

    #[cfg(target_os = "linux")]
    {
        let mut ifaddrs: *mut libc::ifaddrs = std::ptr::null_mut();
        // SAFETY: getifaddrs allocates a linked list of interface addresses freed below.
        if unsafe { libc::getifaddrs(&mut ifaddrs) } == 0 {
            let mut cur = ifaddrs;
            while !cur.is_null() {
                let ifa = unsafe { &*cur };
                let up = (ifa.ifa_flags as i32 & libc::IFF_UP) != 0;
                if up && !ifa.ifa_addr.is_null() {
                    let family = unsafe { (*ifa.ifa_addr).sa_family as i32 };
                    if family == libc::AF_INET {
                        let sin = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in) };
                        let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                        if ip.is_loopback() {
                            has_loopback = true;
                        } else if !ip.is_unspecified() && !ip.is_multicast() && !ip.is_link_local()
                        {
                            let cand = SocketAddr::new(IpAddr::V4(ip), local_port);
                            if !non_loopback.contains(&cand) {
                                non_loopback.push(cand);
                            }
                        }
                    }
                }
                cur = ifa.ifa_next;
            }
            unsafe { libc::freeifaddrs(ifaddrs) };
        }
        let _ = relay_addr;
    }

    #[cfg(windows)]
    {
        // Connecting a UDP socket sends nothing: it only picks the interface of the default route.
        // 192.0.2.1 is reserved for documentation and belongs to nobody.
        let probe_target = relay_addr.unwrap_or_else(|| "192.0.2.1:9".parse().unwrap());
        if let Ok(probe) = std::net::UdpSocket::bind("0.0.0.0:0")
            && probe.connect(probe_target).is_ok()
            && let Ok(local) = probe.local_addr()
            && let IpAddr::V4(ip) = local.ip()
            && !ip.is_unspecified()
            && !ip.is_loopback()
        {
            non_loopback.push(SocketAddr::new(IpAddr::V4(ip), local_port));
        }
        has_loopback = true;
    }

    if signaling_is_loopback || (non_loopback.is_empty() && has_loopback) {
        let lo = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), local_port);
        if !non_loopback.contains(&lo) {
            non_loopback.push(lo);
        }
    }
    non_loopback
}

#[derive(Default)]
pub(crate) struct ReceiveErrors {
    run: u32,
    paused_until: Option<Instant>,
}

/// Wait for the next datagram. An error concerns a single one: Windows reports an
/// unreachable port or an oversized datagram this way. A socket that does nothing
/// but fail is retried at a limited rate. Dropping the future loses nothing.
pub(crate) async fn receive(
    udp: &UdpSocket,
    buf: &mut [u8],
    errors: &mut ReceiveErrors,
) -> (usize, SocketAddr) {
    loop {
        if let Some(until) = errors.paused_until {
            tokio::time::sleep_until(until.into()).await;
            errors.paused_until = None;
        }
        match udp.recv_from(buf).await {
            Ok(received) => {
                errors.run = 0;
                return received;
            }
            Err(_) => {
                errors.run += 1;
                if errors.run.is_multiple_of(ERRORS_BEFORE_PAUSE) {
                    errors.paused_until = Some(Instant::now() + ERROR_PAUSE);
                }
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_socket_that_only_fails_does_not_keep_the_processor_busy() {
        // A stream socket without a peer fails every receive.
        let broken = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
        broken.set_nonblocking(true).unwrap();
        let udp = UdpSocket::from_std(broken.into()).unwrap();
        let mut errors = ReceiveErrors::default();
        let mut buf = [0; 16];
        let received = receive(&udp, &mut buf, &mut errors);
        let waited = tokio::time::timeout(Duration::from_millis(100), received).await;
        assert!(waited.is_err());
        assert!((1..10_000).contains(&errors.run), "{} attempts", errors.run);
    }
}
