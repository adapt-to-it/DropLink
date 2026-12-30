// core/src/quic.rs
// QUIC transport per peer-to-peer LAN file transfer.
// Ogni peer ha un singolo Endpoint (server+client) su UDP.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use quinn::{Connection, Endpoint, RecvStream, SendStream};
use tokio_util::sync::CancellationToken;

use crate::cert;
use crate::state::SharedState;

// ─── LAN-optimised transport config (shared by server + client) ──

/// Scadenza per opcode e metadati di uno stream in ingresso.
const READ_DEADLINE: Duration = Duration::from_secs(10);

/// Il protocollo LAN usa solo stream bidirezionali: il server rifiuta quelli
/// unidirezionali, che nessuno legge.
fn server_transport_config() -> Arc<quinn::TransportConfig> {
    let mut t = lan_transport_config();
    t.max_concurrent_uni_streams(0u8.into());
    Arc::new(t)
}

/// Builds a TransportConfig tuned for high-throughput WiFi 6 LAN transfers.
/// Applied to both server and client endpoints so that flow control windows
/// and congestion control match on both sides of the connection.
pub fn lan_transport_config() -> quinn::TransportConfig {
    let t = crate::tuning::get();
    let mut transport = quinn::TransportConfig::default();
    // Idle timeout 25s, keep-alive 10s.
    //
    // Vincolo Android: `nf_conntrack_udp_timeout` (non-stream) è 30s sul
    // kernel Linux Android (verificato Xiaomi/AOSP). Un flow UDP che non
    // vede traffico bidirezionale per 30s viene rimosso da conntrack e
    // tutti i pacchetti successivi vengono droppati nel chain INPUT prima
    // ancora di raggiungere il socket. Il quinn keep_alive originale
    // (20s) era teoricamente sufficiente, ma con jitter / packet loss il
    // primo keep-alive perso può portare a conntrack drop.
    //
    // 10s di keep-alive (3× margin sotto 30s conntrack) garantisce che
    // anche con 1-2 pacchetti persi la sessione conntrack resta calda.
    // 25s di idle_timeout (≈ conntrack timeout) fa sì che quinn rilevi
    // la morte della connessione subito, invece di restare cached
    // pensando che sia viva.
    transport.max_idle_timeout(Some(
        quinn::IdleTimeout::try_from(Duration::from_secs(t.quic_idle_timeout_secs)).unwrap(),
    ));
    transport.keep_alive_interval(Some(Duration::from_secs(t.quic_keep_alive_secs)));

    // ── MTU ──
    // Start at max Ethernet-safe (1500 - 28 IP/UDP header). If WiFi AP
    // fragments below this, MTU discovery will detect it and fall back.
    transport.initial_mtu(t.quic_initial_mtu);
    transport.min_mtu(1200); // QUIC minimum — allows discovery to fall back on lossy WiFi
    let mut mtu_disc = quinn::MtuDiscoveryConfig::default();
    mtu_disc.upper_bound(t.quic_mtu_upper_bound); // don't probe above Ethernet-safe
    mtu_disc.interval(Duration::from_secs(300)); // re-probe every 5 min
    transport.mtu_discovery_config(Some(mtu_disc));

    // ── RTT ──
    // LAN RTT is ~1-2ms, not 333ms (Quinn default). Critical for BBR pacing/ramp-up.
    transport.initial_rtt(Duration::from_millis(t.quic_initial_rtt_ms));

    // ── Flow control ──
    // Receive windows large (receiver can buffer plenty). Send window capped
    // at 8 MB to prevent BBR burst → WiFi buffer saturation → loss → cwnd
    // collapse cycles. BDP on LAN is ~100 KB (50 MB/s × 2ms), so 8 MB gives
    // 80x headroom for pacing without overwhelming the WiFi TX queue.
    transport.stream_receive_window(quinn::VarInt::from_u32(t.quic_stream_receive_window_mb * 1024 * 1024));
    transport.receive_window(quinn::VarInt::from_u32(t.quic_receive_window_mb * 1024 * 1024));
    transport.send_window(t.quic_send_window_mb * 1024 * 1024);

    // Pad all datagrams to MTU — fewer packets, less per-packet WiFi overhead.
    transport.pad_to_mtu(false);

    // Offload di segmentazione UDP (GSO/USO) in invio, da tuning.
    transport.enable_segmentation_offload(t.quic_segmentation_offload);

    // ── ACK frequency ──
    // Default: ACK every 2 packets → ~13K ACK/sec at 40 MB/s. On LAN with
    // 1-2ms RTT this is excessive. Reduce to ACK every 10 packets or 5ms,
    // whichever comes first. BBR doesn't need per-packet ACK for pacing.
    let mut ack_freq = quinn::AckFrequencyConfig::default();
    ack_freq.ack_eliciting_threshold(quinn::VarInt::from_u32(t.quic_ack_eliciting_threshold));
    ack_freq.max_ack_delay(Some(Duration::from_millis(t.quic_max_ack_delay_ms)));
    transport.ack_frequency_config(Some(ack_freq));

    // ── Congestion ──
    // BBR with moderate initial window — 512 KB avoids first-burst saturation
    // while still ramping to full throughput in ~10 RTTs (~20ms on LAN).
    let iw = t.quic_initial_window_kb * 1024;
    match t.quic_congestion.as_str() {
        "cubic" => { let mut c = quinn::congestion::CubicConfig::default(); c.initial_window(iw); transport.congestion_controller_factory(Arc::new(c)); }
        "newreno" => { let mut c = quinn::congestion::NewRenoConfig::default(); c.initial_window(iw); transport.congestion_controller_factory(Arc::new(c)); }
        _ => { let mut c = quinn::congestion::BbrConfig::default(); c.initial_window(iw); transport.congestion_controller_factory(Arc::new(c)); }
    }

    transport
}

