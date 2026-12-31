//! What carries the messages between us and a TURN server (RFC 8656 section 3.1): datagrams, or a
//! TCP or TLS connection for a network that lets no UDP out.
//!
//! It is a socket of its own, not the one of the audio: so a server may be reached over another kind of
//! IP than the far end, and one that takes our port for somebody else's can be asked from another.

use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use rustls::ClientConfig;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::{Mutex, mpsc};
use tokio::time::{Instant, timeout, timeout_at};
use tokio_rustls::TlsConnector;

/// Largest datagram a TURN server passes on.
const MAX_DATAGRAM: usize = 2048;
/// What waits for a slow connection: half a second of audio. Later audio is of no use.
const MAX_WAITING: usize = 25;
/// A connection that takes nothing for this long is gone.
const WRITE_WAIT: Duration = Duration::from_secs(5);
/// A pause after a socket error, so that a lasting one does not keep us busy.
const ERROR_PAUSE: Duration = Duration::from_millis(100);
/// The header of a STUN message, and what both kinds of messages begin with: a kind and a length.
const STUN_HEADER: usize = 20;
const PREFIX: usize = 4;

/// How a server is reached.
#[derive(Clone)]
pub enum Way {
    Udp,
    Tcp,
    /// The certificate has to be for this name.
    Tls(Arc<ClientConfig>, String),
}

impl Way {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Udp => "UDP",
            Self::Tcp => "TCP",
            Self::Tls(..) => "TLS",
        }
    }
}

pub(super) enum Carrier {
    Datagrams(UdpSocket),
    Stream(Stream),
}

/// A connection, served by two tasks that end with it.
pub(super) struct Stream {
    out: mpsc::Sender<Vec<u8>>,
    /// Closed when the connection has ended. Only one reads, but not with `&mut`.
    incoming: Mutex<mpsc::Receiver<Vec<u8>>>,
}

fn invalid(err: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, err)
}

impl Carrier {
    /// `first_sign` is when a server that has said nothing is given up, `until` one that is slow.
    pub async fn connect(
        way: &Way,
        server: SocketAddr,
        first_sign: Instant,
        until: Instant,
    ) -> io::Result<Self> {
        if matches!(way, Way::Udp) {
            let any = if server.is_ipv4() {
                SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))
            } else {
                SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0))
            };
            let socket = UdpSocket::bind(any).await?;
            // From now on nobody else is heard on it.
            socket.connect(server).await?;
            return Ok(Self::Datagrams(socket));
        }
        let tcp = timeout_at(first_sign, TcpStream::connect(server)).await??;
        tcp.set_nodelay(true)?;
        let stream = match way {
            Way::Tls(config, domain) => {
                let name = ServerName::try_from(domain.clone()).map_err(invalid)?;
                let handshake = TlsConnector::from(Arc::clone(config)).connect(name, tcp);
                Stream::serve(timeout_at(until, handshake).await??)
            }
            _ => Stream::serve(tcp),
        };
        Ok(Self::Stream(stream))
    }

    /// Whether nothing is lost on the way.
    pub fn is_reliable(&self) -> bool {
        matches!(self, Self::Stream(_))
    }

    /// The next message. An error: the connection has ended.
    pub async fn receive(&self) -> io::Result<Vec<u8>> {
        match self {
            Self::Datagrams(socket) => loop {
                let mut datagram = vec![0u8; MAX_DATAGRAM];
                match socket.recv(&mut datagram).await {
                    Ok(len) => {
                        datagram.truncate(len);
                        return Ok(datagram);
                    }
                    Err(err) => {
                        // As when nobody listens there. Anybody can say so, thus it ends nothing.
                        tracing::debug!(%err, "TURN receive error");
                        tokio::time::sleep(ERROR_PAUSE).await;
                    }
                }
            },
            Self::Stream(stream) => {
                let next = stream.incoming.lock().await.recv().await;
                next.ok_or_else(|| io::ErrorKind::ConnectionAborted.into())
            }
        }
    }

    pub async fn send(&self, message: Vec<u8>) -> io::Result<()> {
        match self {
            Self::Datagrams(socket) => socket.send(&message).await.map(drop),
            Self::Stream(stream) => stream.send(message),
        }
    }

    /// The last word, which nobody waits for.
    pub fn send_last(&self, message: Vec<u8>) -> io::Result<()> {
        match self {
            Self::Datagrams(socket) => socket.try_send(&message).map(drop),
            Self::Stream(stream) => stream.send(message),
        }
    }
}

