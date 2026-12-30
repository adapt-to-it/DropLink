//! Socket UDP del trasporto QUIC.
//!
//! Due differenze rispetto al socket di quinn:
//! - ENOBUFS (coda dell'interfaccia piena) ferma l'invio per `NOBUFS_WAIT` invece di
//!   scartare il pacchetto: quinn-udp lo scarta in silenzio e QUIC lo vede come perdita;
//! - su Apple ogni peer riceve i dati da un socket connesso sulla stessa porta locale.
//!   Su Wi-Fi `sendmsg` su un socket non connesso costa ~20 µs a pacchetto (~50k pacchetti/s,
//!   ~73 MB/s); il socket connesso arriva alla velocità del link (~98 MB/s misurati).

use quinn::udp::{RecvMeta, Transmit, UdpSocketState};
use quinn::{AsyncUdpSocket, UdpPoller};
use std::collections::HashMap;
use std::future::Future;
use std::io::{self, IoSliceMut};
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::task::{ready, Context, Poll, Waker};
use std::time::Duration;
use tokio::io::Interest;
use tokio::time::{Instant, Sleep};

/// Attesa dopo un ENOBUFS. Misurato su Wi-Fi: tra 0,2 e 3 ms la velocità non cambia.
const NOBUFS_WAIT: Duration = Duration::from_millis(1);
/// Invii su `main` verso una destinazione prima di aprirle un socket connesso.
#[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
const CONNECT_AFTER: u32 = 64;
#[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
const MAX_PEERS: usize = 8;
/// Un socket connesso senza invii da questo tempo viene chiuso.
#[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
const PEER_IDLE: Duration = Duration::from_secs(60);

#[derive(Debug)]
struct Sock {
    io: tokio::net::UdpSocket,
    state: UdpSocketState,
}

/// Socket connesso a un peer, sulla porta locale di `main`.
#[derive(Debug)]
#[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
struct Peer {
    addr: SocketAddr,
    sock: Sock,
    last_send: Mutex<Instant>,
}

#[derive(Debug)]
pub struct LanSocket {
    main: Sock,
    peers: RwLock<Vec<Arc<Peer>>>,
    /// Invii su `main` per destinazione, finché non nasce il `Peer`.
    #[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
    sends: Mutex<HashMap<SocketAddr, u32>>,
    /// Fine dell'attesa dopo un ENOBUFS.
    blocked_until: Mutex<Option<Instant>>,
    /// Waker dell'ultimo `poll_recv` rimasto in attesa.
    recv_waker: Mutex<Option<Waker>>,
    /// Socket da cui partire in `poll_recv`, ruotato a ogni chiamata per equità.
    turn: AtomicUsize,
}

/// Coda di invio piena: ENOBUFS su Unix, WSAENOBUFS (10055) su Windows.
fn is_nobufs(e: &io::Error) -> bool {
    #[cfg(unix)]
    return e.raw_os_error() == Some(libc::ENOBUFS);
    #[cfg(windows)]
    return e.raw_os_error() == Some(10055);
}