// ─── Wire protocol opcodes ─────────────────────────────────────

// 0x01 was OP_PING. Removed — heartbeat migrated to HTTP /api/ping (PR #54).
pub const OP_TRANSFER_REQ: u8 = 0x02;
// 0x03 was OP_UPLOAD (legacy push). Removed — all peer transfers are pull-based.
pub const OP_DOWNLOAD_REQ: u8 = 0x04;
// 0x05 was OP_DOWNLOAD_ALL (streaming ZIP). Removed — sender compresses before sharing.
pub const OP_STATUS_POLL: u8 = 0x06;
/// Abbinamento per gli appunti condivisi (clipboard.rs).
pub const OP_PAIR: u8 = 0x08;
/// Appunti da un dispositivo abbinato (clipboard.rs).
pub const OP_CLIPBOARD: u8 = 0x0A;
// 0x07 was OP_DOWNLOAD_PARALLEL (multi-stream). Removed — Quinn multiplexer handles chunking.

// ─── Stream reset/stop codes ────────────────────────────────────
//
// Codici convenzionali usati con `SendStream::reset(code)` e
// `RecvStream::stop(code)` per veicolare *perché* uno stream è stato
// chiuso. Il valore `1` significa "l'utente locale ha premuto Annulla";
// il peer remoto lo discrimina nel match su `WriteError::Stopped` /
// `ReadError::Reset` per emettere il messaggio di stato corretto.
pub const CANCEL_BY_LOCAL: u32 = 1;

/// Socket UDP su `0.0.0.0:port` con i buffer grandi, pronto per un Endpoint quinn.
fn udp_socket(port: u16) -> Result<Arc<dyn quinn::AsyncUdpSocket>> {
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    // Pre-configure UDP socket with large buffers to avoid "No buffer space available"
    // errors on iOS/macOS (sendmsg error code 55).
    let sock2 = socket2::Socket::new(
        socket2::Domain::IPV4, socket2::Type::DGRAM, Some(socket2::Protocol::UDP),
    ).with_context(|| "create UDP socket")?;
    let lan_socket = crate::tuning::get().quic_lan_socket;
    // Su Apple i socket connessi per peer di `LanSocket` condividono questa porta.
    #[cfg(target_vendor = "apple")]
    if lan_socket {
        sock2.set_reuse_address(true)?;
        sock2.set_reuse_port(true)?;
    }
    sock2.bind(&addr.into()).with_context(|| format!("bind UDP socket on {}", addr))?;
    // Request 8 MB on every Apple platform. iOS historically capped at ~4 MB but
    // recent kernels may allow more — `set_*_buffer_size` silently caps on failure,
    // and the actual granted size is logged below.
    let udp_buf_size: usize = crate::tuning::get().quic_udp_buffer_mb * 1024 * 1024;
    let _ = sock2.set_recv_buffer_size(udp_buf_size);
    let _ = sock2.set_send_buffer_size(udp_buf_size);
    let actual_rcv = sock2.recv_buffer_size().unwrap_or(0);
    let actual_snd = sock2.send_buffer_size().unwrap_or(0);
    tracing::info!(
        "[QUIC] UDP socket buffers: rcv={}KB snd={}KB (requested {}KB each)",
        actual_rcv / 1024, actual_snd / 1024, udp_buf_size / 1024
    );
    sock2.set_nonblocking(true)?;
    let socket: std::net::UdpSocket = sock2.into();
    let runtime = quinn::default_runtime().ok_or_else(|| anyhow::anyhow!("no async runtime found"))?;
    Ok(if lan_socket {
        crate::udp_socket::LanSocket::new(socket)?
    } else {
        runtime.wrap_udp_socket(socket)?
    })
}

/// Sposta l'Endpoint su `socket` e chiude subito il socket vecchio. Con un solo `rebind`
/// quinn tiene il vecchio in `prev_socket` fino al primo pacchetto sul nuovo, e la porta
/// vecchia resta occupata (BUG-27); il secondo `rebind` sullo stesso socket lo rilascia.
pub(crate) fn rebind_now(ep: &Endpoint, socket: Arc<dyn quinn::AsyncUdpSocket>) -> std::io::Result<()> {
    ep.rebind_abstract(socket.clone())?;
    ep.rebind_abstract(socket)
}

// ─── QuicTransport ─────────────────────────────────────────────

pub struct QuicTransport {
    endpoint: Endpoint,
    cert_fingerprint: String,
    identity: cert::Identity,
    connections: Arc<tokio::sync::Mutex<HashMap<String, Connection>>>,
}

impl QuicTransport {
    /// Create a new QUIC endpoint bound to `0.0.0.0:port` (UDP).
    /// Loads or generates a self-signed certificate from `data_dir`.
    pub fn new(port: u16, data_dir: &std::path::Path) -> Result<Self> {
        crate::tuning::load(data_dir);
        let (cert, key, fp) = cert::load_or_generate(data_dir)?;
        let identity = (cert.clone(), key.clone_key());
        let server_config = cert::make_server_config(cert, key)?;

        let mut server_config = server_config;
        server_config.transport_config(server_transport_config());

        let endpoint = Endpoint::new_with_abstract_socket(
            quinn::EndpointConfig::default(),
            Some(server_config),
            udp_socket(port)?,
            quinn::default_runtime().ok_or_else(|| anyhow::anyhow!("no async runtime found"))?,
        )
        .with_context(|| format!("create QUIC endpoint on port {}", port))?;

        tracing::info!("[QUIC] Endpoint avviato sulla porta {}, fingerprint={}", port, fp);

        Ok(Self {
            endpoint,
            cert_fingerprint: fp,
            identity,
            connections: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
        })
    }