impl Stream {
    fn serve(connection: impl AsyncRead + AsyncWrite + Send + 'static) -> Self {
        let (reading, writing) = tokio::io::split(connection);
        let (out, queue) = mpsc::channel(MAX_WAITING);
        let (news, incoming) = mpsc::channel(MAX_WAITING);
        let reader = tokio::spawn(read(reading, news));
        tokio::spawn(async move {
            if let Err(err) = write(writing, queue).await {
                tracing::debug!(%err, "the connection to the TURN server has broken");
            }
            // Without a writer it is of no use, and the end of the reader tells the owner.
            reader.abort();
        });
        Self {
            out,
            incoming: Mutex::new(incoming),
        }
    }

    fn send(&self, mut message: Vec<u8>) -> io::Result<()> {
        // Every message is filled up here, so that the next one is found (RFC 8656 section 12.5).
        message.resize(message.len().next_multiple_of(4), 0);
        self.out.try_send(message).map_err(|err| match err {
            mpsc::error::TrySendError::Full(_) => io::ErrorKind::WouldBlock.into(),
            mpsc::error::TrySendError::Closed(_) => io::ErrorKind::ConnectionAborted.into(),
        })
    }
}

/// Writes until the owner is gone or nothing goes out any more.
async fn write(
    mut connection: impl AsyncWrite + Unpin,
    mut queue: mpsc::Receiver<Vec<u8>>,
) -> io::Result<()> {
    while let Some(message) = queue.recv().await {
        timeout(WRITE_WAIT, async {
            connection.write_all(&message).await?;
            connection.flush().await
        })
        .await??;
    }
    timeout(WRITE_WAIT, connection.shutdown()).await?
}

async fn read(connection: impl AsyncRead + Unpin, news: mpsc::Sender<Vec<u8>>) {
    let mut connection = BufReader::new(connection);
    loop {
        match next_message(&mut connection).await {
            Ok(message) => {
                if news.send(message).await.is_err() {
                    return;
                }
            }
            Err(err) => {
                tracing::debug!(%err, "the TURN server has closed the connection");
                return;
            }
        }
    }
}

/// Cuts one message out of the stream: STUN says how long it is, and so does what comes through a
/// channel (RFC 8656 sections 12.4 and 12.5).
pub(super) async fn next_message(connection: &mut (impl AsyncRead + Unpin)) -> io::Result<Vec<u8>> {
    let mut message = vec![0u8; PREFIX];
    connection.read_exact(&mut message).await?;
    let len = usize::from(u16::from_be_bytes([message[2], message[3]]));
    let whole = match message[0] {
        0x00..=0x3f => STUN_HEADER + len,
        0x40..=0x4f => PREFIX + len,
        // From here on nobody knows where the next message begins.
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    message.resize(whole.next_multiple_of(4), 0);
    connection.read_exact(&mut message[PREFIX..]).await?;
    message.truncate(whole);
    Ok(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn messages_come_out_of_a_stream_as_they_went_in() {
        let stun = [&[0x01, 0x01, 0, 4][..], &[7; 16], &[1, 2, 3, 4]].concat();
        let data = [&[0x40, 0x01, 0, 5][..], b"hello"].concat();
        let empty = vec![0x40, 0x01, 0, 0];
        let all = [&stun[..], &data, &[0; 3], &empty, &stun].concat();
        // However the network cuts them.
        for piece in [1, 7, all.len()] {
            let (mut far, near) = tokio::io::duplex(8);
            let all = all.clone();
            tokio::spawn(async move {
                for piece in all.chunks(piece) {
                    far.write_all(piece).await.expect("written");
                }
            });
            let mut near = BufReader::new(near);
            for expected in [&stun, &data, &empty, &stun] {
                let read = next_message(&mut near).await.expect("a message");
                assert_eq!(&read, expected);
            }
            assert!(next_message(&mut near).await.is_err(), "it has ended");
        }
    }

    #[tokio::test]
    async fn what_is_neither_ends_the_connection() {
        let (mut far, near) = tokio::io::duplex(64);
        let stream = Stream::serve(near);
        far.write_all(&[0x80, 0, 0, 0]).await.expect("written");
        assert_eq!(stream.incoming.lock().await.recv().await, None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_connection_that_takes_nothing_any_more_ends() {
        let (far, near) = tokio::io::duplex(8);
        let stream = Stream::serve(near);
        let mut refused = 0;
        for _ in 0..100 {
            refused += u32::from(stream.send(vec![0; 172]).is_err());
        }
        assert!(refused > 50, "late audio does not pile up");
        assert_eq!(stream.incoming.lock().await.recv().await, None);
        drop(far);
    }

    #[tokio::test]
    async fn the_last_word_goes_out_before_the_connection_closes() {
        let (mut far, near) = tokio::io::duplex(64);
        let carrier = Carrier::Stream(Stream::serve(near));
        carrier.send_last(b"goodbye".to_vec()).expect("queued");
        drop(carrier);
        let mut all = Vec::new();
        far.read_to_end(&mut all).await.expect("read");
        assert_eq!(all, b"goodbye\0");
    }
}
