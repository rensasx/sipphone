//! The UDP sockets of call audio (RTP and RTCP).

use std::io;
use std::net::SocketAddr;

use socket2::{Domain, Protocol, Socket, Type};

/// Binds a socket that is ready for Tokio. An IPv6 one reaches IPv4 too, under the mapped form of an
/// address (RFC 4291 section 2.5.5.2), where the device has IPv4: a call over IPv6 may have its audio
/// on IPv4. Windows makes such a socket for IPv6 alone unless asked, and so does a Linux with
/// `net.ipv6.bindv6only`.
pub fn bind_udp(local: SocketAddr) -> io::Result<std::net::UdpSocket> {
    let socket = Socket::new(Domain::for_address(local), Type::DGRAM, Some(Protocol::UDP))?;
    if local.is_ipv6()
        && let Err(err) = socket.set_only_v6(false)
    {
        tracing::warn!(%err, "the audio socket is for IPv6 alone");
    }
    socket.bind(&local.into())?;
    socket.set_nonblocking(true)?;
    Ok(socket.into())
}

/// What a fake far end of the tests reads next. Windows reports here that an earlier datagram of this
/// socket found no listener (`ConnectionReset`); a server goes on after that, and so does a fake one.
#[cfg(test)]
pub async fn hear(
    socket: &tokio::net::UdpSocket,
    buf: &mut [u8],
) -> io::Result<(usize, SocketAddr)> {
    loop {
        match socket.recv_from(buf).await {
            Err(err) if err.kind() == io::ErrorKind::ConnectionReset => {}
            heard => return heard,
        }
    }
}

/// A listener of a fake server that, on `[::]`, is reached over IPv4 too, on every system.
#[cfg(test)]
pub fn listen(local: SocketAddr) -> io::Result<tokio::net::TcpListener> {
    let socket = Socket::new(
        Domain::for_address(local),
        Type::STREAM,
        Some(Protocol::TCP),
    )?;
    if local.is_ipv6() {
        socket.set_only_v6(false)?;
    }
    socket.bind(&local.into())?;
    socket.listen(128)?;
    socket.set_nonblocking(true)?;
    tokio::net::TcpListener::from_std(socket.into())
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr, UdpSocket};
    use std::time::Duration;

    use super::*;

    /// Both ways, on every system the tests run on.
    #[test]
    fn an_ipv6_socket_reaches_an_ipv4_peer() {
        let ours = bind_udp((Ipv6Addr::UNSPECIFIED, 0).into()).expect("bound");
        ours.set_nonblocking(false).expect("blocking");
        let theirs = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bound");
        for socket in [&ours, &theirs] {
            let wait = Some(Duration::from_secs(5));
            socket.set_read_timeout(wait).expect("timeout");
        }
        let port = theirs.local_addr().expect("address").port();
        let mapped = (Ipv4Addr::LOCALHOST.to_ipv6_mapped(), port);
        ours.send_to(b"out", mapped).expect("sent");
        let mut buffer = [0; 8];
        let (length, from) = theirs.recv_from(&mut buffer).expect("received");
        assert_eq!(&buffer[..length], b"out");
        theirs.send_to(b"back", from).expect("sent");
        let length = ours.recv(&mut buffer).expect("received");
        assert_eq!(&buffer[..length], b"back");
    }
}