    /// Cambio porta: lo stesso Endpoint (singleton) passa alla porta nuova e libera la vecchia.
    /// Toglie dalla cache le connessioni chiuse: non ricevono il rebind e tengono il socket vecchio
    /// (BUG-34). Quelle vive passano alla porta nuova con l'Endpoint.
    pub async fn rebind(&self, port: u16) -> Result<()> {
        if self.endpoint.local_addr()?.port() != port {
            self.connections.lock().await.retain(|_, c| c.close_reason().is_none());
            rebind_now(&self.endpoint, udp_socket(port)?)?;
            tracing::info!("[QUIC] Endpoint spostato sulla porta {}", port);
        }
        Ok(())
    }

    /// Applica `lan_transport_config()` alle connessioni nuove, in ingresso e
    /// in uscita: aggiorna il server config e svuota la cache delle connessioni.
    pub async fn reload_transport(&self, data_dir: &std::path::Path) -> Result<()> {
        let (cert, key, _) = cert::load_or_generate(data_dir)?;
        let mut sc = cert::make_server_config(cert, key)?;
        sc.transport_config(server_transport_config());
        self.endpoint.set_server_config(Some(sc));
        self.connections.lock().await.clear();
        Ok(())
    }

    /// Connessioni client in cache, per indirizzo.
    #[cfg(feature = "dev-tuning")]
    pub async fn cached_connections(&self) -> Vec<(String, Connection)> {
        self.connections.lock().await.iter().map(|(k, c)| (k.clone(), c.clone())).collect()
    }

    /// Chiude e toglie dalla cache tutte le connessioni client. Ritorna quante erano.
    #[cfg(feature = "dev-tuning")]
    pub async fn close_cached(&self) -> usize {
        let mut cache = self.connections.lock().await;
        for c in cache.values() { c.close(0u32.into(), b"dev"); }
        let n = cache.len();
        cache.clear();
        n
    }

    pub fn fingerprint(&self) -> &str {
        &self.cert_fingerprint
    }

    /// Connect to a remote peer, verifying its certificate fingerprint.
    pub async fn connect(&self, addr: SocketAddr, fingerprint: &str) -> Result<Connection> {
        let client_config = cert::make_client_config(fingerprint, Some((self.identity.0.clone(), self.identity.1.clone_key())))?;
        let conn = self
            .endpoint
            .connect_with(client_config, addr, "droplink.local")?
            .await
            .with_context(|| format!("QUIC connect to {}", addr))?;
        Ok(conn)
    }

    /// Return a cached connection or create a new one.
    pub async fn get_or_connect(
        &self,
        addr: SocketAddr,
        fingerprint: &str,
    ) -> Result<Connection> {
        let key = addr.to_string();
        {
            let cache = self.connections.lock().await;
            if let Some(conn) = cache.get(&key) {
                // Check if connection is still alive
                if conn.close_reason().is_none() {
                    return Ok(conn.clone());
                }
            }
        }
        let conn = self.connect(addr, fingerprint).await?;
        // New client-side connection: kick off the diagnostics logger once
        // per connection (the cache path above skips this on reuse).
        spawn_stats_logger(conn.clone(), "client".to_string());
        {
            let mut cache = self.connections.lock().await;
            cache.insert(key, conn.clone());
        }
        Ok(conn)
    }

    /// Accept incoming connections in a loop until cancelled.
    ///
    /// Al cancel NON chiudiamo l'Endpoint: il transport è un singleton
    /// (`OnceLock` in state.rs) e può essere riusato da
    /// `server::respawn_quic_accept` per ri-spawnare un nuovo accept
    /// loop sullo stesso endpoint. Chiudere qui significherebbe rendere
    /// il respawn non funzionante (endpoint closed = accept ritorna None).
    pub async fn accept_loop(self: Arc<Self>, state: SharedState, cancel: CancellationToken) {
        loop {
            tokio::select! {
                _ = cancel.cancelled() => {
                    tracing::info!("[QUIC] Accept loop terminato (endpoint rimane attivo per respawn)");
                    break;
                }
                incoming = self.endpoint.accept() => {
                    let Some(incoming) = incoming else {
                        tracing::warn!("[QUIC] Endpoint chiuso — accept loop terminato");
                        break;
                    };
                    let Some(permit) = crate::conn_limit::admit_quic(&incoming) else {
                        incoming.refuse();
                        continue;
                    };
                    let state = state.clone();
                    tokio::spawn(async move {
                        let _permit = permit;
                        match incoming.await {
                            Ok(conn) => {
                                handle_connection(conn, state).await;
                            }
                            Err(e) => {
                                tracing::debug!("[QUIC] Incoming connection failed: {}", e);
                            }
                        }
                    });
                }
            }
        }
    }
}

// ─── Connection stats logger ───────────────────────────────────