/// Riceve da un socket: `Pending` registra il waker su ogni socket provato.
fn poll_sock(sock: &Sock, cx: &mut Context, bufs: &mut [IoSliceMut<'_>], meta: &mut [RecvMeta]) -> Poll<io::Result<usize>> {
    loop {
        ready!(sock.io.poll_recv_ready(cx))?;
        match sock.io.try_io(Interest::READABLE, || sock.state.recv((&sock.io).into(), bufs, meta)) {
            Ok(res) => return Poll::Ready(Ok(res)),
            // iOS chiude i socket di un'app sospesa: restano sempre leggibili e ogni lettura dà
            // ENOTCONN. Riprovare terrebbe un core al 100%; il driver riparte con il rebind di
            // `server::reopen_closed_sockets`.
            Err(e) if e.kind() == io::ErrorKind::NotConnected => return Poll::Pending,
            Err(_) => {}
        }
    }
}

/// Socket connesso a `dst` sulla porta locale di `main`, con i buffer di `main`.
#[cfg(target_vendor = "apple")]
fn connect_peer(main: &tokio::net::UdpSocket, dst: SocketAddr) -> io::Result<Peer> {
    let local = main.local_addr()?;
    let s = socket2::Socket::new(socket2::Domain::for_address(local), socket2::Type::DGRAM, None)?;
    s.set_reuse_address(true)?;
    s.set_reuse_port(true)?;
    let buffers = socket2::SockRef::from(main);
    s.set_recv_buffer_size(buffers.recv_buffer_size()?)?;
    s.set_send_buffer_size(buffers.send_buffer_size()?)?;
    s.bind(&local.into())?;
    s.connect(&dst.into())?;
    s.set_nonblocking(true)?;
    let io = tokio::net::UdpSocket::from_std(s.into())?;
    let state = UdpSocketState::new((&io).into())?;
    Ok(Peer {
        addr: dst,
        sock: Sock { io, state },
        last_send: Mutex::new(Instant::now()),
    })
}

impl LanSocket {
    /// `sock` è già legato e non bloccante; su Apple ha SO_REUSEPORT. Richiede un runtime tokio.
    pub fn new(sock: std::net::UdpSocket) -> io::Result<Arc<Self>> {
        let main = Sock {
            state: UdpSocketState::new((&sock).into())?,
            io: tokio::net::UdpSocket::from_std(sock)?,
        };
        Ok(Arc::new(Self {
            main,
            peers: RwLock::new(Vec::new()),
            sends: Mutex::new(HashMap::new()),
            blocked_until: Mutex::new(None),
            recv_waker: Mutex::new(None),
            turn: AtomicUsize::new(0),
        }))
    }

    /// Socket connessi aperti.
    pub fn connected_peers(&self) -> usize {
        self.peers.read().unwrap().len()
    }

    /// Ferma gli invii per `NOBUFS_WAIT`.
    fn block(&self) {
        *self.blocked_until.lock().unwrap() = Some(Instant::now() + NOBUFS_WAIT);
    }

    /// Esito di un invio: WouldBlock passa, ENOBUFS ferma e torna WouldBlock, altri errori perdono il pacchetto.
    fn after_send(&self, r: io::Result<()>) -> io::Result<()> {
        match r {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Err(e),
            Err(e) if is_nobufs(&e) && crate::tuning::get().quic_nobufs_wait => {
                self.block();
                Err(io::ErrorKind::WouldBlock.into())
            }
            Err(e) => {
                tracing::debug!("[LanSocket] pacchetto UDP perso: {}", e);
                Ok(())
            }
        }
    }

    /// Il peer di `dst`, se esiste.
    #[cfg(target_vendor = "apple")]
    fn peer(&self, dst: SocketAddr) -> Option<Arc<Peer>> {
        self.peers.read().unwrap().iter().find(|p| p.addr == dst).cloned()
    }

    /// Invio tramite il socket connesso del peer. Il Poller attende solo `main`: per WouldBlock
    /// e ENOBUFS del peer si ferma comunque con `block()`. Un altro errore toglie il peer.
    #[cfg(target_vendor = "apple")]
    fn send_peer(&self, peer: &Peer, transmit: &Transmit) -> io::Result<()> {
        *peer.last_send.lock().unwrap() = Instant::now();
        let r = peer.sock.io.try_io(Interest::WRITABLE, || peer.sock.io.try_send(transmit.contents));
        match r {
            Ok(_) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                self.block();
                Err(e)
            }
            Err(e) if is_nobufs(&e) => {
                self.block();
                Err(io::ErrorKind::WouldBlock.into())
            }
            Err(e) => {
                tracing::debug!("[LanSocket] peer {} tolto: {}", peer.addr, e);
                self.peers.write().unwrap().retain(|p| p.addr != peer.addr);
                Ok(())
            }
        }
    }

    /// Conta un invio su `main` verso `dst` e apre il peer alla soglia.
    #[cfg(target_vendor = "apple")]
    fn count_send(&self, dst: SocketAddr) {
        let mut sends = self.sends.lock().unwrap();
        // Limite alle destinazioni tracciate: oltre 256 voci la mappa si svuota.
        if sends.len() > 256 {
            sends.clear();
        }
        let n = sends.entry(dst).or_insert(0);
        *n += 1;
        if *n < CONNECT_AFTER {
            return;
        }
        sends.remove(&dst);
        drop(sends);
        self.open_peer(dst);
    }

    /// Chiude i peer fermi e apre il socket connesso verso `dst`, se c'è posto.
    #[cfg(target_vendor = "apple")]
    fn open_peer(&self, dst: SocketAddr) {
        let mut peers = self.peers.write().unwrap();
        peers.retain(|p| p.last_send.lock().unwrap().elapsed() < PEER_IDLE);
        if peers.len() >= MAX_PEERS {
            return;
        }
        let peer = match connect_peer(&self.main.io, dst) {
            Ok(peer) => peer,
            Err(e) => {
                tracing::debug!("[LanSocket] socket connesso verso {} non aperto: {}", dst, e);
                return;
            }
        };
        peers.push(Arc::new(peer));
        drop(peers);
        // Il driver di recv non è registrato sul socket nuovo: sveglia poll_recv.
        if let Some(w) = self.recv_waker.lock().unwrap().take() {
            w.wake();
        }
    }
}

