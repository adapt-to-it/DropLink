use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post, put},
    Router,
};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use percent_encoding::percent_decode_str;
use tower_http::services::ServeDir;

use crate::state::SharedState;
use crate::transfer::{self, TransferDirection, TransferEntry, TransferNetwork, TransferState};

/// Cleanup guard: quando lo stream viene droppato (client disconnect o fine naturale),
/// `Drop` esegue il cleanup del transfer. Risolve il problema dove `async_stream::stream!`
/// non esegue il codice dopo l'ultimo `yield` se hyper droppa il generatore.
struct DownloadCleanupGuard {
    state: SharedState,
    download_id: String,
    file_id: String,
    transfer_id: String,
    transfer_entry: Arc<TransferEntry>,
    counter: Arc<AtomicU64>,
    expected_bytes: u64,
    had_error: bool,
    /// This connection is part of a shared range transfer (parallel download).
    is_shared_range: bool,
    _dl_permit: tokio::sync::OwnedSemaphorePermit,
    /// Istante di inizio streaming (per calcolo throughput nel drop).
    stream_started_at: Instant,
    /// Capacity del BufReader (diagnostica).
    buf_capacity: usize,
}

impl Drop for DownloadCleanupGuard {
    fn drop(&mut self) {
        let bytes_sent = self.counter.load(Ordering::Relaxed);
        let was_cancelled = self.transfer_entry.tracker.cancelled.load(Ordering::Relaxed);

        // Throughput summary — stampato sempre alla fine del download (ok, cancel, errore).
        let total_secs = self.stream_started_at.elapsed().as_secs_f64();
        let mbps = if total_secs > 0.0 {
            (bytes_sent as f64 / total_secs) / (1024.0 * 1024.0)
        } else {
            0.0
        };
        tracing::info!(
            "[PerfDiag] download_stream_done: transfer_id={} bytes={}/{} time={:.2}s avg_MBps={:.1} buf_capacity={}KB cancelled={} had_error={}",
            self.transfer_id, bytes_sent, self.expected_bytes, total_secs, mbps,
            self.buf_capacity / 1024, was_cancelled, self.had_error
        );

        if self.is_shared_range {
            // Range condiviso: non completare il transfer finché l'ultima connessione non disconnette.
            // Il client disconnect è normale (ha ricevuto la sua porzione).
            let served = self.transfer_entry.served_bytes.fetch_add(bytes_sent, Ordering::Relaxed) + bytes_sent;
            let remaining = transfer::detach_range(&self.transfer_id);
            let tracker_total = self.transfer_entry.tracker.bytes_transferred.load(Ordering::Relaxed);
            tracing::info!(
                "[DropLink] Range disconnect: download_id={}, bytes_sent_this_range={}, tracker_total={}, remaining_ranges={}, transfer_id={}",
                self.download_id, bytes_sent, tracker_total, remaining, self.transfer_id
            );

            if was_cancelled {
                // Cancellation si propaga subito
                transfer::complete(
                    &self.transfer_id,
                    TransferState::Cancelled,
                    Some("Trasferimento annullato".into()),
                );
            } else if remaining == 0 {
                // Ultima range disconnessa — verifica completamento.
                // NON usiamo tracker_total (bytes_transferred): è aggiornato ogni 256KB
                // e il flush nel generator potrebbe non eseguire se hyper droppa lo stream
                // prima del codice post-ultimo-yield. Per file < 256KB tracker_total è 0.
                //
                // Usiamo bytes_sent (counter atomico aggiornato ad ogni chunk yield) vs
                // expected_bytes (dimensione della porzione servita da questa connessione).
                // Se questa connessione ha servito tutti i byte senza errore e tutte le
                // altre sono già disconnesse (remaining == 0), il transfer è completato.
                if self.had_error {
                    transfer::complete(
                        &self.transfer_id,
                        TransferState::Failed,
                        Some("Errore I/O durante l'invio".into()),
                    );
                } else if bytes_sent < self.expected_bytes
                    || self.transfer_entry.min_range_start.load(Ordering::Relaxed).saturating_add(served)
                        < self.transfer_entry.tracker.total_bytes.load(Ordering::Relaxed)
                {
                    // L'ultima connessione non ha inviato tutti i suoi byte, o le
                    // connessioni non hanno coperto il file fino in fondo (sonda Range):
                    // il ricevente ha chiuso prima della fine.
                    tracing::warn!(
                        "[DropLink] Range disconnect prematuro: last_range_sent={}/{} — il ricevente ha annullato",
                        bytes_sent, self.expected_bytes
                    );
                    transfer::complete(
                        &self.transfer_id,
                        TransferState::Cancelled,
                        Some(transfer::CANCEL_BY_RECEIVER_MSG.into()),
                    );
                } else {
                    // Flush finale nel tracker per UI/progress (best effort, il transfer è già ok)
                    let total_expected = self.transfer_entry.tracker.total_bytes.load(Ordering::Relaxed);
                    let current = self.transfer_entry.tracker.bytes_transferred.load(Ordering::Relaxed);
                    if total_expected > 0 && current < total_expected {
                        let gap = total_expected - current;
                        self.transfer_entry.tracker.bytes_transferred.fetch_add(gap, Ordering::Relaxed);
                    }
                    transfer::complete(&self.transfer_id, TransferState::Completed, None);
                }
            }
            // Se remaining > 0, altre connessioni sono ancora attive — non fare nulla
        } else {
            // Non-range: logica originale
            if was_cancelled {
                transfer::complete(
                    &self.transfer_id,
                    TransferState::Cancelled,
                    Some("Trasferimento annullato".into()),
                );
            } else if self.had_error || bytes_sent < self.expected_bytes {
                let detail = if self.had_error {
                    "Errore I/O durante l'invio"
                } else {
                    "Connessione interrotta dal client"
                };
                tracing::warn!(
                    "[DropLink] Download interrotto: {} ({}/{} bytes)",
                    detail,
                    bytes_sent,
                    self.expected_bytes
                );
                transfer::complete(
                    &self.transfer_id,
                    TransferState::Failed,
                    Some(detail.into()),
                );
            } else {
                transfer::complete(&self.transfer_id, TransferState::Completed, None);
            }
        }

        // Rimuovi da active_downloads in background (Drop non è async)
        let state = self.state.clone();
        let dl_id = self.download_id.clone();
        let fid = self.file_id.clone();
        // Only clean up after a full-file download (not partial range requests).
        // For range requests expected_bytes is just the range portion, not the whole file.
        let full_file_served = !was_cancelled && !self.had_error
            && !self.is_shared_range
            && bytes_sent >= self.expected_bytes;
        tokio::task::spawn(async move {
            let mut s = state.write().await;
            s.active_downloads.remove(&dl_id);
            s.notify_discovery_status();
            drop(s);

            // Cleanup temp file 30s after full download (allows retries/resume)
            if full_file_served {
                tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                let temp_dir = crate::paths::temp_dir();
                // Read path under lock, then drop lock before blocking I/O
                let path_to_delete = {
                    let mut s = state.write().await;
                    if let Some(sf) = s.shared_files.get_mut(&fid) {
                        if !sf.cleaned && sf.path.starts_with(&temp_dir) {
                            sf.cleaned = true;
                            Some(sf.path.clone())
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                };
                if let Some(path) = path_to_delete {
                    let _ = tokio::fs::remove_file(&path).await;
                    tracing::info!("[DropLink] Cleaned temp file: {:?}", path);
                }
            }
        });
    }
}

/// Map I/O error kind to HTTP status code.
fn io_to_status(err: &std::io::Error) -> StatusCode {
    match err.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NOT_FOUND,
        std::io::ErrorKind::PermissionDenied => StatusCode::FORBIDDEN,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// AsyncRead wrapper for HTTP downloads: counts bytes read into both the
/// `DownloadCleanupGuard.counter` (used to decide Completed vs Cancelled on
/// body drop) and the transfer `ProgressTracker` (used by the 1 Hz reporter),
/// and propagates local cancel via `io::ErrorKind::Interrupted`.
///
/// Matches the QUIC `CountingReader` pattern (quic.rs:289) so the HTTP and
/// QUIC paths behave identically: the data loop does atomic increments only;
/// events are emitted off-path by `transfer::spawn_progress_reporter`.
struct CancellableCountingReader<R> {
    inner: R,
    entry: Arc<TransferEntry>,
    started_at: Instant,
    /// Shared counter with DownloadCleanupGuard — tracks bytes sent for THIS connection.
    counter: Arc<AtomicU64>,
    /// Running total for this connection (drives `tracker.update` in single-connection mode).
    sent: u64,
    /// True when multiple parallel range connections share the same TransferEntry.
    is_shared: bool,
}

impl<R: tokio::io::AsyncRead + Unpin> tokio::io::AsyncRead for CancellableCountingReader<R> {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        if self.entry.tracker.cancelled.load(Ordering::Relaxed) {
            return std::task::Poll::Ready(Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                crate::transfer::CANCEL_LOCAL_MSG,
            )));
        }
        let before = buf.filled().len();
        let result = std::pin::Pin::new(&mut self.inner).poll_read(cx, buf);
        if let std::task::Poll::Ready(Ok(())) = &result {
            let n = (buf.filled().len() - before) as u64;
            if n > 0 {
                self.sent += n;
                self.counter.store(self.sent, Ordering::Relaxed);
                // Tracker updates: add_bytes/update internally throttle EWMA recompute
                // to every 200ms, so calling on every poll_read is cheap (just an
                // atomic fetch_add plus a branch that early-returns most of the time).
                let now = Instant::now();
                let base = self.started_at;
                if self.is_shared {
                    self.entry.tracker.add_bytes(n, now, base);
                } else {
                    let total = self.sent;
                    self.entry.tracker.update(total, now, base);
                }
            }
        }
        result
    }
}

/// Stream wrapper that owns a `DownloadCleanupGuard` alongside a body stream.
/// When hyper drops the body (client disconnect, cancel, completion), the guard
/// is dropped with it — running its cleanup logic (transfer::complete, remove
/// from active_downloads, temp file cleanup after 30s for full downloads).
///
/// When the wrapped stream yields `None` (natural EOF: the file was fully read
/// and delivered to hyper), we mark the guard as completed by promoting the
/// byte counter to `expected_bytes`. This is necessary because the inner
/// `CancellableCountingReader` counts bytes READ from disk, which for the last
/// chunk can be less than the client-facing `.take(content_length)` limit due
/// to BufReader over-read buffering — without this promotion, the drop-time
/// check `bytes_sent < expected_bytes` would mis-classify a successful transfer
/// as "cancelled by receiver".
struct GuardedStream<S> {
    stream: S,
    guard: DownloadCleanupGuard,
    completed_naturally: bool,
}

impl<S: futures::Stream + Unpin> futures::Stream for GuardedStream<S> {
    type Item = S::Item;
    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        let poll = std::pin::Pin::new(&mut self.stream).poll_next(cx);
        if let std::task::Poll::Ready(None) = &poll {
            self.completed_naturally = true;
            let expected = self.guard.expected_bytes;
            self.guard.counter.store(expected, Ordering::Relaxed);
        }
        poll
    }
}

// ─── Web UI asset dir ─────────────────────────────────────────────
// La directory `web/` è bundled per-platform (Copy Files mac, folder reference
// iOS, Tauri resources Windows) e il path viene iniettato via
// `CoreConfig.web_ui_path` dall'init della platform. Nessun embed in-binary:
// modifiche a `web/` non invalidano la cache di cargo e non forzano rebuild.

/// Risolve la directory di asset web da cui servire la UI del link LAN.
/// Ordine: writable override (<data>/web-override) → config esplicita
/// (web_ui_path) → accanto all'executable → CWD.
/// L'override scritto dal nativo (hot-update) ha priorità sul bundle: questo
/// permette di pubblicare nuove UI senza rebuild dell'app.
/// Restituisce None se nessuna directory valida è stata trovata: in quel caso
/// il router monta handler che ritornano 503, segnalando un deployment errato.
fn resolve_web_assets_dir(configured: Option<String>) -> Option<String> {
    let override_dir = crate::remote::droplink_data_dir().join("web-override");
    if override_dir.join("index.html").is_file() {
        let p = override_dir.to_string_lossy().to_string();
        tracing::info!("[DropLink] web override attivo: {}", p);
        return Some(p);
    }

    if let Some(p) = configured.as_deref() {
        let path = std::path::Path::new(p);
        if path.is_dir() {
            if let Ok(entries) = std::fs::read_dir(path) {
                let names: Vec<String> = entries
                    .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().to_string()))
                    .collect();
                tracing::info!("[DropLink] web_ui_path = {} (contents: {:?})", p, names);
            }
            return Some(p.to_string());
        }
        tracing::warn!("[DropLink] web_ui_path '{}' non è una directory valida", p);
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let candidate = parent.join("web");
            if candidate.is_dir() {
                return Some(candidate.to_string_lossy().to_string());
            }
        }
    }

    let cwd_web = std::path::Path::new("web");
    if cwd_web.is_dir() {
        return Some("web".to_string());
    }

    None
}

/// Crea il router axum con tutte le route.
/// NOTA: deve essere chiamato da contesto async (non usa block_on).
pub async fn create_router(state: SharedState) -> Router {
    let (max_upload_bytes, web_path) = {
        let s = state.read().await;
        (
            s.config.max_upload_size_mb * 1024 * 1024,
            s.config.web_ui_path.clone(),
        )
    };

    let mut router = Router::new()
        .route("/health", get(health))
        .route("/status", get(server_status))
        .route("/auth", post(auth))
        .route("/files", get(list_files))
        .route("/download/all", get(download_all))
        .route("/download/{file_id}", get(download_file).head(download_file_head))
        .route(
            "/upload",
            post(upload_file).layer(DefaultBodyLimit::max(max_upload_bytes as usize)),
        )
        .route(
            "/upload/raw",
            put(upload_raw).layer(DefaultBodyLimit::max(max_upload_bytes as usize)),
        )
        .route("/upload/status", get(upload_resume_status))
        .route("/api/ping", get(ping_handler))
        .route("/api/transfer-request", post(handle_transfer_request))
        .route("/api/transfer-request/{request_id}/status", get(transfer_request_status));

    match resolve_web_assets_dir(web_path) {
        Some(dir) => {
            tracing::info!("[DropLink] Serving web UI da filesystem: {}", dir);
            let index_dir = dir.clone();
            let favicon_dir = dir.clone();
            let touch_icon_dir = dir.clone();
            router = router
                .route("/", get(move || index_from_fs(index_dir.clone())))
                .route("/favicon.ico", get(move || favicon_from_fs(favicon_dir.clone())))
                .route("/web/favicon-32.png", {
                    let d = dir.clone();
                    get(move || favicon_from_fs(d.clone()))
                })
                .route("/web/apple-touch-icon.png", get(move || apple_touch_icon_from_fs(touch_icon_dir.clone())))
                .nest_service("/web", ServeDir::new(&dir));
        }
        None => {
            tracing::error!(
                "[DropLink] web assets dir non trovata (web_ui_path non configurato \
                 e web/ non presente accanto all'eseguibile né nel CWD). \
                 La web UI del link LAN NON sarà servita."
            );
            router = router
                .route("/", get(web_assets_missing))
                .route("/favicon.ico", get(web_assets_missing))
                .route("/web/favicon-32.png", get(web_assets_missing))
                .route("/web/apple-touch-icon.png", get(web_assets_missing))
                .route("/web/{*path}", get(web_assets_missing));
        }
    }

    #[cfg(feature = "dev-tuning")]
    let router = router.merge(crate::dev_api::router());
    router.layer(axum::middleware::from_fn(same_site_only)).with_state(state)
}