/// Spawn a background task that periodically logs Quinn's per-connection
/// stats while a transfer is in flight. Cheap (~1 read of atomics) and
/// auto-terminates once the connection is closed, so it's safe to leave
/// running for the whole lifetime of each QUIC connection.
///
/// Output is emitted at `debug` level — enable with `RUST_LOG=droplink_core::quic=debug`
/// to diagnose throughput regressions:
///  - if `cwnd` stays small (well under `send_window` = 64 MB) → BBR/pacing ramp-up
///  - if `cwnd` is large but throughput is low → flow control or disk bottleneck
///  - rising `lost_pkts` / `cong_events` → real LAN packet loss (switch, wifi retries)
///
/// NOTE: Quinn 0.11.x does not expose "bytes in flight" in its public API
/// (`PathStats`). `sent_bytes`/`lost_bytes` + `cwnd` are the closest proxies.
fn spawn_stats_logger(conn: Connection, tag: String) {
    tokio::spawn(async move {
        let remote = conn.remote_address();
        loop {
            // Stop as soon as the connection is gone.
            if conn.close_reason().is_some() {
                break;
            }
            let s = conn.stats();
            let rtt_us = s.path.rtt.as_micros();
            tracing::debug!(
                "[QUIC-STATS] {} {} rtt={:.2}ms cwnd={}KB sent_pkts={} sent_bytes={}KB lost_pkts={} lost_bytes={}KB cong_events={} black_holes={} path_mtu={}",
                tag,
                remote,
                (rtt_us as f64) / 1000.0,
                s.path.cwnd / 1024,
                s.path.sent_packets,
                s.udp_tx.bytes / 1024,
                s.path.lost_packets,
                s.path.lost_bytes / 1024,
                s.path.congestion_events,
                s.path.black_holes_detected,
                s.path.current_mtu,
            );
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
}

/// Attesa del pull ripreso dopo una caduta di rete. Misurato con tc: il mittente perde
/// la connessione 35-45 s dopo la caduta, i 3 tentativi del destinatario partono a
/// +0, +35 e +62 s e l'ultimo rinuncia verso +88 s. Con 60 s la grazia arriva oltre.
const RESUME_GRACE: std::time::Duration = std::time::Duration::from_secs(60);

// ─── Sender helpers: file → QUIC via io::copy ────────────────

/// Outcome of `stream_file_to_quic`.
pub enum TransferError {
    CancelledLocally,
    CancelledByRemote,
    IoError(String),
}

/// AsyncRead wrapper that counts bytes read and checks for local cancel.
///
/// On each `poll_read`:
///  - If `entry.tracker.cancelled` is true → returns `Err(Interrupted)`
///  - Otherwise delegates to the inner reader and increments the
///    progress tracker atomically.
struct CountingReader<R> {
    inner: R,
    entry: std::sync::Arc<crate::transfer::TransferEntry>,
    started_at: std::time::Instant,
}

impl<R: tokio::io::AsyncRead + Unpin> tokio::io::AsyncRead for CountingReader<R> {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        if self.entry.tracker.cancelled.load(std::sync::atomic::Ordering::Relaxed) {
            return std::task::Poll::Ready(Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                crate::transfer::CANCEL_LOCAL_MSG,
            )));
        }
        let before = buf.filled().len();
        let result = std::pin::Pin::new(&mut self.inner).poll_read(cx, buf);
        if let std::task::Poll::Ready(Ok(())) = &result {
            let n = buf.filled().len() - before;
            if n > 0 {
                self.entry.tracker.add_bytes(
                    n as u64,
                    std::time::Instant::now(),
                    self.started_at,
                );
            }
        }
        result
    }
}

/// Stream a file range `[range_start, range_start + content_length)` to a
/// QUIC `SendStream` using `tokio::io::copy_buf`.
///
/// BufReader capacity scales with file size to balance throughput vs RAM:
///   - ≤ 1 MB   →  64 KB  (small files, no waste)
///   - ≤ 64 MB  → 256 KB  (default sweet spot)
///   - ≤ 512 MB →   1 MB  (large files, fewer syscalls)
///   - > 512 MB →   2 MB  (very large files, max throughput)
///
/// Progress bytes are tracked atomically via `CountingReader` (consumed by
/// the `TransferSession`'s 1 Hz progress reporter). Local cancel is detected
/// inside `poll_read`; remote cancel (STOP_SENDING) propagates naturally as
/// `io::ErrorKind::ConnectionReset` from Quinn's `AsyncWrite` impl.
pub(crate) async fn stream_file_to_quic(
    send: &mut (impl tokio::io::AsyncWrite + Unpin),
    file_path: &std::path::Path,
    vzip: Option<&std::sync::Arc<crate::vzip::VirtualZip>>,
    range_start: u64,
    content_length: u64,
    entry: &std::sync::Arc<crate::transfer::TransferEntry>,
    started_at: std::time::Instant,
) -> Result<u64, TransferError> {
    use tokio::io::AsyncReadExt;

    // Open file (or virtual archive) at range start
    let file = crate::state::open_shared(file_path, vzip, range_start)
        .await
        .map_err(|e| TransferError::IoError(format!("open file: {e}")))?;

    // BufReader capacity scales with content_length
    let buf_capacity = buf_capacity_for(content_length);

    // File → CountingReader (progress + cancel) → BufReader → Take(limit)
    let counting = CountingReader {
        inner: file,
        entry: entry.clone(),
        started_at,
    };
    let mut reader = tokio::io::BufReader::with_capacity(buf_capacity, counting)
        .take(content_length);

    // Un peer vivo che smette di leggere non tiene il permesso di download:
    // 120 s senza byte nuovi letti dal file chiudono lo stream.
    let stalled = async {
        let mut last = u64::MAX;
        loop {
            let now = entry.tracker.bytes_transferred.load(std::sync::atomic::Ordering::Relaxed);
            if now == last {
                break;
            }
            last = now;
            tokio::time::sleep(std::time::Duration::from_secs(120)).await;
        }
    };
    // Annullato mentre la scrittura è ferma su una connessione morta (pull superato dalla
    // ripresa, BUG-32): `CountingReader` non viene più letto e non vedrebbe il flag.
    let cancelled = async {
        while !entry.tracker.cancelled.load(std::sync::atomic::Ordering::Relaxed) {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
    };
    let copied = tokio::select! {
        r = tokio::io::copy_buf(&mut reader, send) => r,
        _ = stalled => Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "peer fermo")),
        _ = cancelled => Err(std::io::Error::new(std::io::ErrorKind::Interrupted, crate::transfer::CANCEL_LOCAL_MSG)),
    };
    match copied {
        Ok(n) => Ok(n),
        Err(e) => classify_copy_error(e),
    }
}