impl AsyncUdpSocket for LanSocket {
    fn create_io_poller(self: Arc<Self>) -> Pin<Box<dyn UdpPoller>> {
        Box::pin(Poller {
            sock: self,
            sleep: Box::pin(tokio::time::sleep_until(Instant::now())),
            writable: None,
        })
    }

    fn try_send(&self, transmit: &Transmit) -> io::Result<()> {
        // Con `quic_peer_sockets` spento chiude i socket connessi e usa solo `main`.
        #[cfg(target_vendor = "apple")]
        let peer_sockets = crate::tuning::get().quic_peer_sockets;
        #[cfg(target_vendor = "apple")]
        {
            if !peer_sockets {
                if self.connected_peers() > 0 {
                    self.peers.write().unwrap().clear();
                }
            } else if let Some(peer) = self.peer(transmit.destination) {
                return self.send_peer(&peer, transmit);
            }
        }
        let main = &self.main;
        let r = main.io.try_io(Interest::WRITABLE, || main.state.try_send((&main.io).into(), transmit));
        #[cfg(target_vendor = "apple")]
        {
            if r.is_ok() && peer_sockets {
                self.count_send(transmit.destination);
            }
        }
        self.after_send(r)
    }

    fn poll_recv(&self, cx: &mut Context, bufs: &mut [IoSliceMut<'_>], meta: &mut [RecvMeta]) -> Poll<io::Result<usize>> {
        // Il waker va salvato prima di provare i socket: un Peer nato nel frattempo deve svegliarci.
        {
            let mut waker = self.recv_waker.lock().unwrap();
            if !waker.as_ref().is_some_and(|w| w.will_wake(cx.waker())) {
                *waker = Some(cx.waker().clone());
            }
        }
        let peers = self.peers.read().unwrap();
        let n = peers.len() + 1;
        // Ruota il socket di partenza fra i Peer e `main`, così `main` non resta senza letture.
        let start = self.turn.fetch_add(1, Ordering::Relaxed);
        for i in 0..n {
            let k = (start + i) % n;
            let r = if k < peers.len() {
                poll_sock(&peers[k].sock, cx, bufs, meta)
            } else {
                poll_sock(&self.main, cx, bufs, meta)
            };
            if let Poll::Ready(r) = r {
                return Poll::Ready(r);
            }
        }
        Poll::Pending
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.main.io.local_addr()
    }

    fn max_transmit_segments(&self) -> usize {
        self.main.state.max_gso_segments()
    }

    fn max_receive_segments(&self) -> usize {
        self.main.state.gro_segments()
    }

    fn may_fragment(&self) -> bool {
        self.main.state.may_fragment()
    }
}

struct Poller {
    sock: Arc<LanSocket>,
    sleep: Pin<Box<Sleep>>,
    writable: Option<Pin<Box<dyn Future<Output = io::Result<()>> + Send + Sync>>>,
}

impl std::fmt::Debug for Poller {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Poller").finish_non_exhaustive()
    }
}