/// Rifiuta le richieste che una pagina web estranea fa partire dal browser dell'utente.
/// `Host` deve essere un nome di questo dispositivo (DNS rebinding). Su una richiesta
/// che modifica stato, `Origin` deve coincidere con `Host` (upload cross-site).
/// I client non browser non mandano `Origin`; senza `Host` la richiesta passa.
async fn same_site_only(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let host = req.uri().authority().map(|a| a.as_str())
        .or_else(|| req.headers().get(header::HOST).and_then(|v| v.to_str().ok()))
        .unwrap_or("");
    let safe_method = matches!(*req.method(), axum::http::Method::GET | axum::http::Method::HEAD | axum::http::Method::OPTIONS);
    let origin_ok = safe_method || req.headers().get(header::ORIGIN).is_none_or(|o| {
        o.to_str().ok().and_then(|o| o.split_once("://")).is_some_and(|(_, a)| a.eq_ignore_ascii_case(host))
    });
    if !host_is_local(host) || !origin_ok {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(req).await
}

/// Vero per un indirizzo IP, un nome senza punti, un suffisso di rete locale o il nome
/// del certificato LAN. Un dominio pubblico, che un attaccante può far puntare qui, è falso.
fn host_is_local(host: &str) -> bool {
    const LOCAL_SUFFIXES: [&str; 6] = [".local", ".lan", ".home", ".internal", ".home.arpa", ".localdomain"];
    if host.is_empty() || host.starts_with('[') {
        return true;
    }
    let name = match host.rsplit_once(':') {
        Some((n, port)) if port.bytes().all(|b| b.is_ascii_digit()) => n,
        _ => host,
    }.to_ascii_lowercase();
    name.parse::<std::net::IpAddr>().is_ok()
        || !name.contains('.')
        || LOCAL_SUFFIXES.iter().any(|s| name.ends_with(s))
        || crate::lan_cert::covers_host(&name)
}

/// Avvia il server HTTP (web UI) e il QUIC transport (peer-to-peer).
/// HTTP resta sulla porta principale, QUIC su porta+1.
/// Ritorna un Future che gira finché il CancellationToken non viene attivato.
pub async fn start(state: SharedState) -> anyhow::Result<()> {
    let port = {
        let s = state.read().await;
        s.config.port
    };

    // Read separate cancel tokens for HTTP accept and QUIC accept in a
    // single lock scope so they are monotonically consistent. Each can
    // be cancelled independently by service_lifecycle during a transfer;
    // the global shutdown token cancels both via api::stop() fan-out.
    let (http_accept_cancel, quic_accept_cancel) = {
        let s = state.read().await;
        (s.http_accept_cancel.clone(), s.quic_accept_cancel.clone())
    };

    // ── QUIC transport (peer-to-peer) su porta+1 ────────────────
    let quic_port = port + 1;
    let data_dir = crate::remote::droplink_data_dir();
    let transport = match crate::state::get_quic_transport() {
        // Cambio porta (`update_config`): il transport è un singleton, l'Endpoint passa alla porta nuova.
        Some(t) => t.rebind(quic_port).await.map(|()| t.clone()),
        None => crate::quic::QuicTransport::new(quic_port, &data_dir).map(std::sync::Arc::new),
    };
    match transport {
        Ok(transport) => {
            crate::state::init_quic_transport(transport.clone());
            spawn_quic_accept_task(state.clone(), transport.clone(), quic_accept_cancel.clone());
            tracing::info!("[DropLink] QUIC transport avviato su porta {}", quic_port);

            // Re-announce mDNS with cert_fp now that QUIC transport is ready.
            // The initial announce may have happened before init_quic_transport,
            // so cert_fp was empty in the first TXT record. Usiamo un retry
            // con backoff esponenziale spawnato in background: tra il momento
            // in cui arriviamo qui e quello in cui `get_quic_transport()`
            // espone il transport al resto del core può esserci un gap.
            #[cfg(feature = "local-network")]
            {
                let state_clone = state.clone();
                tokio::spawn(async move {
                    re_announce_with_retry(state_clone, 5, |attempt| match attempt {
                        0 => std::time::Duration::from_millis(500),
                        1 => std::time::Duration::from_secs(1),
                        2 => std::time::Duration::from_secs(2),
                        3 => std::time::Duration::from_secs(4),
                        _ => std::time::Duration::from_secs(8),
                    })
                    .await;
                });
            }
        }
        Err(e) => {
            tracing::error!("[DropLink] QUIC transport fallito: {} — peer transfer non disponibile", e);
        }
    }

    // ── Certificato LAN: HTTPS e HTTP/3 sulla stessa porta, se il relay lo emette ──
    if let Err(e) = crate::h3::rebind(port) {
        tracing::error!("[HTTP/3] cambio porta fallito: {e:#}");
    }
    crate::lan_cert::spawn_renewal(port);

    // ── HTTP server (web UI) sulla porta principale ─────────────
    let app = create_router(state.clone()).await;
    // Al riavvio dell'app il processo precedente può tenere la porta ancora
    // per qualche secondo: senza retry il server HTTP non parte, mentre mDNS e
    // QUIC sì, e i peer rimuovono questo host al primo heartbeat. Attesa
    // massima: 20 tentativi ogni 0,5 s, cioè 10 s.
    let listener = bind_http_listener_with_retry(port, 20, 500).await?;
    HTTP_STARTED.store(true, std::sync::atomic::Ordering::SeqCst);
    tracing::info!("[DropLink] HTTP server in ascolto su {}", listener.local_addr()?);
    use axum::serve::ListenerExt;
    // Per-connection TCP tuning: NODELAY (Nagle off) + SO_SNDBUF 4 MB.
    // NODELAY: già applicato per ridurre latenza su frame piccoli (hyper header flush).
    // SO_SNDBUF: 2 MB impostati sul listener NON sono ereditati dai socket accept()
    // su macOS/Windows. Applicando qui, ogni connessione ottiene 4 MB di buffer di
    // invio in kernel space → meno stall TCP durante file transfer grandi (allineato
    // al send_window QUIC di 32 MB / 8 MB di base). Best effort: il kernel può
    // clampare a un massimo (es. net.core.wmem_max su Linux, SB_MAX su macOS).
    // Log SNDBUF effettivo sulle prime 3 connessioni (then silenzio per evitare spam).
    let sndbuf_log_counter = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let listener = listener.tap_io(move |tcp| {
        let tun = crate::tuning::get();
        let _ = tcp.set_nodelay(tun.http_tcp_nodelay);
        let sref = socket2::SockRef::from(&*tcp);
        // 8 MB: allineato al buffer UDP del QUIC transport. Su WiFi con latenza
        // intermittente, un SNDBUF piccolo causa stall periodici visibili in
        // Instruments come "reader fermo poi riparte". BDP WiFi a 600Mbps con
        // RTT 10ms = 750 KB; con burst di jitter fino a 100ms = 7.5 MB.
        let req = tun.http_tcp_sndbuf_mb * 1024 * 1024;
        let set_result = sref.set_send_buffer_size(req);
        let actual = sref.send_buffer_size().unwrap_or(0);
        let nodelay = tcp.nodelay().unwrap_or(false);
        let n = sndbuf_log_counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if n < 3 {
            tracing::info!(
                "[PerfDiag] tcp_accept #{}: requested_sndbuf={}KB actual_sndbuf={}KB nodelay={} set_ok={}",
                n, req / 1024, actual / 1024, nodelay, set_result.is_ok()
            );
        }
    });

    serve_http(listener, app, http_accept_cancel).await;
    tracing::info!("[DropLink] Shutdown server...");

    Ok(())
}

/// Come `axum::serve` con shutdown graduale, più un timeout sulla lettura
/// degli header: `axum::serve` non imposta il timer di hyper, e una
/// connessione con header a metà restava aperta per sempre.
///
/// Con il certificato LAN installato la stessa porta serve anche HTTPS: un
/// primo byte 0x16 (TLS ClientHello) passa per il TLS, il resto resta HTTP.
pub(crate) async fn serve_http<L>(mut listener: L, app: Router, cancel: tokio_util::sync::CancellationToken)
where
    L: axum::serve::Listener<Io = tokio::net::TcpStream>,
{
    use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
    use hyper_util::service::TowerToHyperService;
    const HANDSHAKE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
    let mut builder = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new());
    builder.http1().timer(TokioTimer::new()).header_read_timeout(HANDSHAKE_TIMEOUT);
    let tls_app = app.clone().layer(axum::middleware::map_response(alt_svc));
    crate::h3::spawn_accept(app.clone(), cancel.clone());
    let graceful = hyper_util::server::graceful::GracefulShutdown::new();
    loop {
        let io = tokio::select! {
            _ = cancel.cancelled() => break,
            (io, _) = listener.accept() => io,
        };
        // Solo reti locali: la condivisione vale per chi sta sulla stessa rete.
        let peer = match (io.peer_addr(), io.local_addr()) {
            (Ok(p), Ok(l)) if crate::network::addr_filter::is_local_network(p.ip(), Some(l.ip())) => p,
            _ => continue,
        };
        let Some(permit) = crate::conn_limit::HTTP.acquire(peer.ip()) else { continue };
        // Gli handler leggono l'indirizzo reale del client con `ConnectInfo`.
        let ext = axum::Extension(axum::extract::ConnectInfo(peer));
        let (builder, app, tls_app, watcher) =
            (builder.clone(), app.clone().layer(ext.clone()), tls_app.clone().layer(ext), graceful.watcher());
        tokio::spawn(async move {
            let _permit = permit;
            let mut first = [0u8; 1];
            let tls = match tokio::time::timeout(HANDSHAKE_TIMEOUT, io.peek(&mut first)).await {
                Ok(Ok(1)) if first[0] == 0x16 => crate::lan_cert::tls_config(),
                Ok(Ok(_)) => None,
                _ => return,
            };
            // Un client che smette di leggere non tiene occupati permessi e file.
            let io = crate::conn_limit::WriteStall::new(io);
            match tls {
                Some(cfg) => {
                    let accept = tokio_rustls::TlsAcceptor::from(cfg).accept(io);
                    let io = match tokio::time::timeout(HANDSHAKE_TIMEOUT, accept).await {
                        Ok(Ok(io)) => io,
                        Ok(Err(e)) => {
                            if let Some(rustls::Error::AlertReceived(a)) = e.get_ref().and_then(|e| e.downcast_ref()) {
                                crate::lan_cert::on_alert(*a);
                            }
                            return;
                        }
                        Err(_) => return,
                    };
                    let svc = TowerToHyperService::new(tls_app);
                    let _ = watcher.watch(builder.serve_connection_with_upgrades(TokioIo::new(io), svc).into_owned()).await;
                }
                None => {
                    let svc = TowerToHyperService::new(app);
                    let _ = watcher.watch(builder.serve_connection_with_upgrades(TokioIo::new(io), svc).into_owned()).await;
                }
            }
        });
    }
    drop(listener);
    graceful.shutdown().await;
}

/// Annuncia HTTP/3 sulle risposte HTTPS, se l'Endpoint è attivo.
async fn alt_svc(mut res: Response) -> Response {
    if let Some(port) = crate::h3::port() {
        if let Ok(v) = axum::http::HeaderValue::from_str(&format!("h3=\":{port}\"; ma=86400")) {
            res.headers_mut().insert(axum::http::header::ALT_SVC, v);
        }
    }
    res
}

// ─── Token query param ───────────────────────────────────────────

#[derive(serde::Deserialize)]
struct TokenQuery {
    #[serde(default)]
    token: Option<String>,
}

/// Check if a password is set and, if so, validate the token.
/// Returns Ok(()) if access is granted, Err(StatusCode) otherwise.
async fn require_token(state: &SharedState, token: &Option<String>) -> Result<(), StatusCode> {
    let s = state.read().await;
    if s.password_locked() {
        return Err(StatusCode::UNAUTHORIZED); // password obbligatoria senza password
    }
    if s.share_password.is_none() {
        return Ok(()); // no password set, free access
    }
    match token {
        Some(t) if s.auth_tokens.contains(t) => Ok(()),
        _ => Err(StatusCode::UNAUTHORIZED),
    }
}

// ─── Route handlers ──────────────────────────────────────────────

/// GET / — serve index.html dal bundle web assets della platform.
async fn index_from_fs(dir: String) -> Response {
    let path = std::path::Path::new(&dir).join("index.html");
    match tokio::fs::read_to_string(&path).await {
        Ok(content) => Html(content).into_response(),
        Err(err) => {
            tracing::error!("[DropLink] index.html non trovato in {}: {}", dir, err);
            (StatusCode::NOT_FOUND, "index.html mancante dal bundle web").into_response()
        }
    }
}

/// GET /favicon.ico — legge favicon-32.png dal bundle web.
async fn favicon_from_fs(dir: String) -> Response {
    let path = std::path::Path::new(&dir).join("favicon-32.png");
    match tokio::fs::read(&path).await {
        Ok(bytes) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "public, max-age=86400"),
            ],
            bytes,
        )
            .into_response(),
        Err(err) => {
            tracing::warn!("[DropLink] favicon-32.png non trovato in {}: {}", dir, err);
            (StatusCode::NOT_FOUND, "favicon non disponibile").into_response()
        }
    }
}

/// GET /web/apple-touch-icon.png — legge apple-touch-icon.png dal bundle web.
async fn apple_touch_icon_from_fs(dir: String) -> Response {
    let path = std::path::Path::new(&dir).join("apple-touch-icon.png");
    match tokio::fs::read(&path).await {
        Ok(bytes) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "public, max-age=86400"),
            ],
            bytes,
        )
            .into_response(),
        Err(err) => {
            tracing::warn!("[DropLink] apple-touch-icon.png non trovato in {}: {}", dir, err);
            (StatusCode::NOT_FOUND, "apple-touch-icon non disponibile").into_response()
        }
    }
}

/// Handler di fallback quando nessuna directory di asset web è disponibile.
/// Segnala un deployment mal configurato senza nascondere l'errore dietro asset embedded.
async fn web_assets_missing() -> impl IntoResponse {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        "DropLink web UI non disponibile: bundle 'web' non trovato. \
         Configura web_ui_path nella config del core o distribuisci la cartella 'web' \
         accanto all'eseguibile.",
    )
}

/// GET /health
/// Returns 503 when the local UI has moved away from the home screen
/// (accepting_peers = false), causing remote peers to mark this device
/// as unreachable and remove it from their discovered list.
async fn health() -> impl IntoResponse {
    if crate::state::is_accepting_peers() {
        (StatusCode::OK, "ok")
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "busy")
    }
}

/// GET /api/ping — Heartbeat endpoint per confermare che il peer e vivo.
/// Ritorna info base: status, display_name, version, os, port, pending_requests, cert_fp.
/// `cert_fp` e' il fingerprint SHA-256 del certificato QUIC self-signed, usato
/// come fallback quando l'annuncio mDNS arriva con TXT parziale (es. Bonjour
/// iOS che pubblica TXT senza cert_fp al primo pacchetto per timing del
/// core Rust). Consente al peer remoto di recuperare il cert_fp via HTTP
/// plain senza dipendere dal cache mDNS.
async fn ping_handler(State(state): State<SharedState>) -> impl IntoResponse {
    #[cfg(feature = "dev-tuning")]
    crate::dev_api::fault_delay().await;
    let s = state.read().await;
    let status = crate::state::compute_device_status(&s);
    let display_name = &s.config.display_name;
    let port = s.config.port;
    let pending = s.pending_requests.len();
    let os = if cfg!(target_os = "macos") {
        "mac"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "ios") {
        "ios"
    } else if cfg!(target_os = "android") {
        "android"
    } else {
        "linux"
    };

    // Override status to "busy" when not accepting new peer connections.
    let effective_status = if !crate::state::is_accepting_peers() { "busy" } else { status };

    // Fingerprint del certificato QUIC locale (stringa vuota se non ancora pronto).
    let cert_fp = crate::state::get_quic_transport()
        .map(|t| t.fingerprint().to_string())
        .unwrap_or_default();

    axum::Json(serde_json::json!({
        "status": effective_status,
        "display_name": display_name,
        "version": crate::build_version::BUILD_VERSION,
        "os": os,
        "port": port,
        "pending_requests": pending,
        "cert_fp": cert_fp,
    }))
}