/// Capacità del BufReader in base alla lunghezza del range (vedi `stream_file_to_quic`).
fn buf_capacity_for(content_length: u64) -> usize {
    match content_length {
        0..=1_048_576 => 64 * 1024,            //  ≤ 1 MB  →  64 KB
        1_048_577..=67_108_864 => 256 * 1024,   //  ≤ 64 MB → 256 KB
        67_108_865..=536_870_912 => 1024 * 1024, // ≤ 512 MB →   1 MB
        _ => 2 * 1024 * 1024,                    // > 512 MB →   2 MB
    }
}

/// Classify an io::Error from copy_buf into a TransferError.
fn classify_copy_error(e: std::io::Error) -> Result<u64, TransferError> {
    // Interrupted → local cancel (from CountingReader)
    if e.kind() == std::io::ErrorKind::Interrupted {
        return Err(TransferError::CancelledLocally);
    }
    // ConnectionReset → check if it's WriteError::Stopped (remote cancel)
    if e.kind() == std::io::ErrorKind::ConnectionReset {
        if let Some(source) = e.into_inner() {
            if let Some(we) = source.downcast_ref::<quinn::WriteError>() {
                if matches!(we, quinn::WriteError::Stopped(c) if u64::from(*c) == CANCEL_BY_LOCAL as u64) {
                    return Err(TransferError::CancelledByRemote);
                }
            }
        }
        return Err(TransferError::CancelledByRemote);
    }
    Err(TransferError::IoError(format!("copy_buf: {e}")))
}

// ─── Connection handler ────────────────────────────────────────

async fn handle_connection(conn: Connection, state: SharedState) {
    let remote = conn.remote_address();
    tracing::debug!("[QUIC] Connessione accettata da {}", remote);

    // Periodic stats logger for throughput diagnostics. Server-side tag.
    spawn_stats_logger(conn.clone(), "server".to_string());
    #[cfg(feature = "dev-tuning")]
    crate::dev_api::note_conn(&conn);

    // Accept bi-directional streams (requests, status polls, downloads)
    loop {
        match conn.accept_bi().await {
            Ok((send, recv)) => {
                let (state, conn) = (state.clone(), conn.clone());
                tokio::spawn(async move {
                    if let Err(e) = handle_stream(send, recv, state, conn).await {
                        tracing::debug!("[QUIC] Stream error da {}: {}", remote, e);
                    }
                });
            }
            Err(quinn::ConnectionError::ApplicationClosed(_)) => break,
            Err(quinn::ConnectionError::LocallyClosed) => break,
            Err(e) => {
                tracing::debug!("[QUIC] Connection error da {}: {}", remote, e);
                break;
            }
        }
    }
}

// ─── Stream dispatchers ───────────────────────────────────────

/// Dispatch a bi-directional stream.
async fn handle_stream(
    send: SendStream,
    mut recv: RecvStream,
    state: SharedState,
    conn: Connection,
) -> Result<()> {
    let remote = conn.remote_address();
    let mut opcode_buf = [0u8; 1];
    tokio::time::timeout(READ_DEADLINE, recv.read_exact(&mut opcode_buf))
        .await
        .context("opcode timeout")?
        .context("read opcode")?;

    match opcode_buf[0] {
        OP_TRANSFER_REQ => handle_transfer_request(send, recv, state, remote).await,
        OP_DOWNLOAD_REQ => handle_download(send, recv, state, remote.ip()).await,
        OP_STATUS_POLL => handle_status_poll(send, recv, state).await,
        OP_PAIR => crate::clipboard::handle_pair(send, recv, conn).await,
        OP_CLIPBOARD => crate::clipboard::handle_clip(send, recv, conn).await,
        other => {
            tracing::warn!("[QUIC] Opcode sconosciuto: 0x{:02x}", other);
            Ok(())
        }
    }
}

// ─── Wire protocol helpers ─────────────────────────────────────

/// Write [opcode][4B metadata_len BE][metadata JSON] to a send stream.
pub async fn write_header(
    send: &mut SendStream,
    opcode: u8,
    metadata: &serde_json::Value,
) -> Result<()> {
    let meta_bytes = serde_json::to_vec(metadata)?;
    let len = (meta_bytes.len() as u32).to_be_bytes();
    send.write_all(&[opcode]).await?;
    send.write_all(&len).await?;
    send.write_all(&meta_bytes).await?;
    Ok(())
}

/// Read [4B metadata_len BE][metadata JSON] from a recv stream (opcode already consumed).
pub async fn read_metadata(recv: &mut RecvStream) -> Result<serde_json::Value> {
    let read = async {
        let mut len_buf = [0u8; 4];
        recv.read_exact(&mut len_buf).await.context("read meta len")?;
        let len = u32::from_be_bytes(len_buf) as usize;
        if len > 64 * 1024 {
            anyhow::bail!("metadata too large: {} bytes", len);
        }
        let mut meta_buf = vec![0u8; len];
        recv.read_exact(&mut meta_buf).await.context("read meta body")?;
        Ok(serde_json::from_slice(&meta_buf)?)
    };
    tokio::time::timeout(READ_DEADLINE, read).await.context("read meta timeout")?
}