impl UdpPoller for Poller {
    fn poll_writable(self: Pin<&mut Self>, cx: &mut Context) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let blocked = *this.sock.blocked_until.lock().unwrap();
        if let Some(until) = blocked.filter(|t| *t > Instant::now()) {
            this.sleep.as_mut().reset(until);
            ready!(this.sleep.as_mut().poll(cx));
        }
        if this.writable.is_none() {
            let sock = this.sock.clone();
            this.writable = Some(Box::pin(async move { sock.main.io.writable().await }));
        }
        let w = this.writable.as_mut().unwrap();
        let res = ready!(w.as_mut().poll(cx));
        this.writable = None;
        Poll::Ready(res)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::poll_fn;

    fn bind() -> std::net::UdpSocket {
        let s = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::DGRAM, None).unwrap();
        #[cfg(target_vendor = "apple")]
        {
            s.set_reuse_address(true).unwrap();
            s.set_reuse_port(true).unwrap();
        }
        s.bind(&SocketAddr::from(([127, 0, 0, 1], 0)).into()).unwrap();
        s.set_nonblocking(true).unwrap();
        s.into()
    }

    fn endpoint(sc: Option<quinn::ServerConfig>) -> (quinn::Endpoint, Arc<LanSocket>) {
        let sock = LanSocket::new(bind()).unwrap();
        let rt = quinn::default_runtime().unwrap();
        (quinn::Endpoint::new_with_abstract_socket(Default::default(), sc, sock.clone(), rt).unwrap(), sock)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn trasferisce_in_loopback_e_connette_il_peer() {
        const N: usize = 8 << 20;
        let (cert, key) = crate::cert::generate_self_signed().unwrap();
        let fp = crate::cert::fingerprint(cert.as_ref());
        let (server, server_sock) = endpoint(Some(crate::cert::make_server_config(cert, key).unwrap()));
        let addr = server.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let conn = server.accept().await.unwrap().await.unwrap();
            let (mut send, mut recv) = conn.accept_bi().await.unwrap();
            let got = recv.read_to_end(N).await.unwrap();
            send.write_all(&got).await.unwrap();
            send.finish().unwrap();
            conn.closed().await;
        });
        let (client, client_sock) = endpoint(None);
        let cfg = crate::cert::make_client_config(&fp, None).unwrap();
        let conn = client.connect_with(cfg, addr, "droplink.local").unwrap().await.unwrap();
        let (mut send, mut recv) = conn.open_bi().await.unwrap();
        let data: Vec<u8> = (0..N).map(|i| (i % 251) as u8).collect();
        send.write_all(&data).await.unwrap();
        send.finish().unwrap();
        assert_eq!(recv.read_to_end(N).await.unwrap(), data);
        let expected = usize::from(cfg!(target_vendor = "apple"));
        assert_eq!(server_sock.connected_peers(), expected);
        assert_eq!(client_sock.connected_peers(), expected);
        conn.close(0u32.into(), b"");
        srv.await.unwrap();
    }

    #[tokio::test]
    async fn enobufs_ferma_il_poller_per_poco() {
        let sock = LanSocket::new(bind()).unwrap();
        let mut poller = sock.clone().create_io_poller();
        poll_fn(|cx| poller.as_mut().poll_writable(cx)).await.unwrap();
        sock.block();
        let t = std::time::Instant::now();
        assert!(poll_fn(|cx| Poll::Ready(poller.as_mut().poll_writable(cx).is_pending())).await);
        poll_fn(|cx| poller.as_mut().poll_writable(cx)).await.unwrap();
        assert!(t.elapsed() >= NOBUFS_WAIT && t.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn riconosce_enobufs() {
        #[cfg(unix)]
        assert!(is_nobufs(&io::Error::from_raw_os_error(libc::ENOBUFS)));
        #[cfg(windows)]
        assert!(is_nobufs(&io::Error::from_raw_os_error(10055)));
        assert!(!is_nobufs(&io::ErrorKind::WouldBlock.into()));
    }
}