/// GET /status — Stato del server come JSON (receiving_enabled, shared_files count, password_protected)
async fn server_status(State(state): State<SharedState>) -> impl IntoResponse {
    let s = state.read().await;
    let json = serde_json::json!({
        "receiving_enabled": s.receiving_enabled,
        // Gli stessi file di /files: non i solo-diretti degli invii ai vicini.
        "shared_files_count": s.shared_files.values().filter(|f| !f.cleaned && !f.peer_only).count(),
        "password_protected": s.share_password.is_some() || s.password_locked(),
        "https_url": crate::lan_cert::https_base(&s.local_ip, s.config.port),
        "https_url_v6": crate::lan_cert::https_base_v6(&s.local_ip, s.config.port),
    });
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        json.to_string(),
    )
}

/// POST /auth — Validate password, return auth token
async fn auth(
    State(state): State<SharedState>,
    body: axum::extract::Json<serde_json::Value>,
) -> impl IntoResponse {
    let password = body.get("password").and_then(|v| v.as_str()).unwrap_or("");
    let mut s = state.write().await;
    if s.password_locked() {
        // Nessuna password da verificare: senza password impostata non si rilascia un token.
        return (
            StatusCode::UNAUTHORIZED,
            [(header::CONTENT_TYPE, "application/json")],
            serde_json::json!({"error": "password required", "code": "password_required"}).to_string(),
        );
    }
    match &s.share_password {
        Some(stored) if stored == password => {
            let token = uuid::Uuid::new_v4().to_string();
            s.auth_tokens.insert(token.clone());
            (
                StatusCode::OK,
                [(header::CONTENT_TYPE, "application/json")],
                serde_json::json!({"token": token}).to_string(),
            )
        }
        Some(_) => (
            StatusCode::UNAUTHORIZED,
            [(header::CONTENT_TYPE, "application/json")],
            serde_json::json!({"error": "incorrect password", "code": "wrong_password"}).to_string(),
        ),
        None => {
            // No password set — grant access freely
            let token = uuid::Uuid::new_v4().to_string();
            s.auth_tokens.insert(token.clone());
            (
                StatusCode::OK,
                [(header::CONTENT_TYPE, "application/json")],
                serde_json::json!({"token": token}).to_string(),
            )
        }
    }
}

/// GET /files — Lista file condivisi come JSON (token-gated if password set)
async fn list_files(
    State(state): State<SharedState>,
    Query(q): Query<TokenQuery>,
) -> Result<impl IntoResponse, StatusCode> {
    require_token(&state, &q.token).await?;
    let s = state.read().await;
    let files: Vec<_> = s.shared_files.values().filter(|f| !f.cleaned && !f.peer_only).map(|f| &f.entry).collect();
    let zip_only = crate::state::is_zip_only_web();
    let response = serde_json::json!({
        "files": files,
        "zip_only": zip_only,
    });
    let json = serde_json::to_string(&response).unwrap_or_else(|_| r#"{"files":[],"zip_only":false}"#.to_string());
    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        json,
    ))
}

/// Parse Range header (RFC 7233): `bytes=X-Y`, `bytes=X-`, `bytes=-Y`.
/// Rifiuta multi-range. Ritorna (start, end_inclusive) o None.
fn parse_range_header(range_str: &str, file_size: u64) -> Option<(u64, u64)> {
    let range_str = range_str.trim();
    if !range_str.starts_with("bytes=") {
        return None;
    }
    let spec = &range_str[6..];
    // Rifiuta multi-range (contiene virgola)
    if spec.contains(',') {
        return None;
    }
    let parts: Vec<&str> = spec.splitn(2, '-').collect();
    if parts.len() != 2 {
        return None;
    }
    let (left, right) = (parts[0].trim(), parts[1].trim());

    if left.is_empty() {
        // bytes=-Y → ultimi Y bytes
        let suffix_len: u64 = right.parse().ok()?;
        if suffix_len == 0 || suffix_len > file_size {
            return None;
        }
        let start = file_size - suffix_len;
        Some((start, file_size - 1))
    } else if right.is_empty() {
        // bytes=X- → da X fino alla fine
        let start: u64 = left.parse().ok()?;
        if start >= file_size {
            return None;
        }
        Some((start, file_size - 1))
    } else {
        // bytes=X-Y
        let start: u64 = left.parse().ok()?;
        let end: u64 = right.parse().ok()?;
        if start > end || start >= file_size {
            return None;
        }
        let end = end.min(file_size - 1);
        Some((start, end))
    }
}

/// GET /download/all — Streaming ZIP di tutti i file condivisi (Stored, zero compressione).
/// Scrive manualmente i record ZIP per abilitare streaming puro senza Seek.
async fn download_all(
    Query(q): Query<TokenQuery>,
    State(state): State<SharedState>,
) -> Result<impl IntoResponse, StatusCode> {
    require_token(&state, &q.token).await?;
    if transfer::are_downloads_paused() {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }

    type Vzip = Option<Arc<crate::vzip::VirtualZip>>;
    let files: Vec<(String, std::path::PathBuf, u64, Vzip)> = {
        let s = state.read().await;
        // Come download_file: i file annullati dall'utente non si scaricano.
        s.shared_files.values().filter(|sf| !sf.cleaned && !sf.peer_only && !transfer::is_download_rejected(&sf.entry.id)).map(|sf| {
            (sf.entry.name.clone(), sf.path.clone(), sf.entry.size, sf.vzip.clone())
        }).collect()
    };

    if files.is_empty() {
        return Err(StatusCode::NOT_FOUND);
    }

    // Fast path: single file — serve it directly without re-zipping
    if files.len() == 1 {
        let (name, path, size, vzip) = &files[0];
        let file = crate::state::open_shared(path, vzip.as_ref(), 0)
            .await
            .map_err(|_| StatusCode::NOT_FOUND)?;
        let stream = tokio_util::io::ReaderStream::new(file);
        let body = Body::from_stream(stream);
        let disposition = format!("attachment; filename=\"{}\"", name);
        let mut resp_headers = axum::http::HeaderMap::new();
        resp_headers.insert(header::CONTENT_TYPE, "application/octet-stream".parse().unwrap());
        resp_headers.insert(header::CONTENT_DISPOSITION, disposition.parse().unwrap());
        resp_headers.insert(header::CONTENT_LENGTH, size.to_string().parse().unwrap());
        resp_headers.insert(header::CACHE_CONTROL, "no-cache".parse().unwrap());
        return Ok((resp_headers, body).into_response());
    }

    // Guard ZIP32: i record sotto usano contatori a 32 bit (niente zip64) —
    // oltre i 4 GiB (per file o totali) o 65535 entry i contatori wrappano e
    // l'archivio risulterebbe corrotto in silenzio. Rifiuta esplicitamente:
    // la web UI può ripiegare sui download singoli, che usano u64.
    const ZIP32_MAX: u64 = u32::MAX as u64;
    let zip_total: u64 = files.iter().fold(0u64, |acc, (name, _, size, _)| {
        // local header (30) + data descriptor (16) + CD record (46) + nome ×2
        acc.saturating_add(*size)
            .saturating_add(30 + 16 + 46 + 2 * name.len() as u64)
    });
    if files.len() > u16::MAX as usize
        || files.iter().any(|(_, _, size, _)| *size >= ZIP32_MAX)
        || zip_total.saturating_add(22) >= ZIP32_MAX
    {
        tracing::warn!(
            "[DropLink] /download/all rifiutato: oltre i limiti ZIP32 ({} file, ~{} bytes)",
            files.len(), zip_total
        );
        return Ok((
            StatusCode::PAYLOAD_TOO_LARGE,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            "Archive exceeds the 4 GiB ZIP limit — download files individually".to_string(),
        ).into_response());
    }

    let (tx, mut rx) = tokio::sync::mpsc::channel::<Result<Vec<u8>, std::io::Error>>(32);

    tokio::task::spawn_blocking(move || {
        use std::io::Read;

        let send = |data: &[u8]| -> bool {
            tx.blocking_send(Ok(data.to_vec())).is_ok()
        };

        // Single-pass: stream each file with data descriptors (bit 3),
        // compute CRC32 incrementally. No pre-read needed.
        struct CdEntry {
            name: String,
            crc32: u32,
            size: u32,
            local_offset: u32,
        }

        let mut cd_entries: Vec<CdEntry> = Vec::with_capacity(files.len());
        let mut offset: u32 = 0;

        for (name, path, _size, vzip) in &files {
            let name_bytes = name.as_bytes();

            // Local file header with data descriptor flag (bit 3 = 0x0008)
            // CRC32 and sizes set to 0 — will be in data descriptor after file data
            let mut hdr = Vec::with_capacity(30 + name_bytes.len());
            hdr.extend_from_slice(&0x04034b50u32.to_le_bytes()); // signature
            hdr.extend_from_slice(&20u16.to_le_bytes());         // version needed
            hdr.extend_from_slice(&0x0008u16.to_le_bytes());     // flags: data descriptor
            hdr.extend_from_slice(&0u16.to_le_bytes());          // compression: Stored
            hdr.extend_from_slice(&0u16.to_le_bytes());          // mod time
            hdr.extend_from_slice(&0u16.to_le_bytes());          // mod date
            hdr.extend_from_slice(&0u32.to_le_bytes());          // crc32 (in descriptor)
            hdr.extend_from_slice(&0u32.to_le_bytes());          // compressed size (in descriptor)
            hdr.extend_from_slice(&0u32.to_le_bytes());          // uncompressed size (in descriptor)
            hdr.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            hdr.extend_from_slice(&0u16.to_le_bytes());          // extra len
            hdr.extend_from_slice(name_bytes);
            if !send(&hdr) { return; }

            let local_offset = offset;

            // Stream file data, computing CRC32 incrementally
            let mut hasher = crc32fast::Hasher::new();
            let mut actual_size: u32 = 0;
            let source: std::io::Result<Box<dyn Read + Send>> = match vzip {
                Some(vz) => vz.reader_at(0),
                None => std::fs::File::open(path).map(|f| Box::new(f) as Box<dyn Read + Send>),
            };
            if let Ok(mut file) = source {
                let mut buf = vec![0u8; 256 * 1024];
                loop {
                    match file.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            hasher.update(&buf[..n]);
                            actual_size += n as u32;
                            if !send(&buf[..n]) { return; }
                        }
                        Err(_) => break,
                    }
                }
            }
            let crc = hasher.finalize();

            // Data descriptor (with signature)
            let mut dd = Vec::with_capacity(16);
            dd.extend_from_slice(&0x08074b50u32.to_le_bytes()); // signature
            dd.extend_from_slice(&crc.to_le_bytes());
            dd.extend_from_slice(&actual_size.to_le_bytes());   // compressed size
            dd.extend_from_slice(&actual_size.to_le_bytes());   // uncompressed size
            if !send(&dd) { return; }

            // 30 + name_len + file_data + 16 (data descriptor)
            offset += 30 + name_bytes.len() as u32 + actual_size + 16;

            cd_entries.push(CdEntry {
                name: name.clone(),
                crc32: crc,
                size: actual_size,
                local_offset,
            });
        }

        // Central directory
        let cd_offset = offset;
        let mut cd_size: u32 = 0;
        for e in &cd_entries {
            let name_bytes = e.name.as_bytes();
            let mut rec = Vec::with_capacity(46 + name_bytes.len());
            rec.extend_from_slice(&0x02014b50u32.to_le_bytes()); // signature
            rec.extend_from_slice(&20u16.to_le_bytes());         // version made by
            rec.extend_from_slice(&20u16.to_le_bytes());         // version needed
            rec.extend_from_slice(&0x0008u16.to_le_bytes());     // flags: data descriptor
            rec.extend_from_slice(&0u16.to_le_bytes());          // compression: Stored
            rec.extend_from_slice(&0u16.to_le_bytes());          // mod time
            rec.extend_from_slice(&0u16.to_le_bytes());          // mod date
            rec.extend_from_slice(&e.crc32.to_le_bytes());
            rec.extend_from_slice(&e.size.to_le_bytes());        // compressed size
            rec.extend_from_slice(&e.size.to_le_bytes());        // uncompressed size
            rec.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            rec.extend_from_slice(&0u16.to_le_bytes());          // extra len
            rec.extend_from_slice(&0u16.to_le_bytes());          // comment len
            rec.extend_from_slice(&0u16.to_le_bytes());          // disk number
            rec.extend_from_slice(&0u16.to_le_bytes());          // internal attrs
            rec.extend_from_slice(&0u32.to_le_bytes());          // external attrs
            rec.extend_from_slice(&e.local_offset.to_le_bytes());
            rec.extend_from_slice(name_bytes);
            cd_size += rec.len() as u32;
            if !send(&rec) { return; }
        }

        // End of central directory
        let mut eocd = Vec::with_capacity(22);
        eocd.extend_from_slice(&0x06054b50u32.to_le_bytes());
        eocd.extend_from_slice(&0u16.to_le_bytes());           // disk number
        eocd.extend_from_slice(&0u16.to_le_bytes());           // disk with CD
        eocd.extend_from_slice(&(cd_entries.len() as u16).to_le_bytes());
        eocd.extend_from_slice(&(cd_entries.len() as u16).to_le_bytes());
        eocd.extend_from_slice(&cd_size.to_le_bytes());
        eocd.extend_from_slice(&cd_offset.to_le_bytes());
        eocd.extend_from_slice(&0u16.to_le_bytes());           // comment len
        let _ = send(&eocd);
    });

    let stream = async_stream::stream! {
        while let Some(chunk) = rx.recv().await {
            yield chunk.map(axum::body::Bytes::from);
        }
    };

    let body = Body::from_stream(stream);

    let headers = [
        (header::CONTENT_TYPE, "application/zip".to_string()),
        (header::CONTENT_DISPOSITION, "attachment; filename=\"DropLink.zip\"".to_string()),
        (header::CACHE_CONTROL, "no-cache".to_string()),
    ];

    Ok((headers, body).into_response())
}

/// HEAD /download/{file_id} — Headers senza body, nessun contatore.
async fn download_file_head(
    Path(file_id): Path<String>,
    Query(q): Query<TokenQuery>,
    State(state): State<SharedState>,
) -> Result<Response, StatusCode> {
    require_token(&state, &q.token).await?;
    let (file_name, file_size, content_type, file_path) = {
        let s = state.read().await;
        match s.shared_files.get(&file_id).filter(|f| !f.peer_only) {
            Some(shared) if shared.cleaned => return Err(StatusCode::GONE),
            Some(shared) => (
                shared.entry.name.clone(),
                shared.entry.size,
                shared.entry.mime.clone(),
                shared.path.clone(),
            ),
            None => return Err(StatusCode::NOT_FOUND),
        }
    };

    // Verify file still exists on disk
    if !file_path.exists() {
        tracing::warn!("[DropLink] HEAD: file deleted from disk, removing from shared: {}", file_name);
        let mut s = state.write().await;
        s.shared_files.remove(&file_id);
        return Err(StatusCode::NOT_FOUND);
    }

    let disposition = format!("attachment; filename=\"{}\"", file_name);
    let etag = format!("\"{}--{}\"", file_id, file_size);
    let last_modified_str = tokio::fs::metadata(&file_path)
        .await
        .ok()
        .and_then(|m| m.modified().ok())
        .map(httpdate::fmt_http_date);

    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_DISPOSITION, disposition)
        .header(header::CONTENT_LENGTH, file_size)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, &etag)
        .header(header::CACHE_CONTROL, "no-cache");

    if let Some(ref lm) = last_modified_str {
        builder = builder.header(header::LAST_MODIFIED, lm.as_str());
    }

    Ok(builder.body(Body::empty()).unwrap())
}