/// Write a JSON response on a send stream (no opcode, just len + json).
pub async fn write_response(send: &mut SendStream, data: &serde_json::Value) -> Result<()> {
    write_frame(send, data).await?;
    send.finish()?;
    Ok(())
}

/// Come `write_response`, ma lo stream resta aperto per altri messaggi.
pub async fn write_frame(send: &mut SendStream, data: &serde_json::Value) -> Result<()> {
    let bytes = serde_json::to_vec(data)?;
    let len = (bytes.len() as u32).to_be_bytes();
    send.write_all(&len).await?;
    send.write_all(&bytes).await?;
    Ok(())
}

/// Read a JSON response from a recv stream (no opcode, just len + json).
pub async fn read_response(recv: &mut RecvStream) -> Result<serde_json::Value> {
    let mut len_buf = [0u8; 4];
    recv.read_exact(&mut len_buf)
        .await
        .context("read response len")?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > 64 * 1024 {
        anyhow::bail!("response too large: {} bytes", len);
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf)
        .await
        .context("read response body")?;
    Ok(serde_json::from_slice(&buf)?)
}

// ─── Stream handlers (server-side) ─────────────────────────────

async fn handle_transfer_request(
    mut send: SendStream,
    mut recv: RecvStream,
    state: SharedState,
    remote: std::net::SocketAddr,
) -> Result<()> {
    let meta = read_metadata(&mut recv).await?;

    let request_id = meta["request_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let sender_name = meta["sender_name"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    // Il destinatario scarica dall'indirizzo reale della connessione: quello che il
    // mittente dichiara può essere sbagliato (VPN, cambio di rete) o di un'altra macchina.
    let sender_ip = remote.ip().to_canonical().to_string();
    let sender_port = meta["sender_port"].as_u64().unwrap_or(0) as u16;
    let password_protected = meta["password_protected"].as_bool().unwrap_or(false);
    let pull_capable = meta["pull_capable"].as_bool().unwrap_or(false);

    // Piggyback learning: if the sender included its QUIC cert fingerprint
    // in the request metadata, teach it to PeerManager now. This covers the
    // asymmetric discovery case where mDNS propagated our TXT to them but
    // not theirs to us — without this, we'd fail to open a QUIC connection
    // back toward the sender (e.g. during pull download).
    if sender_port != 0 {
        if let Some(sender_fp) = meta["sender_fingerprint"].as_str() {
            crate::peer_manager::learn_fingerprint(
                &sender_ip,
                sender_port,
                sender_fp,
                Some(&sender_name),
            );
        }
    }

    let files: Vec<crate::types::FilePreview> = meta["files"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|f| serde_json::from_value(f.clone()).ok())
                .collect()
        })
        .unwrap_or_default();

    let req = crate::types::TransferRequest {
        request_id: request_id.clone(),
        sender_name,
        sender_ip,
        sender_port,
        files,
        password_protected,
        status: crate::types::TransferRequestStatus::Pending,
        created_at: Some(std::time::Instant::now()),
    };

    // TT-04: sweep + rate-limit + insert + emit condivisi col path HTTP.
    let accepted = {
        let mut s = state.write().await;
        s.register_transfer_request(req)
    };
    if !accepted {
        let resp = serde_json::json!({"status": "rejected", "reason": "too_many_requests"});
        write_response(&mut send, &resp).await?;
        return Ok(());
    }

    tracing::info!(
        "[QUIC] Transfer request received: {} pull_capable={}",
        request_id,
        pull_capable
    );

    // Advertise our own fingerprint back to the sender so the piggyback
    // learning is symmetric (covers the opposite asymmetric-discovery case).
    let own_fp = crate::state::get_quic_transport()
        .map(|t| t.fingerprint().to_string())
        .unwrap_or_default();
    let resp = serde_json::json!({
        "status": "pending",
        "request_id": request_id,
        "pull_accepted": pull_capable,
        "receiver_fingerprint": own_fp,
    });
    write_response(&mut send, &resp).await
}

