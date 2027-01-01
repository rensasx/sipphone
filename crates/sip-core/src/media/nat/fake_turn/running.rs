//! The server on sockets of this device: one port for UDP, TCP or TLS, and the one it lends.

use crate::media::rtp::socket::hear;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use rustls::pki_types::PrivatePkcs8KeyDer;
use rustls::{ClientConfig, RootCertStore, ServerConfig};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt as _};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio_rustls::TlsAcceptor;

use super::{FakeTurn, Out};
use crate::media::nat::carrier::next_message;

/// What the port lets in.
#[derive(Clone, Default)]
pub enum Front {
    #[default]
    UdpAndTcp,
    /// As behind a firewall that drops UDP.
    TcpOnly,
    TlsOnly(TlsAcceptor),
}

impl Front {
    /// TLS with a certificate for `name`, and what a client needs to trust it.
    // The library only warns that this provider has no post-quantum keys.
    #[allow(deprecated)]
    pub fn tls(name: &str) -> (Self, Arc<ClientConfig>) {
        let certified = rcgen::generate_simple_self_signed([name.to_owned()]).expect("one");
        let certificate = certified.cert.der().clone();
        let key = PrivatePkcs8KeyDer::from(certified.signing_key.serialize_der());
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let server = ServerConfig::builder_with_provider(Arc::clone(&provider))
            .with_safe_default_protocol_versions()
            .expect("versions")
            .with_no_client_auth()
            .with_single_cert(vec![certificate.clone()], key.into())
            .expect("a server");
        let mut trusted = RootCertStore::empty();
        trusted.add(certificate).expect("trusted");
        let client = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("versions")
            .with_root_certificates(trusted)
            .with_no_client_auth();
        let acceptor = TlsAcceptor::from(Arc::new(server));
        (Self::TlsOnly(acceptor), Arc::new(client))
    }
}

/// What a client has said, or that it is gone.
type Said = (SocketAddr, Option<Vec<u8>>);
type Clients = Arc<Mutex<HashMap<SocketAddr, UnboundedSender<Vec<u8>>>>>;

pub struct RunningTurn {
    pub address: SocketAddr,
    server: Arc<Mutex<FakeTurn>>,
    clients: Clients,
    tasks: [tokio::task::JoinHandle<()>; 2],
}

impl Drop for RunningTurn {
    fn drop(&mut self) {
        self.tasks.iter().for_each(tokio::task::JoinHandle::abort);
    }
}

impl RunningTurn {
    pub async fn start() -> Self {
        Self::behind(Front::default()).await
    }

    pub async fn behind(front: Front) -> Self {
        let bind = || UdpSocket::bind("127.0.0.1:0");
        let relay = bind().await.expect("a socket");
        let (udp, tcp) = loop {
            let udp = bind().await.expect("a socket");
            let address = udp.local_addr().expect("an address");
            // Somebody else may have this port for TCP.
            if let Ok(tcp) = TcpListener::bind(address).await {
                break (udp, tcp);
            }
        };
        let address = udp.local_addr().expect("an address");
        let relayed = relay.local_addr().expect("an address");
        let server = Arc::new(Mutex::new(FakeTurn::new(relayed)));
        let clients = Clients::default();
        let (said, hears) = unbounded_channel();
        let is_deaf = !matches!(front, Front::UdpAndTcp);
        let ends = (udp, relay, is_deaf);
        let serving = serve(ends, hears, Arc::clone(&server), Arc::clone(&clients));
        let accepting = accept(tcp, front, said, Arc::clone(&clients));
        Self {
            address,
            server,
            clients,
            tasks: [tokio::spawn(serving), tokio::spawn(accepting)],
        }
    }

    pub fn get(&self) -> MutexGuard<'_, FakeTurn> {
        self.server.lock().expect("the server")
    }

    /// How many TCP and TLS connections are open.
    pub fn connections(&self) -> usize {
        self.clients.lock().expect("the clients").len()
    }

    /// It crashes and is there again at once.
    pub fn restart(&self) {
        self.clients.lock().expect("the clients").clear();
        self.get().forget();
    }
}

async fn accept(tcp: TcpListener, front: Front, said: UnboundedSender<Said>, clients: Clients) {
    while let Ok((connection, from)) = tcp.accept().await {
        let (said, clients) = (said.clone(), Arc::clone(&clients));
        let front = front.clone();
        tokio::spawn(async move {
            match front {
                Front::TlsOnly(tls) => {
                    // A client that does not trust us goes away.
                    if let Ok(connection) = tls.accept(connection).await {
                        talk(connection, from, said, clients).await;
                    }
                }
                _ => talk(connection, from, said, clients).await,
            }
        });
    }
}

async fn talk(
    connection: impl AsyncRead + AsyncWrite,
    from: SocketAddr,
    said: UnboundedSender<Said>,
    clients: Clients,
) {
    let (answers, mut queue) = unbounded_channel::<Vec<u8>>();
    clients.lock().expect("the clients").insert(from, answers);
    let (mut reading, mut writing) = tokio::io::split(connection);
    let read = async {
        while let Ok(message) = next_message(&mut reading).await {
            said.send((from, Some(message))).expect("the server runs");
        }
    };
    let write = async {
        while let Some(mut message) = queue.recv().await {
            message.resize(message.len().next_multiple_of(4), 0);
            if writing.write_all(&message).await.is_err() || writing.flush().await.is_err() {
                return;
            }
        }
    };
    tokio::select! {
        () = read => {}
        () = write => {}
    }
    clients.lock().expect("the clients").remove(&from);
    said.send((from, None)).ok();
}

async fn serve(
    (front, relay, is_deaf): (UdpSocket, UdpSocket, bool),
    mut streams: UnboundedReceiver<Said>,
    server: Arc<Mutex<FakeTurn>>,
    clients: Clients,
) {
    let (mut buf, mut far_buf) = ([0u8; 4096], [0u8; 4096]);
    let to_client = async |data: Vec<u8>, to: SocketAddr| {
        let stream = clients.lock().expect("the clients").get(&to).cloned();
        match stream {
            Some(stream) => drop(stream.send(data)),
            None if is_deaf => {}
            None => {
                front.send_to(&data, to).await.expect("sent on this device");
            }
        }
    };
    loop {
        let (data, from) = tokio::select! {
            Ok((len, from)) = hear(&front, &mut buf) => {
                if is_deaf {
                    continue;
                }
                (Some(buf[..len].to_vec()), from)
            }
            Some((from, data)) = streams.recv() => (data, from),
            Ok((len, from)) = hear(&relay, &mut far_buf) => {
                let out = {
                    let mut server = server.lock().expect("the server");
                    let out = server.peer_sent(&far_buf[..len], from, Instant::now());
                    out.zip(server.client())
                };
                if let Some((data, client)) = out {
                    to_client(data, client).await;
                }
                continue;
            }
        };
        let Some(data) = data else {
            // With the connection goes what was lent over it.
            let mut server = server.lock().expect("the server");
            if server.client() == Some(from) {
                server.forget();
            }
            continue;
        };
        let out = server
            .lock()
            .expect("the server")
            .client_sent(&data, from, Instant::now());
        match out {
            Some(Out::Client(data)) => to_client(data, from).await,
            Some(Out::Peer(data, to)) => {
                relay.send_to(&data, to).await.expect("sent on this device");
            }
            None => {}
        }
    }
}