/// GET /download/{file_id} — Download con Range Requests (206), buffer 256KB, AtomicU64 progress.
/// Supporta ETag + Last-Modified + If-Range per resume affidabile nei browser.
async fn download_file(
    Path(file_id): Path<String>,
    Query(q): Query<TokenQuery>,
    headers: HeaderMap,
    State(state): State<SharedState>,
) -> Result<Response, StatusCode> {
    require_token(&state, &q.token).await?;

    // Reject if user cancelled transfers for this file
    if transfer::is_download_rejected(&file_id) {
        return Err(StatusCode::GONE);
    }

    // Mutual exclusion: reject LAN downloads while a remote download is in progress
    if transfer::are_downloads_paused() {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }

    let is_range = headers.get(header::RANGE).is_some();

    // Single read lock: extract semaphore + file metadata
    let (dl_semaphore, file_path, file_name, file_size, content_type, vzip) = {
        let s = state.read().await;
        match s.shared_files.get(&file_id).filter(|f| !f.peer_only) {
            Some(shared) if shared.cleaned => return Err(StatusCode::GONE),
            Some(shared) => (
                s.download_semaphore.clone(),
                shared.path.clone(),
                shared.entry.name.clone(),
                shared.entry.size,
                shared.entry.mime.clone(),
                shared.vzip.clone(),
            ),
            None => return Err(StatusCode::NOT_FOUND),
        }
    };

    // Concurrency limit: acquire download permit
    let _dl_permit = dl_semaphore.try_acquire_owned().map_err(|_| {
        tracing::warn!("[DropLink] Too many concurrent downloads, returning 429");
        StatusCode::TOO_MANY_REQUESTS
    })?;

    let disposition = format!("attachment; filename=\"{}\"", file_name);

    // ETag stabile basato su file_id + size (il file condiviso non cambia)
    let etag = format!("\"{}--{}\"", file_id, file_size);

    // Last-Modified dal filesystem
    let last_modified_str = tokio::fs::metadata(&file_path)
        .await
        .ok()
        .and_then(|m| m.modified().ok())
        .map(httpdate::fmt_http_date);

    // Log delle richieste di download per debug resume
    if is_range {
        let range_hdr = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).unwrap_or("?");
        let if_range_hdr = headers.get(header::IF_RANGE).and_then(|v| v.to_str().ok());
        tracing::info!(
            "[DropLink] Resume request: Range={}, If-Range={:?}, our ETag={}, our Last-Modified={:?}",
            range_hdr, if_range_hdr, etag, last_modified_str
        );
    }

    // If-Range: se presente, valida che il file non sia cambiato.
    // Se non matcha, ignora il Range e servi il file intero (RFC 7233 §3.2).
    let if_range_valid = headers
        .get(header::IF_RANGE)
        .and_then(|v| v.to_str().ok())
        .map(|ir_val| {
            // Confronta con ETag (con o senza virgolette)
            if ir_val == etag || ir_val.trim_matches('"') == etag.trim_matches('"') {
                return true;
            }
            // Confronta con Last-Modified
            if let Some(ref lm) = last_modified_str {
                if ir_val == lm.as_str() {
                    return true;
                }
            }
            tracing::warn!(
                "[DropLink] If-Range mismatch! client='{}', our etag='{}', our lm={:?} → serving full file",
                ir_val, etag, last_modified_str
            );
            false
        })
        .unwrap_or(true); // Nessun If-Range → Range è sempre valido

    // Parse Range header (solo se If-Range è valido)
    let effective_range = is_range && if_range_valid;
    let range = if effective_range {
        headers
            .get(header::RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| parse_range_header(s, file_size))
    } else {
        None
    };

    // Se Range richiesto ma non valido → 416 Range Not Satisfiable
    if effective_range && range.is_none() {
        return Ok(Response::builder()
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header("Content-Range", format!("bytes */{}", file_size))
            .header(header::ACCEPT_RANGES, "bytes")
            .body(Body::empty())
            .unwrap());
    }

    let (start, end) = range.unwrap_or((0, file_size.saturating_sub(1)));
    let content_length = end - start + 1;

    let file_path_clone = file_path.clone();
    let file_id_for_err = file_id.clone();

    // Verify file exists and is accessible before spawning reader thread
    match tokio::fs::metadata(&file_path).await {
        Ok(_) => {}
        Err(e) => {
            tracing::warn!("[DropLink] Cannot open file '{}': {}", file_path.display(), e);
            if e.kind() == std::io::ErrorKind::NotFound {
                let mut s = state.write().await;
                s.shared_files.remove(&file_id_for_err);
            }
            return Err(io_to_status(&e));
        }
    }

    // Extract peer name from User-Agent
    let peer_name = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|ua| transfer::parse_browser_name(ua).to_string());

    // Arc<str> per download_id: clone = solo refcount increment (zero alloc)
    let download_id: Arc<str> = uuid::Uuid::new_v4().to_string().into();
    // Il contatore parte da 0: traccia i bytes inviati per questa porzione (range).
    let counter = Arc::new(AtomicU64::new(0));

    // Tutte le connessioni per lo stesso file_id condividono un unico transfer.
    // Chrome fa: 1 request iniziale (no Range) + N range requests parallele.
    // I bytes di ogni connessione vengono sommati atomicamente nel tracker condiviso.
    let is_range_request = range.is_some();
    let (transfer_id, transfer_entry, is_shared) = if let Some((existing_id, existing_entry)) =
        transfer::find_by_file_id(&file_id)
    {
        transfer::attach_range(&existing_id);
        tracing::info!(
            "[DropLink] Transfer attach: download_id={}, transfer_id={}, range_count={}, is_range={}",
            download_id, existing_id, existing_entry.range_count.load(Ordering::Relaxed), is_range_request
        );
        (existing_id, existing_entry, true)
    } else {
        // Prima connessione per questo file: crea transfer con total_bytes = file_size
        let entry = transfer::register(
            download_id.to_string(),
            file_name.clone(),
            TransferDirection::Sending,
            TransferNetwork::Lan,
            file_size,
            peer_name,
            Some(file_id.clone()),
        );
        transfer::attach_range(&download_id);
        // Spawn a 1 Hz progress reporter task for this transfer (matches the QUIC
        // direct-send pattern): the data loop below updates only the tracker
        // atomics; event emission happens off the hot path.
        // The reporter is spawned once per TransferEntry (not per range connection);
        // subsequent parallel range requests reuse the same reporter.
        // `complete()` aborts the handle so no late TransferProgress arrives
        // after the terminal TransferCompleted/Failed event.
        let reporter_handle = transfer::spawn_progress_reporter(
            download_id.to_string(),
            entry.clone(),
            file_size,
            entry.started_at,
        );
        if let Ok(mut guard) = entry.progress_task.lock() {
            *guard = Some(reporter_handle);
        }
        tracing::info!(
            "[DropLink] Transfer create: download_id={}, file_size={}, is_range={}",
            download_id, file_size, is_range_request
        );
        (download_id.to_string(), entry, true)
    };

    // Step B: UNA SOLA write lock — combina increment + insert ActiveDownload
    {
        let mut s = state.write().await;
        // Incrementa downloads solo alla prima connessione (range_count == 1)
        if transfer_entry.range_count.load(Ordering::Relaxed) == 1 {
            if let Some(shared) = s.shared_files.get_mut(&file_id) {
                shared.entry.downloads += 1;
            }
        }
        s.active_downloads.insert(
            download_id.to_string(),
            crate::state::ActiveDownload {
                id: download_id.to_string(),
                file_id: file_id.clone(),
                name: file_name.clone(),
                bytes_sent: counter.clone(),
                total_bytes: content_length,
                started_at: std::time::Instant::now(),
                last_poll_bytes: AtomicU64::new(0),
                last_progress_time: AtomicU64::new(0),
            },
        );
        s.notify_discovery_status();
    }

    // Zero-copy streaming pipeline (matches QUIC direct-send pattern):
    //   tokio::fs::File → CancellableCountingReader (cancel + counter + tracker)
    //     → BufReader (scaled capacity, buffer reused) → .take(range_len)
    //     → ReaderStream → hyper Body
    //
    // Vs. the previous design (spawn_blocking + mpsc::channel<Vec<u8>>):
    //   - Eliminates per-chunk Vec allocations (was: ~500 × 4 MB for a 2 GB file).
    //   - Eliminates the extra copy File→Vec→channel→Bytes (now: File→BufReader→Bytes).
    //   - Smaller BufReader capacity (max 2 MB) lets TCP drain steadily instead of
    //     bursting 4-8 MB chunks that briefly saturate SO_SNDBUF.
    //
    // Cancel propagation: local cancel (tracker.cancelled) is detected inside
    // CancellableCountingReader::poll_read and surfaces as io::ErrorKind::Interrupted.
    // Client disconnect: hyper drops the Body, which drops GuardedStream, which drops
    // DownloadCleanupGuard → transfer::complete with Cancelled/Failed decided from
    // counter vs expected_bytes.
    //
    // BufReader capacity scales with file_size (total file, not range), identical
    // to the QUIC path in quic.rs::stream_file_to_quic:
    let buf_capacity: usize = match file_size {
        0..=1_048_576            =>   64 * 1024, //  ≤ 1 MB   →  64 KB
        1_048_577..=67_108_864   =>  256 * 1024, //  ≤ 64 MB  → 256 KB
        67_108_865..=536_870_912 => 1024 * 1024, //  ≤ 512 MB →   1 MB
        _                        => 2 * 1024 * 1024, // > 512 MB →   2 MB
    }.min(crate::tuning::get().http_read_buf_max_kb * 1024);

    transfer_entry.min_range_start.fetch_min(start, Ordering::Relaxed);
    let stream_started_at = Instant::now();
    let guard = DownloadCleanupGuard {
        state: state.clone(),
        download_id: download_id.to_string(),
        file_id: file_id.clone(),
        transfer_id: transfer_id.clone(),
        transfer_entry: transfer_entry.clone(),
        counter: counter.clone(),
        expected_bytes: content_length,
        had_error: false,
        is_shared_range: is_shared,
        _dl_permit,
        stream_started_at,
        buf_capacity,
    };

    tracing::info!(
        "[PerfDiag] download_stream_start: transfer_id={} content_length={} buf_capacity={}",
        transfer_id, content_length, buf_capacity
    );

    // Minimal streaming pipeline — in un benchmark axum dedicato questo pattern
    // ha toccato 31 MB/s sulla stessa LAN, vs 22 MB/s
    // con i refactor precedenti (blocking reader + mpsc, async_stream +
    // BytesMut). La regola empirica: meno livelli di wrapping tra il file e
    // hyper, meglio.
    //
    // tokio::fs::File → BufReader (capacity scalata per size) → ReaderStream
    // è il pattern raccomandato dalla doc axum/hyper per servire file grandi,
    // e si rivela il più veloce anche in DropLink.
    //
    // Apertura file + seek (per range request: start > 0).
    let file = match crate::state::open_shared(&file_path_clone, vzip.as_ref(), start).await {
        Ok(f) => f,
        Err(e) => {
            tracing::error!("[DropLink] download: errore apertura file: {e}");
            return Err(io_to_status(&e));
        }
    };

    // Wrapper AsyncRead che conta byte yielded (per DownloadCleanupGuard +
    // ProgressTracker) e propaga cancel tramite io::ErrorKind::Interrupted.
    let counting = CancellableCountingReader {
        inner: file,
        entry: transfer_entry.clone(),
        started_at: transfer_entry.started_at,
        counter: counter.clone(),
        sent: 0,
        is_shared,
    };
    use tokio::io::AsyncReadExt;
    let reader = tokio::io::BufReader::with_capacity(buf_capacity, counting)
        .take(content_length);
    let reader_stream = tokio_util::io::ReaderStream::with_capacity(reader, buf_capacity);

    // Guard + reader_stream combinati: il guard vive per tutta la durata dello
    // stream e il suo Drop (transfer::complete) si attiva quando hyper droppa
    // il body (client disconnect, EOF naturale, cancel).
    //
    // Il `completed_naturally` bump del counter su Poll::Ready(None) è
    // necessario perché `.take()` può terminare lo stream senza che
    // CancellableCountingReader veda l'ultimo `poll_read` (BufReader over-read
    // + take short-circuit).
    let guarded = GuardedStream {
        stream: reader_stream,
        guard,
        completed_naturally: false,
    };

    let body = Body::from_stream(guarded);

    // Costruisci risposta
    let status = if range.is_some() {
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    };

    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, &content_type)
        .header(header::CONTENT_DISPOSITION, &disposition)
        .header(header::CONTENT_LENGTH, content_length)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, &etag)
        .header(header::CACHE_CONTROL, "no-cache")
        // Connection: close — dedicata al download, evita race condition keep-alive
        // su Safari 18+ che riusa connessioni chiuse senza retry.
        // Il browser sa che la connessione è one-shot e gestisce correttamente il resume.
        .header(header::CONNECTION, "close");

    if let Some(ref lm) = last_modified_str {
        builder = builder.header(header::LAST_MODIFIED, lm.as_str());
    }

    if range.is_some() {
        builder = builder.header(
            "Content-Range",
            format!("bytes {}-{}/{}", start, end, file_size),
        );
    }

    Ok(builder.body(body).unwrap())
}

/// POST /upload — Ricevi file uploadato (con progress tracking, token-gated if password set)
/// Byte che il parser multipart può tenere in memoria fuori dai dati dei file.
const MAX_MULTIPART_BUFFERED: i64 = 8 * 1024 * 1024;
/// File per richiesta `POST /upload`.
const MAX_UPLOAD_PARTS: usize = 100;