async fn handle_download(
    mut send: SendStream,
    mut recv: RecvStream,
    state: SharedState,
    peer_ip: std::net::IpAddr,
) -> Result<()> {
    use crate::transfer::{TransferDirection, TransferNetwork, TransferSession};

    let meta = read_metadata(&mut recv).await?;
    // Il client non invia altro: il lato di ricezione non accumula dati non letti.
    let _ = recv.stop(0u8.into());

    let file_id = meta["file_id"].as_str().unwrap_or_default().to_string();
    #[cfg(feature = "dev-tuning")]
    if file_id.starts_with("bench:") && crate::dev_api::token_ok(meta["token"].as_str()) {
        return crate::dev_api::serve_quic_bench(send, &file_id).await;
    }
    let range_start = meta["range_start"].as_u64().unwrap_or(0);
    let range_end = meta["range_end"].as_u64();

    // TT-09: simmetria col path HTTP — rifiuta i file_id cancellati
    // dall'utente (cancel_all popola rejected_file_ids).
    if crate::transfer::is_download_rejected(&file_id) {
        let resp = serde_json::json!({"error": "rejected"});
        write_response(&mut send, &resp).await?;
        return Ok(());
    }

    // Look up file + semaforo download condiviso col path HTTP.
    // Il pull serve solo i file offerti a un peer: un id letto da /files non basta,
    // perché qui non c'è il controllo password delle route HTTP. Il bench di sviluppo
    // scarica condivisioni normali, quindi le build dev-tuning restano aperte.
    let (dl_semaphore, file_path, file_size, file_name, vzip) = {
        let s = state.read().await;
        match s.shared_files.get(&file_id) {
            Some(sf) if sf.peer_only || cfg!(feature = "dev-tuning") => (
                s.download_semaphore.clone(),
                sf.path.clone(),
                sf.entry.size,
                sf.entry.name.clone(),
                sf.vzip.clone(),
            ),
            _ => {
                let resp = serde_json::json!({"error": "file_not_found"});
                write_response(&mut send, &resp).await?;
                return Ok(());
            }
        }
    };

    // TT-09: limite concorrenza download. Oltre il limite il pull aspetta il suo turno
    // invece di essere rifiutato: un invio di molti file arriva intero. Il ModeHold
    // tiene aperta la sessione del mittente mentre i pull in coda aspettano.
    let _mode_hold = crate::transfer::hold_transfer_mode();
    let Ok(_dl_permit) = dl_semaphore.acquire_owned().await else {
        return Ok(());
    };

    let actual_end = range_end.unwrap_or(file_size);
    if range_start > actual_end || actual_end > file_size {
        write_response(&mut send, &serde_json::json!({"error": "invalid_range"})).await?;
        return Ok(());
    }
    let content_length = actual_end - range_start;

    // Prima di registrare il nuovo: la sessione lo vede come ripresa di quello superato.
    // L'hold tiene il transfer mode tra la chiusura del pull vecchio e la registrazione del nuovo.
    let resume = crate::transfer::supersede_sending(&file_id, peer_ip);
    let transfer_id = format!("quic-pull-send-{}", uuid::Uuid::new_v4());
    let session = TransferSession::new(
        transfer_id,
        file_name,
        TransferDirection::Sending,
        TransferNetwork::Lan,
        actual_end,
        crate::api::peer_for_file(&file_id),
        Some(file_id.clone()), // la ripresa del pull si riconosce dal file_id
    );
    drop(resume);
    // Una ripresa parte dai byte già consegnati: il riepilogo conta tutto il file.
    session.entry.tracker.resume_at(range_start);
    *session.entry.peer_ip.lock().unwrap() = Some(peer_ip);

    // Send metadata response
    let resp = serde_json::json!({
        "file_size": file_size,
        "range_start": range_start,
        "range_end": actual_end,
        "content_length": content_length,
    });
    let resp_bytes = serde_json::to_vec(&resp)?;
    let len = (resp_bytes.len() as u32).to_be_bytes();
    send.write_all(&len).await?;
    send.write_all(&resp_bytes).await?;

    // Stream file → QUIC via io::copy
    match stream_file_to_quic(
        &mut send, &file_path, vzip.as_ref(), range_start, content_length,
        &session.entry, session.started_at,
    ).await {
        Ok(_) => {
            send.finish()?;
            session.complete_ok();
            // Rimuovi il file dallo share dopo un pull completato con successo.
            // Evita che file condivisi via direct-send peer restino nello shared_files
            // e vengano serviti anche nelle sessioni browser successive.
            // Un intervallo vuoto o parziale non è una consegna: la condivisione resta.
            if content_length > 0 && actual_end == file_size {
                let mut s = state.write().await;
                let temp_dir = crate::paths::temp_dir();
                if let Some(sf) = s.shared_files.remove(&file_id) {
                    if sf.path.starts_with(&temp_dir) {
                        let _ = tokio::fs::remove_file(&sf.path).await;
                        tracing::info!("[QUIC] Cleaned shared temp file after pull: {:?}", sf.path);
                    }
                }
                s.notify_discovery_status();
            }
        }
        Err(TransferError::CancelledLocally) => {
            let _ = send.reset(quinn::VarInt::from_u32(CANCEL_BY_LOCAL));
            session.complete_cancelled(crate::transfer::CANCEL_LOCAL_MSG);
        }
        Err(TransferError::CancelledByRemote) => {
            session.complete_cancelled(crate::transfer::CANCEL_BY_RECEIVER_MSG);
        }
        Err(TransferError::IoError(e)) => {
            // Rete caduta a metà: il destinatario riprende con un nuovo pull dello stesso
            // file. La sessione resta aperta per RESUME_GRACE, così l'esito del mittente
            // è quello della ripresa e non un fallimento anticipato.
            // Un pull già superato dalla ripresa non apre un'altra attesa.
            // Né un file non più condiviso: chi è tornato alla home non aspetta la ripresa (BUG-35).
            if !session.entry.tracker.cancelled.load(std::sync::atomic::Ordering::Relaxed)
                && state.read().await.shared_files.contains_key(&file_id)
            {
                crate::transfer::hold_for_resume(&file_id, &peer_ip.to_string(), RESUME_GRACE);
            }
            session.complete_failed(format!("{}: {e}", crate::transfer::CONNECTION_LOST_MSG));
        }
    }

    Ok(())
}

