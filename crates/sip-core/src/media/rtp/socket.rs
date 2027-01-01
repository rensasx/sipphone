//! The UDP sockets of the engine: call audio (RTP and RTCP) and SIP.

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
        tracing::warn!(%err, "a UDP socket is for IPv6 alone");
    }
    socket.bind(&local.into())?;
    socket.set_nonblocking(true)?;
    Ok(socket.into())
}

/// The next datagram. Windows reports here that an earlier one of this socket found no listener
/// (`ConnectionReset`): that says nothing of what comes next, and anybody can cause it. Other systems
/// say nothing of it on a socket that is not connected.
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

    /// A datagram that finds no listener does not stand in the way of the next one.
    #[tokio::test]
    async fn an_unheard_datagram_is_no_error_of_the_next_read() {
        let any = (Ipv4Addr::LOCALHOST, 0).into();
        let [ours, theirs, nobody] = std::array::from_fn(|_| {
            let socket = bind_udp(any).expect("bound");
            tokio::net::UdpSocket::from_std(socket).expect("a socket")
        });
        let gone = nobody.local_addr().expect("address");
        drop(nobody);
        ours.send_to(b"anybody?", gone).await.expect("sent");
        let to = ours.local_addr().expect("address");
        theirs.send_to(b"here", to).await.expect("sent");
        let mut buffer = [0; 8];
        let heard = tokio::time::timeout(Duration::from_secs(5), hear(&ours, &mut buffer)).await;
        let (length, _) = heard.expect("in time").expect("received");
        assert_eq!(&buffer[..length], b"here");
    }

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