async fn upload_file(
    State(state): State<SharedState>,
    Query(q): Query<TokenQuery>,
    headers: HeaderMap,
    req: axum::extract::Request,
) -> Result<impl IntoResponse, StatusCode> {
    use axum::extract::FromRequest;
    use futures::StreamExt;
    // Check X-Request-Id: if present and accepted, bypass password + receiving_enabled
    let authorized_by_request = check_request_id_auth(&state, &headers).await;

    if !authorized_by_request {
        require_token(&state, &q.token).await?;
    }

    // Reject if user cancelled all transfers
    if transfer::are_uploads_rejected() {
        return Err(StatusCode::GONE);
    }

    // Single read lock: extract semaphore + save config
    let (ul_semaphore, save_path) = {
        let s = state.read().await;
        if !authorized_by_request && !s.receiving_enabled {
            return Err(StatusCode::FORBIDDEN);
        }
        let path = if let Some(ref p) = s.receive_save_path {
            p.clone()
        } else if authorized_by_request {
            // Fallback to Downloads dir for request-id authorized uploads
            crate::paths::download_dir()
        } else {
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        };
        (s.upload_semaphore.clone(), path)
    };

    // Concurrency limit: acquire upload permit
    let _ul_permit = ul_semaphore.try_acquire_owned().map_err(|_| {
        tracing::warn!("[DropLink] Too many concurrent uploads, returning 429");
        StatusCode::TOO_MANY_REQUESTS
    })?;

    tracing::info!("[DropLink] Upload request ricevuta");

    // Pre-check: ensure minimum disk space is available
    if let Err(msg) = crate::disk::check_space(&save_path, 0) {
        tracing::error!("[DropLink] Upload rejected: {}", msg);
        return Err(StatusCode::INSUFFICIENT_STORAGE);
    }

    // Parse X-File-Sizes header (JSON array of sizes) for progress fallback
    let x_file_sizes: Vec<u64> = headers
        .get("X-File-Sizes")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();

    // Resume headers (per-request, applied to single-file uploads)
    let resume_file_id: Option<String> = headers
        .get("X-File-Id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let resume_offset: u64 = headers
        .get("X-Upload-Offset")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let resume_total_size: Option<u64> = headers
        .get("X-File-Size")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok());

    let mut saved_files = Vec::new();
    let mut field_index: usize = 0;

    // Pre-compute resume state outside the loop (invariant across fields)
    let is_resume = resume_file_id.is_some();
    let safe_file_id: Option<String> = resume_file_id.as_ref().map(|id| sanitize_file_id(id));
    let partial_dir = save_path.join(".droplink_partial");

    // Track whether partial dir has been created (lazy — only when first needed)
    let mut partial_dir_created = false;

    // Il parser tiene in memoria intestazioni e delimitatori: `buffered` conta i byte
    // letti dal body e non ancora consegnati come dati di un file.
    let buffered = Arc::new(std::sync::atomic::AtomicI64::new(0));
    let counter = buffered.clone();
    let (parts, body) = req.into_parts();
    let body = Body::from_stream(body.into_data_stream().map(move |chunk| {
        let chunk = chunk?;
        let len = chunk.len() as i64;
        if counter.fetch_add(len, Ordering::Relaxed) + len > MAX_MULTIPART_BUFFERED {
            return Err(axum::Error::new(std::io::Error::other("multipart: troppi byte fuori dai file")));
        }
        Ok(chunk)
    }));
    let mut multipart = axum::extract::Multipart::from_request(axum::extract::Request::from_parts(parts, body), &())
        .await
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    let _mode_hold = transfer::hold_transfer_mode();

    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|_| StatusCode::BAD_REQUEST)?
    {
        if field_index >= MAX_UPLOAD_PARTS {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        let original_filename = field
            .file_name()
            .map(sanitize_upload_filename)
            .unwrap_or_else(|| format!("upload_{}", uuid::Uuid::new_v4()));

        let transfer_id = uuid::Uuid::new_v4().to_string();

        // Extract total size: field Content-Length → X-File-Size header → X-File-Sizes[index]
        let total_bytes: Option<u64> = field
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse().ok())
            .or(resume_total_size)
            .or_else(|| x_file_sizes.get(field_index).copied());

        // Determine destination path and file handle
        let (dest, filename, mut bytes_written, writing_to_partial) = if is_resume {
            let safe_id = safe_file_id.as_deref().unwrap();
            if !partial_dir_created {
                let _ = tokio::fs::create_dir_all(&partial_dir).await;
                partial_dir_created = true;
            }
            let partial_path = partial_dir.join(safe_id);

            if resume_offset > 0 {
                // Verify partial file size matches expected offset
                let current_size = tokio::fs::metadata(&partial_path).await
                    .map(|m| m.len())
                    .unwrap_or(0);
                if current_size != resume_offset {
                    tracing::warn!(
                        "[DropLink] Resume offset mismatch: expected {} but partial has {} bytes",
                        resume_offset, current_size
                    );
                    // Reset — start fresh
                    (partial_path, original_filename.clone(), 0u64, true)
                } else {
                    (partial_path, original_filename.clone(), resume_offset, true)
                }
            } else {
                (partial_path, original_filename.clone(), 0u64, true)
            }
        } else {
            let (dest, filename) = unique_path(&save_path, &original_filename);
            (dest, filename, 0u64, false)
        };

        // Extract peer name from User-Agent
        let upload_peer_name = headers
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .map(|ua| transfer::parse_browser_name(ua).to_string());

        // For progress, use total_bytes (which for resume = full file size)
        let progress_total = total_bytes.unwrap_or(0);

        // Register in unified transfer registry (lock-free progress tracking)
        let transfer_entry = transfer::register(
            transfer_id.clone(),
            filename.clone(),
            TransferDirection::Receiving,
            TransferNetwork::Lan,
            progress_total,
            upload_peer_name,
            None,
        );

        // TT-10: progress emesso dal reporter 1 Hz (pattern QUIC/download),
        // zero emit nel data loop. `complete()` aborta l'handle.
        let reporter_handle = transfer::spawn_progress_reporter(
            transfer_id.clone(),
            transfer_entry.clone(),
            progress_total,
            transfer_entry.started_at,
        );
        if let Ok(mut guard) = transfer_entry.progress_task.lock() {
            *guard = Some(reporter_handle);
        }

        // Registra trasferimento attivo (backward compat)
        {
            let mut s = state.write().await;
            s.active_transfers.insert(
                transfer_id.clone(),
                crate::state::ActiveTransfer {
                    id: transfer_id.clone(),
                    name: filename.clone(),
                    total_bytes: Some(progress_total),
                    started_at: std::time::Instant::now(),
                },
            );
            s.notify_discovery_status();
        }

        tracing::info!("[DropLink] Upload: ricezione '{}' (resume={}, offset={})", filename, is_resume, bytes_written);

        // Open file: append if resuming with offset, create otherwise
        use tokio::io::AsyncWriteExt;
        let opened = if is_resume && resume_offset > 0 && bytes_written == resume_offset {
            tokio::fs::OpenOptions::new().append(true).open(&dest).await
        } else {
            tokio::fs::File::create(&dest).await
        };
        let mut file = match opened {
            Ok(f) => f,
            Err(e) => {
                tracing::error!("[DropLink] Errore apertura file '{}': {}", dest.display(), e);
                abort_upload(&state, &transfer_id).await;
                return Err(io_to_status(&e));
            }
        };

        let mut was_cancelled = false;
        let mut stream_error = false;

        // Update initial progress if resuming
        if bytes_written > 0 {
            transfer_entry.tracker.update(bytes_written, Instant::now(), transfer_entry.started_at);
        }

        loop {
            let chunk_result = field.chunk().await;
            match chunk_result {
                Ok(Some(chunk)) => {
                    buffered.fetch_sub(chunk.len() as i64, Ordering::Relaxed);
                    // Check cancellation before writing
                    if transfer_entry.tracker.cancelled.load(Ordering::Relaxed) {
                        was_cancelled = true;
                        break;
                    }
                    file.write_all(&chunk).await.map_err(|e| {
                        tracing::error!("[DropLink] Errore scrittura: {}", e);
                        io_to_status(&e)
                    })?;
                    bytes_written += chunk.len() as u64;
                    // Update unified tracker (lock-free) — il reporter 1 Hz
                    // legge da qui ed emette TransferProgress off-path.
                    transfer_entry.tracker.update(bytes_written, Instant::now(), transfer_entry.started_at);
                }
                Ok(None) => break, // stream completato normalmente
                Err(e) => {
                    // Connection lost — keep partial file for resume
                    tracing::warn!("[DropLink] Upload stream interrotto per '{}': {} ({} bytes ricevuti)", filename, e, bytes_written);
                    stream_error = true;
                    break;
                }
            }
        }

        // Flush what we have (important for partial files)
        file.flush().await.ok();
        drop(file);

        // Handle cancellation or connection lost
        if was_cancelled || stream_error {
            if !writing_to_partial {
                let _ = tokio::fs::remove_file(&dest).await;
            }
            if was_cancelled {
                tracing::info!("[DropLink] Upload annullato: '{}' — partial={}", filename, writing_to_partial);
                transfer::complete(&transfer_id, TransferState::Cancelled, Some("Trasferimento annullato".into()));
            } else {
                tracing::info!("[DropLink] Connessione persa: '{}' ({} bytes ricevuti, partial={})", filename, bytes_written, writing_to_partial);
                transfer::complete(&transfer_id, TransferState::Failed, Some("Connessione interrotta".into()));
            }
            let mut s = state.write().await;
            s.active_transfers.remove(&transfer_id);
            s.notify_discovery_status();
            // Return immediately — don't let multipart drain the remaining body
            drop(multipart);
            if was_cancelled {
                return Ok((
                    StatusCode::SERVICE_UNAVAILABLE,
                    [(header::CONTENT_TYPE, "application/json")],
                    r#"{"status":"cancelled"}"#.to_string(),
                ));
            } else {
                return Err(StatusCode::INTERNAL_SERVER_ERROR);
            }
        }

        // Check if transfer is actually complete
        let final_bytes = bytes_written;
        let multipart_complete = match resume_total_size {
            Some(total) => bytes_written >= total,
            None => true,
        };

        if !multipart_complete {
            // Client disconnected cleanly but didn't send all data
            tracing::warn!(
                "[DropLink] Upload incompleto: '{}' ({}/{} bytes)",
                filename, bytes_written, resume_total_size.unwrap_or(0)
            );
            transfer::complete(&transfer_id, TransferState::Failed, Some(transfer::coded(crate::error_code::INCOMPLETE, "Trasferimento incompleto")));
            let mut s = state.write().await;
            s.active_transfers.remove(&transfer_id);
            s.notify_discovery_status();
            drop(multipart);
            return Ok((
                StatusCode::SERVICE_UNAVAILABLE,
                [(header::CONTENT_TYPE, "application/json")],
                r#"{"status":"incomplete"}"#.to_string(),
            ));
        }

        if writing_to_partial {
            // Move from partial dir to final destination
            let (final_dest, final_name) = unique_path(&save_path, &original_filename);
            if let Err(e) = tokio::fs::rename(&dest, &final_dest).await {
                tracing::error!("[DropLink] Errore spostamento file da partial: {}", e);
                if let Err(e2) = tokio::fs::copy(&dest, &final_dest).await {
                    tracing::error!("[DropLink] Errore copia fallback: {}", e2);
                    return Err(StatusCode::INTERNAL_SERVER_ERROR);
                }
                let _ = tokio::fs::remove_file(&dest).await;
            }
            let _ = tokio::fs::remove_dir(&partial_dir).await; // remove if empty
            tracing::info!("[DropLink] Resume completato: {} → {}", filename, final_name);
            transfer::set_save_path(&transfer_id, final_dest.to_string_lossy().to_string());
            transfer::complete(&transfer_id, TransferState::Completed, None);
            record_received_file(&state, &transfer_id, final_name.clone(), final_bytes, final_dest.to_string_lossy().to_string()).await;
            saved_files.push(final_name);
        } else {
            transfer::set_save_path(&transfer_id, dest.to_string_lossy().to_string());
            transfer::complete(&transfer_id, TransferState::Completed, None);
            record_received_file(&state, &transfer_id, filename.clone(), bytes_written, dest.to_string_lossy().to_string()).await;
            tracing::info!("[DropLink] File salvato: {} ({} bytes)", filename, bytes_written);
            saved_files.push(filename);
        }

        field_index += 1;
    }

    let json = serde_json::json!({
        "status": "ok",
        "files": saved_files
    });

    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        json.to_string(),
    ))
}

// ─── Upload Raw (PUT binary) ──────────────────────────────────────