async fn handle_status_poll(
    mut send: SendStream,
    mut recv: RecvStream,
    state: SharedState,
) -> Result<()> {
    let meta = read_metadata(&mut recv).await?;
    let request_id = meta["request_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let mut s = state.write().await;
    s.sweep_expired_requests();

    let status_str = match s.request_statuses.get(&request_id) {
        Some(status) => match status {
            crate::types::TransferRequestStatus::Pending => "pending",
            crate::types::TransferRequestStatus::Accepted => "accepted",
            crate::types::TransferRequestStatus::Rejected => "rejected",
            crate::types::TransferRequestStatus::Expired => "expired",
        },
        None => "not_found",
    };
    drop(s);

    let resp = serde_json::json!({"status": status_str});
    write_response(&mut send, &resp).await
}

// handle_download_all and handle_download_parallel were removed.
// All downloads go through handle_download (single stream, single file).
// Quinn's multiplexer handles internal chunking/pacing via BBR.

#[cfg(test)]
mod tests {
    use super::*;

    /// BUG-27: dopo il cambio porta la porta UDP vecchia è libera e l'Endpoint ascolta sulla nuova.
    #[tokio::test]
    async fn rebind_libera_la_porta_vecchia() {
        let free = || std::net::UdpSocket::bind("0.0.0.0:0").unwrap().local_addr().unwrap().port();
        let (a, b) = (free(), free());
        let dir = std::env::temp_dir().join(format!("dl-quic-rebind-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let t = QuicTransport::new(a, &dir).unwrap();
        assert!(std::net::UdpSocket::bind(("0.0.0.0", a)).is_err(), "A occupata dall'Endpoint");
        // BUG-34: una connessione chiusa rimasta in cache non deve trattenere la porta A.
        let c = free();
        let t2 = QuicTransport::new(c, &dir).unwrap();
        let ep2 = t2.endpoint.clone();
        tokio::spawn(async move { while let Some(i) = ep2.accept().await { let _ = i.await; } });
        let conn = t.get_or_connect(SocketAddr::from(([127, 0, 0, 1], c)), t2.fingerprint()).await.unwrap();
        conn.close(0u32.into(), b"");
        drop(conn);
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        t.rebind(b).await.unwrap();
        assert_eq!(t.endpoint.local_addr().unwrap().port(), b);
        std::net::UdpSocket::bind(("0.0.0.0", a)).expect("A libera dopo il cambio porta");
        t.rebind(a).await.expect("ritorno alla porta di prima");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lan_transport_config_con_offload_false() {
        let prev = crate::tuning::get();
        let mut t = (*prev).clone();
        t.quic_segmentation_offload = false;
        crate::tuning::set(t);
        // quinn 0.11 non espone un getter per l'offload: qui verifichiamo che
        // la config si costruisca con il valore di tuning a false.
        let _cfg = lan_transport_config();
        assert!(!crate::tuning::get().quic_segmentation_offload);
        crate::tuning::set((*prev).clone());
    }

    /// Server QUIC di loopback con un file condiviso: ritorna la risposta a un
    /// OP_DOWNLOAD_REQ e il corpo ricevuto.
    /// `busy`: tutti i permessi di download sono occupati e si liberano dopo 300 ms.
    async fn download_req(peer_only: bool, busy: bool) -> (serde_json::Value, Vec<u8>) {
        let dir = std::env::temp_dir().join(format!("droplink_quic_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("f.txt");
        std::fs::write(&path, b"segreto").unwrap();
        let state: SharedState = Arc::new(tokio::sync::RwLock::new(crate::state::CoreState::new(Default::default())));
        let id = {
            let mut s = state.write().await;
            let (id, _) = s.register_shared_file(path, "f.txt".into(), 7, "text/plain".into());
            s.shared_files.get_mut(&id).unwrap().peer_only = peer_only;
            id
        };
        if busy {
            let sem = state.read().await.download_semaphore.clone();
            let all = sem.clone().acquire_many_owned(sem.available_permits() as u32).await.unwrap();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                drop(all);
            });
        }

        let (cert, key) = cert::generate_self_signed().unwrap();
        let fp = cert::fingerprint(&cert);
        let srv = Endpoint::server(cert::make_server_config(cert, key).unwrap(), "127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = srv.local_addr().unwrap();
        let served = tokio::spawn(async move {
            if let Ok(conn) = srv.accept().await.unwrap().await {
                handle_connection(conn, state).await;
            }
        });
        let mut ep = Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
        ep.set_default_client_config(cert::make_client_config(&fp, None).unwrap());
        let conn = ep.connect(addr, "droplink.local").unwrap().await.unwrap();
        let (mut send, mut recv) = conn.open_bi().await.unwrap();
        write_header(&mut send, OP_DOWNLOAD_REQ, &serde_json::json!({ "file_id": id })).await.unwrap();
        send.finish().unwrap();
        let resp = read_response(&mut recv).await.unwrap();
        let body = recv.read_to_end(64).await.unwrap();
        conn.close(0u32.into(), b"fine");
        let _ = served.await;
        std::fs::remove_dir_all(&dir).ok();
        (resp, body)
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)] // il pull registra un transfer Lan: serializza con TRANSFER_MODE
    async fn download_req_serve_solo_i_file_offerti_a_un_peer() {
        let _lifecycle_guard = crate::service_lifecycle::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Una condivisione via link non si scarica da QUIC: qui manca il controllo password.
        // Le build dev-tuning restano aperte per il bench.
        #[cfg(not(feature = "dev-tuning"))]
        assert_eq!(download_req(false, false).await.0["error"], "file_not_found");
        let (resp, body) = download_req(true, false).await;
        assert_eq!(resp["file_size"], 7);
        assert_eq!(body, b"segreto");
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)] // il pull registra un transfer Lan: serializza con TRANSFER_MODE
    async fn download_req_oltre_il_limite_aspetta_invece_di_rifiutare() {
        let _lifecycle_guard = crate::service_lifecycle::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (resp, body) = download_req(true, true).await;
        assert_eq!(resp["file_size"], 7);
        assert_eq!(body, b"segreto");
    }
}