/// PUT /upload/raw — Binary upload with BufWriter, no multipart overhead.
/// Metadata via headers: X-Filename, X-File-Id, X-File-Size, X-Upload-Offset.
async fn upload_raw(
    State(state): State<SharedState>,
    Query(q): Query<TokenQuery>,
    headers: HeaderMap,
    body: Body,
) -> Result<impl IntoResponse, StatusCode> {
    let authorized_by_request = check_request_id_auth(&state, &headers).await;

    if !authorized_by_request {
        require_token(&state, &q.token).await?;
    }

    // Reject if user cancelled all transfers
    if transfer::are_uploads_rejected() {
        return Err(StatusCode::GONE);
    }

    let (ul_semaphore, save_path, max_upload_bytes) = {
        let s = state.read().await;
        if !authorized_by_request && !s.receiving_enabled {
            return Err(StatusCode::FORBIDDEN);
        }
        let path = if let Some(ref p) = s.receive_save_path {
            p.clone()
        } else if authorized_by_request {
            crate::paths::download_dir()
        } else {
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        };
        (s.upload_semaphore.clone(), path, s.config.max_upload_size_mb * 1024 * 1024)
    };
    // L'estrattore `Body` ignora DefaultBodyLimit: il limite si applica qui e nel ciclo di lettura.
    let declared = headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
    if declared.is_some_and(|n| n > max_upload_bytes) {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }

    let _ul_permit = ul_semaphore.try_acquire_owned().map_err(|_| {
        tracing::warn!("[DropLink] Too many concurrent uploads, returning 429");
        StatusCode::TOO_MANY_REQUESTS
    })?;

    if let Err(msg) = crate::disk::check_space(&save_path, 0) {
        tracing::error!("[DropLink] Upload rejected: {}", msg);
        return Err(StatusCode::INSUFFICIENT_STORAGE);
    }

    // Parse headers
    let original_filename: String = headers
        .get("X-Filename")
        .and_then(|v| v.to_str().ok())
        .map(|s| {
            percent_decode_str(s)
                .decode_utf8_lossy()
                .to_string()
        })
        .map(|s| sanitize_upload_filename(&s))
        .unwrap_or_else(|| format!("upload_{}", uuid::Uuid::new_v4()));

    let file_id: Option<String> = headers
        .get("X-File-Id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    let file_size: Option<u64> = headers
        .get("X-File-Size")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok());

    let upload_offset: u64 = headers
        .get("X-Upload-Offset")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    let is_resume = file_id.is_some();
    let safe_file_id: Option<String> = file_id.as_ref().map(|id| sanitize_file_id(id));
    let partial_dir = save_path.join(".droplink_partial");

    // Determine destination path
    let (dest, filename, mut bytes_written, writing_to_partial) = if is_resume {
        let safe_id = safe_file_id.as_deref().unwrap();
        let _ = tokio::fs::create_dir_all(&partial_dir).await;
        let partial_path = partial_dir.join(safe_id);

        if upload_offset > 0 {
            let current_size = tokio::fs::metadata(&partial_path).await
                .map(|m| m.len())
                .unwrap_or(0);
            if current_size != upload_offset {
                tracing::warn!(
                    "[DropLink] Raw resume offset mismatch: expected {} but partial has {} bytes",
                    upload_offset, current_size
                );
                (partial_path, original_filename.clone(), 0u64, true)
            } else {
                (partial_path, original_filename.clone(), upload_offset, true)
            }
        } else {
            (partial_path, original_filename.clone(), 0u64, true)
        }
    } else {
        let (dest, fname) = unique_path(&save_path, &original_filename);
        (dest, fname, 0u64, false)
    };

    let upload_peer_name = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|ua| transfer::parse_browser_name(ua).to_string());

    let progress_total = file_size.unwrap_or(0);
    let transfer_id = uuid::Uuid::new_v4().to_string();

    let transfer_entry = transfer::register(
        transfer_id.clone(),
        filename.clone(),
        TransferDirection::Receiving,
        TransferNetwork::Lan,
        progress_total,
        upload_peer_name,
        None,
    );

    // TT-10: progress emesso dal reporter 1 Hz (pattern QUIC/download),
    // zero emit nel data loop. `complete()` aborta l'handle.
    let reporter_handle = transfer::spawn_progress_reporter(
        transfer_id.clone(),
        transfer_entry.clone(),
        progress_total,
        transfer_entry.started_at,
    );
    if let Ok(mut guard) = transfer_entry.progress_task.lock() {
        *guard = Some(reporter_handle);
    }

    // Multi-file browser session: parse X-Total-Files and X-Session-Total-Bytes
    let upload_total_files: Option<u64> = headers
        .get("X-Total-Files")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok());
    let upload_session_total: Option<u64> = headers
        .get("X-Session-Total-Bytes")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok());
    if let (Some(tf), Some(stb)) = (upload_total_files, upload_session_total) {
        if tf > 1 {
            transfer::set_multifile_session(&transfer_id, tf, stb);
        }
    }

    {
        let mut s = state.write().await;
        s.active_transfers.insert(
            transfer_id.clone(),
            crate::state::ActiveTransfer {
                id: transfer_id.clone(),
                name: filename.clone(),
                total_bytes: Some(progress_total),
                started_at: std::time::Instant::now(),
            },
        );
        s.notify_discovery_status();
    }

    tracing::info!("[DropLink] Raw upload: ricezione '{}' (resume={}, offset={})", filename, is_resume, bytes_written);

    // Open file with std::fs (synchronous) — tokio::fs wraps every call in spawn_blocking,
    // generating hundreds of context switches per second with small network chunks.
    // A dedicated writer thread with a channel eliminates this overhead.
    let dest_clone = dest.clone();
    let open_result = tokio::task::spawn_blocking(move || -> std::io::Result<std::fs::File> {
        if is_resume && upload_offset > 0 {
            std::fs::OpenOptions::new().append(true).open(&dest_clone)
        } else {
            std::fs::File::create(&dest_clone)
        }
    }).await.unwrap_or_else(|e| Err(std::io::Error::other(e)));

    let raw_file = match open_result {
        Ok(f) => f,
        Err(e) => {
            tracing::error!("[DropLink] Errore apertura file '{}': {}", dest.display(), e);
            abort_upload(&state, &transfer_id).await;
            return Err(io_to_status(&e));
        }
    };

    // Channel: network task accumulates frames into 2MB chunks before sending to writer.
    // Reduces channel operations from ~65K to ~500 per GB (eliminating wakeup overhead).
    const TARGET_CHUNK: usize = 2 * 1024 * 1024; // 2 MB accumulation target, matches BufWriter
    let (tx, rx) = tokio::sync::mpsc::channel::<bytes::Bytes>(16); // 16 x 2MB = 32MB max in-flight

    // Writer thread: runs synchronous I/O with BufWriter on a dedicated OS thread
    let writer_handle = tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        use std::io::Write;
        let mut writer = std::io::BufWriter::with_capacity(crate::tuning::get().http_upload_buf_kb * 1024, raw_file);
        let mut rx = rx; // move into blocking thread
        let mut write_count: u64 = 0;
        let mut write_bytes: u64 = 0;
        let mut write_time_ns: u64 = 0;
        let writer_start = std::time::Instant::now();
        const WRITER_DIAG_INTERVAL: u64 = 16;
        while let Some(chunk) = rx.blocking_recv() {
            let chunk_len = chunk.len() as u64;
            let t = std::time::Instant::now();
            writer.write_all(&chunk)?;
            write_time_ns += t.elapsed().as_nanos() as u64;
            write_count += 1;
            write_bytes += chunk_len;
            if write_count.is_multiple_of(WRITER_DIAG_INTERVAL) {
                let disk_mbps = if write_time_ns > 0 {
                    (write_bytes as u128 * 1_000_000_000) / (write_time_ns as u128 * 1024 * 1024)
                } else { 0 };
                tracing::debug!(
                    "[PerfDiag] receiver_writer: writes={} bytes={} write_ms={} disk_MBps~={}",
                    write_count, write_bytes, write_time_ns / 1_000_000, disk_mbps
                );
                write_time_ns = 0;
            }
        }
        let t_flush = std::time::Instant::now();
        writer.flush()?;
        let flush_ms = t_flush.elapsed().as_millis();
        tracing::info!(
            "[PerfDiag] receiver_writer_done: total_writes={} total_bytes={} total_time={:.2}s flush_ms={}",
            write_count, write_bytes, writer_start.elapsed().as_secs_f64(), flush_ms
        );
        Ok(())
    });

    if bytes_written > 0 {
        transfer_entry.tracker.update(bytes_written, Instant::now(), transfer_entry.started_at);
    }

    let mut was_cancelled = false;
    let mut stream_error = false;
    let mut write_error = false;

    // Stream body chunks — accumulate hyper frames (8-16KB) into 2MB chunks before sending
    // to the writer thread. Reduces channel operations ~130x for 1GB files.
    // Tracker update throttled every 256KB to reduce Instant::now() syscalls.
    const TRACKER_UPDATE_INTERVAL: u64 = 256 * 1024;
    let mut bytes_since_update: u64 = 0;
    let mut accum = bytes::BytesMut::with_capacity(TARGET_CHUNK);
    let mut frame_count: u64 = 0;
    let mut accum_flush_count: u64 = 0;
    let mut channel_send_ns: u64 = 0;
    let mut diag_batch_start = Instant::now();
    let receiver_start = Instant::now();
    const RECV_DIAG_INTERVAL: u64 = 16; // log ogni 16 flush (~32MB)

    {
        use futures::StreamExt;
        let data_stream = axum::body::Body::into_data_stream(body);
        let mut stream = std::pin::pin!(data_stream);

        while let Some(chunk) = stream.next().await {
            match chunk {
                Ok(data) => {
                    if transfer_entry.tracker.cancelled.load(Ordering::Relaxed) {
                        was_cancelled = true;
                        break;
                    }
                    let len = data.len() as u64;
                    bytes_written += len;
                    if bytes_written > max_upload_bytes {
                        was_cancelled = true;
                        break;
                    }
                    bytes_since_update += len;
                    frame_count += 1;
                    accum.extend_from_slice(&data);

                    if accum.len() >= TARGET_CHUNK {
                        accum_flush_count += 1;
                        let t_send = Instant::now();
                        if tx.send(accum.split().freeze()).await.is_err() {
                            // Writer thread crashed — disk error
                            write_error = true;
                            break;
                        }
                        channel_send_ns += t_send.elapsed().as_nanos() as u64;

                        if accum_flush_count.is_multiple_of(RECV_DIAG_INTERVAL) {
                            let batch_ms = diag_batch_start.elapsed().as_millis().max(1);
                            let elapsed_total_ms = receiver_start.elapsed().as_millis().max(1);
                            let net_mbps = (bytes_written as u128 * 1000) / (elapsed_total_ms * 1024 * 1024);
                            let avg_frame_bytes = if frame_count > 0 { bytes_written / frame_count } else { 0 };
                            tracing::debug!(
                                "[PerfDiag] receiver_accum: frames={} flushes={} bytes={}/{} net_MBps~={} chan_send_ms={} avg_frame_bytes={}",
                                frame_count, accum_flush_count, bytes_written, file_size.unwrap_or(0),
                                net_mbps, channel_send_ns / 1_000_000, avg_frame_bytes
                            );
                            diag_batch_start = Instant::now();
                            channel_send_ns = 0;
                            let _ = batch_ms; // suppress unused warning
                        }
                    }

                    if bytes_since_update >= TRACKER_UPDATE_INTERVAL {
                        // Il reporter 1 Hz legge dal tracker ed emette
                        // TransferProgress off-path (TT-10).
                        transfer_entry.tracker.update(bytes_written, Instant::now(), transfer_entry.started_at);
                        bytes_since_update = 0;
                    }
                }
                Err(e) => {
                    tracing::warn!("[DropLink] Raw upload stream interrotto per '{}': {} ({} bytes ricevuti)", filename, e, bytes_written);
                    stream_error = true;
                    break;
                }
            }
        }
        // stream (and body) dropped here — forces TCP connection reset on cancel
    }

    // Flush remaining accumulated bytes to the writer thread
    if !accum.is_empty() && !was_cancelled && !stream_error && !write_error
        && tx.send(accum.freeze()).await.is_err() {
            write_error = true;
        }

    // Signal writer thread to finish (drop sender closes the channel)
    drop(tx);

    // Wait for writer thread to flush and close
    let writer_result = writer_handle.await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if let Err(e) = writer_result {
        tracing::error!("[DropLink] Errore scrittura disco: {}", e);
        if !was_cancelled && !stream_error {
            write_error = true;
        }
    }

    // Final tracker update
    transfer_entry.tracker.update(bytes_written, Instant::now(), transfer_entry.started_at);

    {
        let total_secs = receiver_start.elapsed().as_secs_f64();
        let avg_mbps = if total_secs > 0.0 { (bytes_written as f64 / total_secs) / (1024.0 * 1024.0) } else { 0.0 };
        tracing::info!(
            "[PerfDiag] receiver_done: file='{}' bytes={}/{} time={:.2}s avg_MBps={:.1} frames={} flushes={}",
            filename, bytes_written, file_size.unwrap_or(0), total_secs, avg_mbps, frame_count, accum_flush_count
        );
    }

    // Handle cancellation / connection lost / disk error
    if was_cancelled || stream_error || write_error {
        if !writing_to_partial {
            let _ = tokio::fs::remove_file(&dest).await;
        }
        if was_cancelled {
            tracing::info!("[DropLink] Raw upload annullato: '{}' — partial={}", filename, writing_to_partial);
            transfer::complete(&transfer_id, TransferState::Cancelled, Some("Trasferimento annullato".into()));
        } else if write_error {
            tracing::error!("[DropLink] Raw upload errore disco: '{}' ({} bytes)", filename, bytes_written);
            transfer::complete(&transfer_id, TransferState::Failed, Some(transfer::coded(crate::error_code::WRITE_FAILED, "Errore scrittura disco")));
        } else {
            tracing::info!("[DropLink] Connessione persa (raw): '{}' ({} bytes, partial={})", filename, bytes_written, writing_to_partial);
            transfer::complete(&transfer_id, TransferState::Failed, Some("Connessione interrotta".into()));
        }
        let mut s = state.write().await;
        s.active_transfers.remove(&transfer_id);
        s.notify_discovery_status();
        return Ok((
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CONTENT_TYPE, "application/json")],
            r#"{"status":"cancelled"}"#.to_string(),
        ));
    }

    // Yield per dare tempo alla FFI cancel_transfer di propagarsi:
    // se l'utente ha premuto "Annulla" sull'UI subito dopo l'ultimo byte ricevuto,
    // la call FFI (Swift→Rust) potrebbe non aver ancora impostato il flag `cancelled`
    // perché era in attesa del lock o dello scheduler. Un yield cede il controllo
    // al runtime Tokio, che può eseguire altri task (compresi quelli che impostano i flag).
    tokio::task::yield_now().await;

    // Re-check cancellazione: il ricevente può aver cancellato dopo che tutti i byte
    // sono già stati ricevuti (race condition con il loop di upload già uscito).
    if transfer_entry.tracker.cancelled.load(Ordering::Relaxed) || transfer::are_uploads_rejected() {
        if !writing_to_partial {
            let _ = tokio::fs::remove_file(&dest).await;
        }
        tracing::info!("[DropLink] Upload completato ma annullato dal ricevente: '{}' — cleaning up", filename);
        transfer::complete(&transfer_id, TransferState::Cancelled, Some("Trasferimento annullato".into()));
        let mut s = state.write().await;
        s.active_transfers.remove(&transfer_id);
        s.notify_discovery_status();
        return Ok((
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CONTENT_TYPE, "application/json")],
            r#"{"status":"cancelled"}"#.to_string(),
        ));
    }

    // Check if transfer is actually complete (client may have disconnected cleanly mid-transfer)
    let is_complete = match file_size {
        Some(total) => bytes_written >= total,
        None => true, // no size header — assume complete
    };

    if !is_complete {
        // Client disconnected cleanly but didn't send all data
        tracing::warn!(
            "[DropLink] Raw upload incompleto: '{}' ({}/{} bytes)",
            filename, bytes_written, file_size.unwrap_or(0)
        );
        transfer::complete(&transfer_id, TransferState::Failed, Some(transfer::coded(crate::error_code::INCOMPLETE, "Trasferimento incompleto")));
        let mut s = state.write().await;
        s.active_transfers.remove(&transfer_id);
        s.notify_discovery_status();
        // Keep partial file for resume
        return Ok((
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CONTENT_TYPE, "application/json")],
            r#"{"status":"incomplete"}"#.to_string(),
        ));
    }

    // Completion logic — transfer is verified complete
    let final_bytes = bytes_written;
    let (saved_name, saved_path) = if writing_to_partial {
        let (final_dest, final_name) = unique_path(&save_path, &original_filename);
        if let Err(e) = tokio::fs::rename(&dest, &final_dest).await {
            tracing::error!("[DropLink] Errore spostamento file da partial: {}", e);
            if let Err(e2) = tokio::fs::copy(&dest, &final_dest).await {
                tracing::error!("[DropLink] Errore copia fallback: {}", e2);
                return Err(StatusCode::INTERNAL_SERVER_ERROR);
            }
            let _ = tokio::fs::remove_file(&dest).await;
        }
        let _ = tokio::fs::remove_dir(&partial_dir).await; // remove if empty
        tracing::info!("[DropLink] Raw resume completato: {} → {}", filename, final_name);
        transfer::set_save_path(&transfer_id, final_dest.to_string_lossy().to_string());
        transfer::complete(&transfer_id, TransferState::Completed, None);
        record_received_file(&state, &transfer_id, final_name.clone(), final_bytes, final_dest.to_string_lossy().to_string()).await;
        (final_name, final_dest)
    } else {
        transfer::set_save_path(&transfer_id, dest.to_string_lossy().to_string());
        transfer::complete(&transfer_id, TransferState::Completed, None);
        record_received_file(&state, &transfer_id, filename.clone(), final_bytes, dest.to_string_lossy().to_string()).await;
        tracing::info!("[DropLink] Raw file salvato: {} ({} bytes)", filename, final_bytes);
        (filename, dest.clone())
    };

    // Finestra di cancellazione post-completamento: attende 150ms per dare tempo
    // all'utente di premere "Annulla" sull'UI dopo aver visto il 100% ma prima
    // che il sender riceva il 200 OK.
    // Usa il tracker dell'entry corrente (Arc ancora vivo anche dopo complete())
    // per evitare falsi positivi da cancel di transfer precedenti.
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    if transfer_entry.tracker.cancelled.load(Ordering::Relaxed) {
        let _ = tokio::fs::remove_file(&saved_path).await;
        tracing::info!("[DropLink] Upload annullato dal ricevente dopo completamento: '{}'", saved_name);
        // Re-emit TransferFailed per sovrascrivere il TransferCompleted già emesso:
        // il receiver ha premuto Annulla subito dopo il 100%, il file è stato eliminato.
        crate::event_bus::emit(crate::event_bus::DropLinkEvent::TransferFailed {
            id: transfer_id.clone(),
            reason: "cancelled_by_user".into(),
            error: "Trasferimento annullato".to_string(),
            direction: transfer_entry.direction.as_str().into(),
            filename: transfer_entry.filename.clone(),
            peer_name: transfer_entry.peer_name_str(),
        });
        let mut s = state.write().await;
        s.active_transfers.remove(&transfer_id);
        s.notify_discovery_status();
        return Ok((
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CONTENT_TYPE, "application/json")],
            r#"{"status":"cancelled"}"#.to_string(),
        ));
    }

    let json = serde_json::json!({
        "status": "ok",
        "file": saved_name
    });
    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        json.to_string(),
    ))
}

// ─── Upload Resume ────────────────────────────────────────────────

#[derive(serde::Deserialize)]
struct UploadStatusQuery {
    file_id: String,
    #[serde(default)]
    token: Option<String>,
}

/// GET /upload/status — Check bytes received for a partial upload
async fn upload_resume_status(
    State(state): State<SharedState>,
    Query(q): Query<UploadStatusQuery>,
) -> Result<impl IntoResponse, StatusCode> {
    require_token(&state, &q.token).await?;

    if transfer::are_uploads_rejected() {
        return Err(StatusCode::GONE);
    }

    let save_path = {
        let s = state.read().await;
        if !s.receiving_enabled {
            return Err(StatusCode::FORBIDDEN);
        }
        s.receive_save_path
            .clone()
            .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?
    };

    let partial_dir = save_path.join(".droplink_partial");
    let safe_id = sanitize_file_id(&q.file_id);
    let partial_file = partial_dir.join(&safe_id);

    let bytes_received = match tokio::fs::metadata(&partial_file).await {
        Ok(meta) => meta.len(),
        Err(_) => 0,
    };

    let json = serde_json::json!({ "bytes_received": bytes_received });
    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        json.to_string(),
    ))
}

/// Remove partial files older than 1 hour
pub async fn cleanup_stale_partials(save_path: &std::path::Path) {
    let partial_dir = save_path.join(".droplink_partial");
    let Ok(mut entries) = tokio::fs::read_dir(&partial_dir).await else {
        return;
    };
    let Some(cutoff) = std::time::SystemTime::now().checked_sub(std::time::Duration::from_secs(3600)) else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        if let Ok(meta) = entry.metadata().await {
            if let Ok(modified) = meta.modified() {
                if modified < cutoff {
                    let _ = tokio::fs::remove_file(entry.path()).await;
                    tracing::debug!("[DropLink] Cleaned stale partial: {:?}", entry.file_name());
                }
            }
        }
    }
}

/// Sanitize a file_id for filesystem safety: keep only alphanumeric, dash, dot, underscore.
fn sanitize_file_id(id: &str) -> String {
    id.chars()
        .filter(|c| c.is_alphanumeric() || *c == '-' || *c == '.' || *c == '_')
        .collect()
}

/// Record a received file in state (increment counter, push to received_files with bounded size).
pub async fn record_received_file(state: &SharedState, transfer_id: &str, name: String, size: u64, path: String) {
    // Emetti evento FileReceived (push alla UI)
    crate::event_bus::emit(crate::event_bus::DropLinkEvent::FileReceived {
        filename: name.clone(),
        size,
        path: path.clone(),
    });

    let mut s = state.write().await;
    s.active_transfers.remove(transfer_id);
    s.notify_discovery_status();
    s.received_total_count += 1;
    if s.received_files.len() >= crate::state::MAX_RECEIVED_FILES {
        s.received_files.pop_front();
    }
    s.received_files.push_back(crate::state::ReceivedFile {
        name,
        size,
        path,
        received_at: std::time::Instant::now(),
    });
}

/// Riduce un filename client-controlled al solo basename, rifiutando path
/// separator, NUL, componenti vuoti e `.`/`..`. Ritorna un fallback UUID se
/// l'input non produce un basename utilizzabile.
pub fn sanitize_upload_filename(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches(|c: char| c == '\0');
    let basename = std::path::Path::new(trimmed)
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.replace('\0', ""))
        .filter(|s| !s.is_empty() && s != "." && s != ".." && !s.contains('/') && !s.contains('\\'));
    basename.unwrap_or_else(|| format!("upload_{}", uuid::Uuid::new_v4()))
}

/// Genera un path univoco nella directory, aggiungendo " (1)", " (2)", ecc.
/// se il file esiste già (stesso comportamento di macOS/Finder).
///
/// NOTA: il `filename` viene sempre sanitizzato via `sanitize_upload_filename`,
/// quindi i chiamanti non possono accidentalmente scrivere fuori da `dir`.
pub fn unique_path(dir: &std::path::Path, filename: &str) -> (std::path::PathBuf, String) {
    let filename = sanitize_upload_filename(filename);
    let filename = filename.as_str();
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return (candidate, filename.to_string());
    }

    let path = std::path::Path::new(filename);
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();

    for i in 1..1000 {
        let new_name = format!("{} ({}){}", stem, i, ext);
        let candidate = dir.join(&new_name);
        if !candidate.exists() {
            return (candidate, new_name);
        }
    }

    // Fallback con UUID
    let new_name = format!("{}_{}{}", stem, uuid::Uuid::new_v4(), ext);
    let candidate = dir.join(&new_name);
    (candidate, new_name)
}

/// Chiude un upload che fallisce prima della ricezione. Senza, il trasferimento
/// resta attivo e il dispositivo risulta occupato.
async fn abort_upload(state: &SharedState, transfer_id: &str) {
    transfer::complete(transfer_id, TransferState::Failed, Some(transfer::coded(crate::error_code::FILE_UNAVAILABLE, "Errore apertura file")));
    let mut s = state.write().await;
    s.active_transfers.remove(transfer_id);
    s.notify_discovery_status();
}

// ─── AirDrop-style transfer request handlers ────────────────────

use crate::types::{TransferRequest, TransferRequestStatus, FilePreview};

#[derive(serde::Deserialize)]
struct TransferRequestBody {
    request_id: String,
    sender_name: String,
    #[serde(default)]
    sender_ip: String,
    #[serde(default)]
    sender_port: u16,
    files: Vec<FilePreview>,
    #[serde(default)]
    password_protected: bool,
    #[serde(default)]
    pull_capable: bool,
    // bundle_zip_name/bundle_zip_size removed — kept in serde for backward compat
    #[serde(default, rename = "bundle_zip_name")]
    _bundle_zip_name: Option<String>,
    #[serde(default, rename = "bundle_zip_size")]
    _bundle_zip_size: Option<u64>,
}

/// Check if X-Request-Id header is present and authorized (one-time use).
async fn check_request_id_auth(state: &SharedState, headers: &HeaderMap) -> bool {
    if let Some(rid) = headers.get("X-Request-Id").and_then(|v| v.to_str().ok()) {
        let mut s = state.write().await;
        s.sweep_expired_requests();
        if s.accepted_request_ids.remove(rid) {
            tracing::info!("[DropLink] Upload authorized via X-Request-Id: {}", rid);
            return true;
        }
    }
    false
}

/// POST /api/transfer-request — Receive a transfer request from a peer.
async fn handle_transfer_request(
    State(state): State<SharedState>,
    peer: Option<axum::Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    axum::extract::Json(body): axum::extract::Json<TransferRequestBody>,
) -> Result<impl IntoResponse, StatusCode> {
    let req = TransferRequest {
        request_id: body.request_id.clone(),
        sender_name: body.sender_name,
        // Il destinatario scarica dall'indirizzo reale della connessione, non da quello dichiarato.
        sender_ip: peer.map_or(body.sender_ip, |p| p.0 .0.ip().to_canonical().to_string()),
        sender_port: body.sender_port,
        files: body.files,
        password_protected: body.password_protected,
        status: TransferRequestStatus::Pending,
        created_at: Some(std::time::Instant::now()),
    };
    let pull_capable = body.pull_capable;

    // TT-04: sweep + rate-limit + insert + emit condivisi col path QUIC.
    let accepted = {
        let mut s = state.write().await;
        s.register_transfer_request(req)
    };
    if !accepted {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }

    tracing::info!("[DropLink] Transfer request received: {} pull_capable={}", body.request_id, pull_capable);

    Ok(axum::Json(serde_json::json!({
        "status": "pending",
        "request_id": body.request_id,
        "pull_accepted": pull_capable,
    })))
}

/// GET /api/transfer-request/:id/status — Poll transfer request status.
async fn transfer_request_status(
    State(state): State<SharedState>,
    Path(request_id): Path<String>,
) -> Result<impl IntoResponse, StatusCode> {
    let mut s = state.write().await;
    s.sweep_expired_requests();

    match s.request_statuses.get(&request_id) {
        Some(status) => {
            let status_str = match status {
                TransferRequestStatus::Pending => "pending",
                TransferRequestStatus::Accepted => "accepted",
                TransferRequestStatus::Rejected => "rejected",
                TransferRequestStatus::Expired => "expired",
            };
            Ok(axum::Json(serde_json::json!({ "status": status_str })))
        }
        None => Err(StatusCode::NOT_FOUND),
    }
}

// ─── Utility ─────────────────────────────────────────────────────

/// Pure retry helper: invoca `op` finché non ritorna `Ok`, fino a
/// `max_attempts` tentativi, dormendo per `delay_provider(attempt)` tra
/// un tentativo e l'altro.
///
/// Estratta come funzione pura per permettere test deterministici (senza
/// dover mockare `SharedState`). Usata da `re_announce_with_retry`.
#[cfg(any(feature = "local-network", test))]
async fn retry_with_backoff<F, Fut, E>(
    mut op: F,
    max_attempts: usize,
    mut delay_provider: impl FnMut(usize) -> std::time::Duration,
) -> Result<(), E>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<(), E>>,
    E: std::fmt::Display,
{
    let mut last_err: Option<E> = None;
    for attempt in 0..max_attempts {
        match op().await {
            Ok(()) => {
                tracing::debug!(
                    "[retry_with_backoff] successo al tentativo {}",
                    attempt + 1
                );
                return Ok(());
            }
            Err(e) => {
                tracing::debug!(
                    "[retry_with_backoff] tentativo {} fallito: {}",
                    attempt + 1,
                    e
                );
                last_err = Some(e);
            }
        }
        if attempt + 1 < max_attempts {
            let delay = delay_provider(attempt);
            tokio::time::sleep(delay).await;
        }
    }
    Err(last_err.expect("max_attempts must be > 0"))
}

/// Il primo bind HTTP è riuscito: prima di allora una porta chiusa è un avvio in corso.
static HTTP_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// iOS chiude i socket in ascolto di un'app sospesa (blocco schermo): al ritorno in primo
/// piano la porta rifiuta e gli altri dispositivi non ci vedono più. Se è così riapre HTTP,
/// QUIC e HTTP/3 sulle stesse porte, altrimenti non fa nulla.
///
/// Come `respawn_http_accept`, da chiamare fuori dal runtime tokio.
pub fn reopen_closed_sockets() {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !HTTP_STARTED.load(std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let reopen = crate::state::get_runtime().block_on(async {
        let (port, cancel) = {
            let s = crate::state::get_state().read().await;
            (s.config.port, s.http_accept_cancel.clone())
        };
        // Cancellato: il server è spento di proposito (trasferimento relay o stop).
        let refused = matches!(
            tokio::net::TcpStream::connect(("127.0.0.1", port)).await,
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused
        );
        if cancel.is_cancelled() || !refused {
            return false;
        }
        tracing::warn!("[HTTP] porta {port} chiusa dal sistema: riapro i socket");
        cancel.cancel();
        // Il socket morto occupa ancora la porta: il passaggio dalla 0 lo chiude.
        for p in [0, port] {
            if let Err(e) = crate::h3::rebind(p) {
                tracing::error!("[HTTP/3] riapertura fallita: {e:#}");
            }
        }
        if let Some(t) = crate::state::get_quic_transport() {
            for p in [0, port + 1] {
                if let Err(e) = t.rebind(p).await {
                    tracing::error!("[QUIC] riapertura fallita: {e:#}");
                }
            }
        }
        true
    });
    if reopen {
        respawn_http_accept();
    }
}

/// Re-spawn del loop axum (HTTP server) dopo una cancellazione via
/// `http_accept_cancel`. Il socket TCP originale è stato droppato
/// insieme alla task axum terminata; ri-binda la stessa porta e
/// ri-costruisce la Router.
///
/// Sicuro da chiamare solo fuori dal runtime tokio (es. da uno
/// std::thread spawnato da service_lifecycle).
pub fn respawn_http_accept() {
    let rt = crate::state::get_runtime();
    let state = crate::state::get_state().clone();
    rt.block_on(async move {
        let port = {
            let s = state.read().await;
            s.config.port
        };

        // Bind con retry: la graceful-shutdown del vecchio axum può lasciare
        // la porta brevemente occupata anche con SO_REUSEADDR. 5 tentativi
        // × 50 ms = max 250 ms di attesa (trascurabile per l'utente).
        use axum::serve::ListenerExt;
        let listener = match bind_http_listener_with_retry(port, 5, 50).await {
            Ok(l) => l.tap_io(|tcp| {
                let tun = crate::tuning::get();
                let _ = tcp.set_nodelay(tun.http_tcp_nodelay);
                let sref = socket2::SockRef::from(&*tcp);
                let _ = sref.set_send_buffer_size(tun.http_tcp_sndbuf_mb * 1024 * 1024);
            }),
            Err(e) => {
                tracing::error!("[HTTP] respawn: bind fallito sulla porta {port}: {e}");
                return;
            }
        };

        // Solo ora che il bind è riuscito, installa il nuovo cancel token
        // nello state. Se il bind avesse fallito, state.http_accept_cancel
        // sarebbe rimasto nella vecchia istanza (già cancellata) — corretto
        // perché il servizio è effettivamente down finché il prossimo
        // respawn non lo rimette su.
        let new_cancel = tokio_util::sync::CancellationToken::new();
        {
            let mut s = state.write().await;
            s.http_accept_cancel = new_cancel.clone();
        }

        let app = create_router(state.clone()).await;

        tokio::spawn(async move {
            serve_http(listener, app, new_cancel).await;
            tracing::info!("[HTTP] Respawned server shutdown signal");
        });

        tracing::info!("[HTTP] Accept loop respawned on port {port}");
    });
}

/// Bind un `TcpListener` per l'HTTP server con le opzioni standard
/// (SO_REUSEADDR, nonblocking, keepalive 15s/5s, buffer 2 MB, backlog 1024).
///
/// `attempts` ≥ 1 e `backoff_ms` controllano retry sul bind:
/// - `attempts=20, backoff_ms=500` → startup: attende che il processo precedente liberi la porta
/// - `attempts=5, backoff_ms=50` → retry per la finestra graceful-shutdown
///   del vecchio axum (usato da `respawn_http_accept`)
///
/// NOTA: **non** applica `tap_io`. Il chiamante decide quali ulteriori
/// tuning per-connessione applicare (es. SNDBUF 8 MB + diagnostic logging
/// allo startup iniziale, solo SNDBUF al respawn).
async fn bind_http_listener_with_retry(
    port: u16,
    attempts: u32,
    backoff_ms: u64,
) -> std::io::Result<tokio::net::TcpListener> {
    let attempts = attempts.max(1);
    let mut last_err: Option<std::io::Error> = None;

    for attempt in 0..attempts {
        let (socket, addr) = wildcard_socket(socket2::Type::STREAM, port)?;
        socket.set_reuse_address(true)?;
        socket.set_nonblocking(true)?;
        let keepalive = socket2::TcpKeepalive::new()
            .with_time(std::time::Duration::from_secs(15))
            .with_interval(std::time::Duration::from_secs(5));
        // keepalive è un "nice to have": fallimento non blocca il bind.
        if let Err(e) = socket.set_tcp_keepalive(&keepalive) {
            tracing::warn!("[HTTP] set_tcp_keepalive: {e}");
        }
        let _ = socket.set_recv_buffer_size(2 * 1024 * 1024);
        let _ = socket.set_send_buffer_size(2 * 1024 * 1024);

        match socket.bind(&socket2::SockAddr::from(addr)) {
            Ok(()) => {
                socket.listen(1024)?;
                return tokio::net::TcpListener::from_std(std::net::TcpListener::from(socket));
            }
            Err(e) => {
                tracing::debug!(
                    "[HTTP] bind attempt {}/{} on {addr} failed: {e}",
                    attempt + 1,
                    attempts
                );
                last_err = Some(e);
                if attempt + 1 < attempts && backoff_ms > 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
                }
            }
        }
    }

    Err(last_err.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::AddrInUse, "bind retries exhausted")
    }))
}

/// Socket non ancora legato per l'ascolto su tutte le interfacce, con il suo indirizzo:
/// `[::]` dual-stack (IPv4 arriva come `::ffff:a.b.c.d`), oppure `0.0.0.0` se IPv6 manca.
/// `IPV6_V6ONLY` va spento a mano: su Windows è acceso di default.
pub(crate) fn wildcard_socket(ty: socket2::Type, port: u16) -> std::io::Result<(socket2::Socket, SocketAddr)> {
    use std::net::{Ipv4Addr, Ipv6Addr};
    let v6 = socket2::Socket::new(socket2::Domain::IPV6, ty, None).and_then(|s| s.set_only_v6(false).map(|()| s));
    match v6 {
        Ok(s) => Ok((s, SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)))),
        Err(e) => {
            tracing::warn!("[NET] IPv6 non disponibile ({e}): ascolto solo IPv4");
            let s = socket2::Socket::new(socket2::Domain::IPV4, ty, None)?;
            Ok((s, SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))))
        }
    }
}

/// Re-spawn del loop QUIC accept dopo una cancellazione via
/// `quic_accept_cancel`. Il QUIC transport singleton è riusato —
/// solo il task che wrappa `accept_loop` viene ri-creato con un
/// nuovo cancel token.
///
/// Sicuro da chiamare solo fuori dal runtime tokio (es. da uno
/// std::thread spawnato da service_lifecycle).
pub fn respawn_quic_accept() {
    let rt = crate::state::get_runtime();
    let state = crate::state::get_state().clone();
    rt.block_on(async move {
        // Ottieni prima il transport singleton: se non inizializzato non ha
        // senso installare un nuovo token nello state (rimane coerente:
        // token vecchio = già cancellato = QUIC down, e stop).
        let Some(transport) = crate::state::get_quic_transport().cloned() else {
            tracing::error!("[QUIC] respawn: transport singleton not initialized");
            return;
        };

        // Fresh cancel token (il precedente è già cancellato). L'Endpoint
        // QUIC resta aperto (accept_loop non lo chiude al cancel) — il
        // nuovo loop riusa lo stesso Endpoint.
        let new_cancel = tokio_util::sync::CancellationToken::new();
        {
            let mut s = state.write().await;
            s.quic_accept_cancel = new_cancel.clone();
        }

        spawn_quic_accept_task(state, transport, new_cancel);
        tracing::info!("[QUIC] Accept loop respawned");
    });
}

/// Spawn del task che pilota `QuicTransport::accept_loop` fino al cancel
/// del token. Usato sia dallo startup iniziale (`server::start`) che dal
/// respawn post-shutdown (`respawn_quic_accept`).
///
/// L'Endpoint QUIC NON viene chiuso quando il token scatta: vedi
/// `QuicTransport::accept_loop` — il transport è singleton e deve
/// restare valido per il respawn successivo.
fn spawn_quic_accept_task(
    state: SharedState,
    transport: std::sync::Arc<crate::quic::QuicTransport>,
    cancel: tokio_util::sync::CancellationToken,
) {
    tokio::spawn(async move {
        transport.accept_loop(state, cancel).await;
    });
}

/// Ritenta `Discovery::re_announce_with_cert_fp` con backoff esponenziale
/// finché non riesce o finché non si esauriscono i tentativi. Pensata per
/// essere spawnata in background: il `QuicTransport` globale potrebbe non
/// essere ancora inizializzato quando il primo tentativo parte.
#[cfg(feature = "local-network")]
async fn re_announce_with_retry(
    state: SharedState,
    max_attempts: usize,
    mut delay_provider: impl FnMut(usize) -> std::time::Duration,
) {
    let op = || {
        let state = state.clone();
        async move {
            let mut s = state.write().await;
            match s.discovery.as_mut() {
                Some(d) => d.re_announce_with_cert_fp(),
                // Nessuna discovery attiva: niente da fare, consideriamo
                // il lavoro come "completato".
                None => Ok(()),
            }
        }
    };

    match retry_with_backoff(op, max_attempts, |attempt| delay_provider(attempt)).await {
        Ok(()) => {
            tracing::info!(
                "[Discovery] re-announce con cert_fp riuscito (entro {} tentativi)",
                max_attempts
            );
        }
        Err(e) => {
            tracing::warn!(
                "[Discovery] re-announce con cert_fp fallito dopo {} tentativi: {} — discovery degraded",
                max_attempts,
                e
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use crate::state::{CoreState, SharedFile};
    use crate::types::{CoreConfig, FileEntry};
    use std::io::Write;
    use std::sync::Arc;
    use tokio::sync::RwLock;
    use tower::ServiceExt;
    use axum::http::Request;

    /// Stato con "password obbligatoria" e password impostata o assente.
    fn password_state(require: bool, password: Option<&str>) -> SharedState {
        let mut s = CoreState::new(CoreConfig::default());
        s.require_password = require;
        s.share_password = password.map(str::to_string);
        Arc::new(RwLock::new(s))
    }

    #[tokio::test]
    async fn password_locked_require_token_and_auth_401() {
        use axum::response::IntoResponse;
        let state = password_state(true, None);
        assert_eq!(require_token(&state, &None).await, Err(StatusCode::UNAUTHORIZED));
        assert_eq!(
            require_token(&state, &Some("token".into())).await,
            Err(StatusCode::UNAUTHORIZED)
        );
        let body = axum::extract::Json(serde_json::json!({"password": ""}));
        let res = auth(State(state.clone()), body).await.into_response();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn password_free_require_token_and_auth_ok() {
        use axum::response::IntoResponse;
        let state = password_state(false, None);
        assert_eq!(require_token(&state, &None).await, Ok(()));
        let body = axum::extract::Json(serde_json::json!({"password": ""}));
        let res = auth(State(state.clone()), body).await.into_response();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn password_locked_status_password_protected_true() {
        use axum::response::IntoResponse;
        let state = password_state(true, None);
        let res = server_status(State(state)).await.into_response();
        let body = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["password_protected"], true);
    }

    #[tokio::test]
    async fn listener_http_accetta_ipv4_e_ipv6() {
        let listener = bind_http_listener_with_retry(0, 1, 0).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        for host in ["127.0.0.1", "::1"] {
            let client = tokio::net::TcpStream::connect((host, port));
            let (accepted, connected) = tokio::join!(listener.accept(), client);
            assert!(accepted.is_ok() && connected.is_ok(), "connessione via {host}");
        }
    }

    #[test]
    fn test_parse_range_header() {
        let size = 1000;
        // bytes=0-499
        assert_eq!(parse_range_header("bytes=0-499", size), Some((0, 499)));
        // bytes=500-999
        assert_eq!(parse_range_header("bytes=500-999", size), Some((500, 999)));
        // bytes=500-
        assert_eq!(parse_range_header("bytes=500-", size), Some((500, 999)));
        // bytes=-200 (ultimi 200 bytes)
        assert_eq!(parse_range_header("bytes=-200", size), Some((800, 999)));
        // bytes=0- (tutto il file)
        assert_eq!(parse_range_header("bytes=0-", size), Some((0, 999)));
        // End oltre il file → clamp
        assert_eq!(parse_range_header("bytes=900-2000", size), Some((900, 999)));
        // Start oltre il file → None
        assert_eq!(parse_range_header("bytes=1000-", size), None);
        // Multi-range → None
        assert_eq!(parse_range_header("bytes=0-100,200-300", size), None);
        // Header invalido
        assert_eq!(parse_range_header("chunks=0-100", size), None);
        // Suffix troppo grande
        assert_eq!(parse_range_header("bytes=-2000", size), None);
    }

    /// Helper: crea stato con file di test
    async fn setup_test_state(content: &[u8]) -> (SharedState, String, std::path::PathBuf, std::path::PathBuf) {
        let config = CoreConfig::default();
        let state = Arc::new(RwLock::new(CoreState::new(config)));

        let tmp_dir = std::env::temp_dir().join(format!("droplink_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let tmp_file = tmp_dir.join("test.txt");
        {
            let mut f = std::fs::File::create(&tmp_file).unwrap();
            f.write_all(content).unwrap();
        }

        let file_id = "test-uuid-1234".to_string();
        {
            let mut s = state.write().await;
            s.shared_files.insert(
                file_id.clone(),
                SharedFile {
                    entry: FileEntry {
                        id: file_id.clone(),
                        name: "test.txt".to_string(),
                        size: content.len() as u64,
                        mime: "text/plain".to_string(),
                        url: format!("http://127.0.0.1:7878/download/{}", file_id),
                        https_url: None,
                        downloads: 0,
                    },
                    path: tmp_file.clone(),
                    cleaned: false,
                    vzip: None,
                    peer_only: false,
                },
            );
        }

        (state, file_id, tmp_file, tmp_dir)
    }

    /// Un file offerto a un peer con invio diretto non esiste per le route HTTP.
    #[tokio::test]
    async fn invio_diretto_non_visibile_via_http() {
        let (state, file_id, _tmp_file, tmp_dir) = setup_test_state(b"segreto").await;
        state.write().await.shared_files.get_mut(&file_id).unwrap().peer_only = true;
        let app = create_router(state).await;

        let req = Request::builder().uri("/files").body(Body::empty()).unwrap();
        let body = to_bytes(app.clone().oneshot(req).await.unwrap().into_body(), 1024).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json["files"].as_array().unwrap().is_empty());

        for (method, uri) in [("GET", format!("/download/{file_id}")), ("HEAD", format!("/download/{file_id}")), ("GET", "/download/all".to_string())] {
            let req = Request::builder().method(method).uri(&uri).body(Body::empty()).unwrap();
            assert_eq!(app.clone().oneshot(req).await.unwrap().status(), StatusCode::NOT_FOUND, "{method} {uri}");
        }
        std::fs::remove_dir_all(&tmp_dir).ok();
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)] // serializzazione intenzionale dell'intero test
    async fn test_download_route() {
        // Serializza con i test che osservano TRANSFER_MODE/registry: il
        // download handler registra transfer Lan che flippano il flag globale.
        let _lifecycle_guard = crate::service_lifecycle::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (state, file_id, tmp_file, tmp_dir) = setup_test_state(b"hello world").await;
        let app = create_router(state.clone()).await;

        // Test /files — ritorna {"files": [...], "zip_only": bool}
        let req = Request::builder().uri("/files").body(Body::empty()).unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let arr = json["files"].as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["id"], file_id.as_str());

        // Test /download/{file_id} — full (200 OK)
        let req = Request::builder()
            .uri(format!("/download/{}", file_id))
            .body(Body::empty())
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers().get("Accept-Ranges").unwrap(), "bytes");

        let body = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
        assert_eq!(&body[..], b"hello world");

        // Cleanup
        std::fs::remove_file(&tmp_file).ok();
        std::fs::remove_dir(&tmp_dir).ok();
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)] // serializzazione intenzionale dell'intero test
    async fn test_download_range_request() {
        // Serializza con i test che osservano TRANSFER_MODE/registry (vedi
        // test_download_route).
        let _lifecycle_guard = crate::service_lifecycle::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (state, file_id, tmp_file, tmp_dir) = setup_test_state(b"hello world").await;
        let app = create_router(state.clone()).await;

        // Range: bytes=5-10 → " world" (6 bytes, 206 Partial Content)
        let req = Request::builder()
            .uri(format!("/download/{}", file_id))
            .header("Range", "bytes=5-10")
            .body(Body::empty())
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            resp.headers().get("Content-Range").unwrap(),
            "bytes 5-10/11"
        );
        assert_eq!(resp.headers().get("Content-Length").unwrap(), "6");
        assert_eq!(resp.headers().get("Accept-Ranges").unwrap(), "bytes");

        let body = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
        assert_eq!(&body[..], b" world");

        // HEAD request → Accept-Ranges: bytes, no body
        let req = Request::builder()
            .method("HEAD")
            .uri(format!("/download/{}", file_id))
            .body(Body::empty())
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers().get("Accept-Ranges").unwrap(), "bytes");
        assert_eq!(resp.headers().get("Content-Length").unwrap(), "11");

        // Invalid range → 416
        let req = Request::builder()
            .uri(format!("/download/{}", file_id))
            .header("Range", "bytes=20-30")
            .body(Body::empty())
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::RANGE_NOT_SATISFIABLE);

        // Cleanup
        std::fs::remove_file(&tmp_file).ok();
        std::fs::remove_dir(&tmp_dir).ok();
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)] // serializzazione intenzionale dell'intero test
    async fn test_upload_route() {
        // Serializza con i test che osservano TRANSFER_MODE/registry (vedi
        // test_download_route).
        let _lifecycle_guard = crate::service_lifecycle::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let config = CoreConfig::default();
        let state = Arc::new(RwLock::new(CoreState::new(config)));

        // Abilita ricezione
        let tmp_dir = std::env::temp_dir().join("droplink_upload_test");
        std::fs::create_dir_all(&tmp_dir).unwrap();
        {
            let mut s = state.write().await;
            s.receiving_enabled = true;
            s.receive_save_path = Some(tmp_dir.clone());
        }

        let app = create_router(state.clone()).await;

        // Costruisci multipart body
        let boundary = "----TestBoundary12345";
        let file_content = b"test file content here";
        let body_str = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"upload_test.txt\"\r\nContent-Type: text/plain\r\n\r\n{content}\r\n--{boundary}--\r\n",
            boundary = boundary,
            content = std::str::from_utf8(file_content).unwrap()
        );

        let req = Request::builder()
            .method("POST")
            .uri("/upload")
            .header("content-type", format!("multipart/form-data; boundary={}", boundary))
            .body(Body::from(body_str))
            .unwrap();

        let resp = app.oneshot(req).await.unwrap();
        eprintln!("Upload response status: {}", resp.status());
        let status = resp.status();
        let body = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
        let body_str = String::from_utf8_lossy(&body);
        eprintln!("Upload response body: {}", body_str);

        assert_eq!(status, StatusCode::OK, "Upload failed: {}", body_str);

        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["status"], "ok");
        assert_eq!(json["files"][0], "upload_test.txt");

        // Verifica che il file sia stato salvato
        let saved = tmp_dir.join("upload_test.txt");
        assert!(saved.exists(), "File non salvato su disco");
        let saved_content = std::fs::read(&saved).unwrap();
        assert_eq!(saved_content, file_content);

        // Verifica stato
        {
            let s = state.read().await;
            assert_eq!(s.received_files.len(), 1);
            assert_eq!(s.received_files[0].name, "upload_test.txt");
        }

        // Cleanup
        std::fs::remove_file(&saved).ok();
        std::fs::remove_dir(&tmp_dir).ok();
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)] // serializzazione intenzionale dell'intero test
    async fn upload_multipart_limita_memoria_e_parti() {
        let _lifecycle_guard = crate::service_lifecycle::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let state = Arc::new(RwLock::new(CoreState::new(CoreConfig::default())));
        let tmp_dir = std::env::temp_dir().join("droplink_upload_limits_test");
        std::fs::remove_dir_all(&tmp_dir).ok(); // un run fallito lascia i file: il conteggio sotto partirebbe sbagliato
        std::fs::create_dir_all(&tmp_dir).unwrap();
        {
            let mut s = state.write().await;
            s.receiving_enabled = true;
            s.receive_save_path = Some(tmp_dir.clone());
        }
        let post = |body: Vec<u8>| {
            Request::builder()
                .method("POST")
                .uri("/upload")
                .header("content-type", "multipart/form-data; boundary=B")
                .body(Body::from(body))
                .unwrap()
        };
        let app = create_router(state.clone()).await;

        // Preambolo senza delimitatore: senza tetto il parser lo tiene tutto in memoria.
        let resp = app.clone().oneshot(post(vec![b'x'; 9 * 1024 * 1024])).await.unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

        // Una parte oltre il tetto: la richiesta si ferma e il transfer mode termina.
        let part = "--B\r\nContent-Disposition: form-data; name=\"f\"; filename=\"p.txt\"\r\n\r\nx\r\n";
        let body = format!("{}--B--\r\n", part.repeat(MAX_UPLOAD_PARTS + 1));
        let resp = app.oneshot(post(body.into_bytes())).await.unwrap();
        assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(std::fs::read_dir(&tmp_dir).unwrap().count(), MAX_UPLOAD_PARTS);
        assert!(crate::service_lifecycle::current_channel().is_none());
        std::fs::remove_dir_all(&tmp_dir).ok();
    }

    // ── retry_with_backoff ────────────────────────────────────────
    //
    // Tests for the pure retry helper used by the QUIC re-announce
    // background task. The helper must:
    //   * return as soon as `op` returns Ok (without exhausting attempts)
    //   * stop after `max_attempts` consecutive Err results
    //   * use the `delay_provider` for the pause between attempts so
    //     tests can collapse waits to zero

    #[tokio::test]
    async fn test_retry_loop_exits_on_success() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;

        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_clone = attempts.clone();

        let result = retry_with_backoff::<_, _, &'static str>(
            move || {
                let attempts = attempts_clone.clone();
                async move {
                    let n = attempts.fetch_add(1, Ordering::SeqCst) + 1;
                    if n < 2 {
                        Err("not ready")
                    } else {
                        Ok(())
                    }
                }
            },
            5,
            |_attempt| Duration::from_millis(0),
        )
        .await;

        assert!(result.is_ok(), "atteso Ok al secondo tentativo, ottenuto {result:?}");
        assert_eq!(
            attempts.load(Ordering::SeqCst),
            2,
            "il loop doveva uscire dopo il primo successo"
        );
    }

    #[tokio::test]
    async fn test_retry_loop_exhausts_retries() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;

        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_clone = attempts.clone();

        let result = retry_with_backoff::<_, _, &'static str>(
            move || {
                let attempts = attempts_clone.clone();
                async move {
                    attempts.fetch_add(1, Ordering::SeqCst);
                    Err("still not ready")
                }
            },
            3,
            |_attempt| Duration::from_millis(0),
        )
        .await;

        assert!(
            result.is_err(),
            "atteso Err dopo aver esaurito i tentativi, ottenuto {result:?}"
        );
        assert_eq!(
            attempts.load(Ordering::SeqCst),
            3,
            "il loop doveva tentare esattamente max_attempts volte"
        );
    }
}

