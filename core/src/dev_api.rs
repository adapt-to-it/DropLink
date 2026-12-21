//! API di sviluppo per tuning e benchmark (`/api/dev/*`).
//! Compilato solo con la feature `dev-tuning`. Attivo solo con un token
//! (`DROPLINK_DEV_TOKEN` o file `dev-token` nella cartella dati): ogni richiesta deve portare lo stesso valore
//! nell'header `X-Dev-Token` (HTTP) o nel campo `token` (bench QUIC).

use crate::quic;
use crate::state::SharedState;
use crate::tuning::{self, Tuning};
use axum::{
    body::Body,
    extract::{Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
    Json, Router,
};
use bytes::Bytes;
use futures_util::stream::unfold;
use quinn::SendStream;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Instant;
use tokio::io::AsyncWriteExt;

/// GET/PUT /api/dev/tuning, GET /api/dev/blob, POST /api/dev/bench, sonde /api/dev/probe, /api/dev/fault, /api/dev/conns.
pub fn router() -> Router<SharedState> {
    Router::new()
        .route("/api/dev/tuning", get(get_tuning).put(put_tuning))
        .route("/api/dev/blob", get(blob))
        .route("/api/dev/bench", post(bench))
        .route("/api/dev/send-stats", get(send_stats))
        .route("/api/dev/share", post(share))
        .route("/api/dev/probe", get(get_probe).delete(reset_probe))
        .route("/api/dev/fault", put(put_fault))
        .route("/api/dev/conns", delete(close_conns))
        .route("/api/dev/receiving", put(put_receiving))
        .layer(axum::middleware::from_fn(require_token))
}

/// `DROPLINK_DEV_TOKEN`, altrimenti il file `dev-token` nella cartella dati
/// (su macOS il servizio XPC non eredita l'ambiente).
pub fn token() -> Option<String> {
    std::env::var("DROPLINK_DEV_TOKEN").ok()
        .or_else(|| std::fs::read_to_string(tuning::data_dir()?.join("dev-token")).ok())
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

/// Vero solo se `DROPLINK_DEV_TOKEN` è impostato e coincide con `given`.
pub fn token_ok(given: Option<&str>) -> bool {
    matches!((token(), given), (Some(t), Some(g)) if t == g)
}

async fn require_token(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let given = req.headers().get("x-dev-token").and_then(|v| v.to_str().ok());
    if token_ok(given) {
        next.run(req).await
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

const MIB: u64 = 1024 * 1024;
const CHUNK: usize = 1024 * 1024;
/// Chiavi di `Tuning` che richiedono il riavvio del core per avere effetto.
const RESTART_KEYS: &[&str] = &["quic_udp_buffer_mb", "quic_lan_socket"];

#[derive(Deserialize)]
pub struct BlobQuery {
    pub size: u64,
    #[serde(default)]
    pub rate: f64,
}

/// Ultima connessione QUIC accettata: le sue statistiche sono quelle del mittente del bench.
static LAST_CONN: std::sync::Mutex<Option<quinn::Connection>> = std::sync::Mutex::new(None);
/// Connessioni QUIC accettate ancora aperte, con l'istante di accettazione.
static ACCEPTED: std::sync::Mutex<Vec<(quinn::Connection, Instant)>> = std::sync::Mutex::new(Vec::new());

pub fn note_conn(conn: &quinn::Connection) {
    *LAST_CONN.lock().unwrap_or_else(|e| e.into_inner()) = Some(conn.clone());
    let mut accepted = ACCEPTED.lock().unwrap_or_else(|e| e.into_inner());
    accepted.retain(|(c, _)| c.close_reason().is_none());
    accepted.push((conn.clone(), Instant::now()));
}

/// Statistiche QUIC di una connessione, come `/api/dev/send-stats`.
fn conn_stats(conn: &quinn::Connection) -> serde_json::Value {
    let s = conn.stats();
    serde_json::json!({
        "rtt_ms": s.path.rtt.as_secs_f64() * 1000.0,
        "cwnd_kb": s.path.cwnd / 1024,
        "sent_packets": s.path.sent_packets,
        "lost_packets": s.path.lost_packets,
        "lost_pct": 100.0 * s.path.lost_packets as f64 / s.path.sent_packets.max(1) as f64,
        "congestion_events": s.path.congestion_events,
        "udp_tx_datagrams": s.udp_tx.datagrams,
        "udp_tx_ios": s.udp_tx.ios,
    })
}

/// Statistiche più `age_s` (None se ignota) e `closed`.
fn conn_entry(conn: &quinn::Connection, age_s: Option<f64>) -> serde_json::Value {
    let mut v = conn_stats(conn);
    v["age_s"] = serde_json::json!(age_s);
    v["closed"] = serde_json::json!(conn.close_reason().is_some());
    v
}

async fn send_stats() -> Json<serde_json::Value> {
    let Some(conn) = LAST_CONN.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return Json(serde_json::json!(null)) };
    Json(conn_stats(&conn))
}

/// Attende finché `sent` byte rispettano `rate` MB/s (0 = nessun limite).
async fn pace(start: Instant, sent: u64, rate: f64) {
    if rate > 0.0 {
        let due = std::time::Duration::from_secs_f64(sent as f64 / (rate * 1e6));
        tokio::time::sleep(due.saturating_sub(start.elapsed())).await;
    }
}

#[derive(Deserialize, Clone)]
pub struct BenchRequest {
    pub peer_ip: String,
    #[serde(default = "default_port")]
    pub peer_port: u16,
    /// "quic" | "http" | "pull" (percorso reale del direct share, su disco)
    pub mode: String,
    pub size_mb: u64,
    /// "null" (scarta) | "disk" (scrive un file temporaneo e lo cancella)
    #[serde(default = "default_sink")]
    pub sink: String,
    /// Solo QUIC: file condiviso reale sul peer invece dei dati generati.
    #[serde(default)]
    pub file_id: Option<String>,
    /// Connessioni parallele, ognuna con size_mb/streams (solo sink null).
    #[serde(default = "default_streams")]
    pub streams: u64,
    /// Limite di velocità del mittente in MB/s (0 = nessuno).
    #[serde(default)]
    pub rate_mbps: f64,
    /// Solo "pull": dimensione del file condiviso `file_id`.
    #[serde(default)]
    pub file_size: Option<u64>,
    /// Solo "pull": annulla il download dopo questi secondi (errore "timeout").
    #[serde(default)]
    pub max_secs: Option<u64>,
    /// Solo QUIC generato: KiB di ogni write del mittente e passo del pace.
    #[serde(default = "default_chunk_kb")]
    pub chunk_kb: u64,
}

#[derive(Deserialize)]
pub struct ShareRequest {
    #[serde(default)]
    pub path: String,
    /// Più percorsi o cartelle: archivio virtuale, come `share_files` dall'app.
    #[serde(default)]
    pub paths: Vec<String>,
}

/// Condivide un file per percorso, come la condivisione dall'app.
async fn share(Json(q): Json<ShareRequest>) -> Result<Json<crate::types::ShareResult>, (StatusCode, String)> {
    if !q.paths.is_empty() {
        return tokio::task::spawn_blocking(move || {
            let paths: Vec<std::path::PathBuf> = q.paths.iter().map(Into::into).collect();
            crate::api::sharing::share_files(&paths, "DropLink_dev")?;
            loop {
                let st = crate::api::sharing::get_compression_status()?;
                match st["state"].as_str() {
                    Some("Completed") => {
                        return Ok(crate::types::ShareResult {
                            url: st["url"].as_str().unwrap_or_default().into(),
                            file_id: st["file_id"].as_str().unwrap_or_default().into(),
                        })
                    }
                    Some("Failed") | Some("Cancelled") => {
                        return Err(crate::api::ApiError::Internal(st.to_string()))
                    }
                    _ => std::thread::sleep(std::time::Duration::from_millis(100)),
                }
            }
        })
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, format!("{e:?}")));
    }
    tokio::task::spawn_blocking(move || crate::api::sharing::share_file(std::path::Path::new(&q.path)))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, format!("{e:?}")))
}

fn default_port() -> u16 { 7878 }
fn default_sink() -> String { "null".into() }
fn default_streams() -> u64 { 1 }
fn default_chunk_kb() -> u64 { 1024 }

#[derive(Serialize, Default)]
pub struct BenchResult {
    pub mode: String,
    pub bytes: u64,
    pub secs: f64,
    pub mbps: f64,
    pub error: Option<String>,
    // Solo QUIC, letti da Connection::stats() a fine trasferimento
    pub rtt_ms: Option<f64>,
    pub cwnd_kb: Option<u64>,
    pub lost_packets: Option<u64>,
    pub congestion_events: Option<u64>,
    pub mtu: Option<u16>,
    /// Solo QUIC: durata della connect, in ms.
    pub connect_ms: Option<f64>,
}

async fn get_tuning() -> Json<Tuning> {
    Json((*tuning::get()).clone())
}

async fn put_tuning(Json(patch): Json<serde_json::Value>) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let before = tuning::get();
    let after = merge_patch(&before, &patch).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let restart_required = restart_required(&before, &after);
    tuning::set(after.clone());
    if let (Some(transport), Some(dir)) = (crate::state::get_quic_transport(), tuning::data_dir()) {
        transport
            .reload_transport(dir)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("reload transport: {e:#}")))?;
    }
    Ok(Json(serde_json::json!({
        "tuning": after,
        "restart_required": restart_required,
    })))
}

/// Unisce `patch` nei valori correnti. Chiave sconosciuta o tipo errato → errore.
/// Una chiave con valore `null` torna al default di `Tuning` per quella chiave.
fn merge_patch(current: &Tuning, patch: &serde_json::Value) -> Result<Tuning, String> {
    let patch = patch.as_object().ok_or("il corpo deve essere un oggetto JSON")?;
    let mut merged = serde_json::to_value(current).map_err(|e| e.to_string())?;
    let defaults = serde_json::to_value(Tuning::default()).map_err(|e| e.to_string())?;
    let obj = merged.as_object_mut().ok_or("tuning non serializzabile")?;
    for (k, v) in patch {
        if !obj.contains_key(k) {
            return Err(format!("chiave sconosciuta: {k}"));
        }
        let value = if v.is_null() { defaults[k.as_str()].clone() } else { v.clone() };
        obj.insert(k.clone(), value);
    }
    serde_json::from_value(merged).map_err(|e| format!("valore non valido: {e}"))
}

/// Chiavi di `RESTART_KEYS` il cui valore è cambiato tra `before` e `after`.
fn restart_required(before: &Tuning, after: &Tuning) -> Vec<&'static str> {
    let (Ok(b), Ok(a)) = (serde_json::to_value(before), serde_json::to_value(after)) else {
        return vec![];
    };
    RESTART_KEYS.iter().copied().filter(|k| b[*k] != a[*k]).collect()
}

/// Buffer casuale di `len` byte, generato una volta per richiesta.
fn random_chunk(len: usize) -> Bytes {
    use rand::RngCore;
    let mut buf = vec![0u8; len];
    rand::rng().fill_bytes(&mut buf);
    Bytes::from(buf)
}

async fn blob(Query(q): Query<BlobQuery>) -> Response {
    let (size, rate, start) = (q.size, q.rate, Instant::now());
    let stream = unfold((size, random_chunk(CHUNK)), move |(left, buf)| async move {
        if left == 0 {
            return None;
        }
        pace(start, size - left, rate).await;
        let n = left.min(CHUNK as u64) as usize;
        let item = Ok::<Bytes, std::io::Error>(buf.slice(..n));
        Some((item, (left - n as u64, buf)))
    });
    match Response::builder()
        .header(header::CONTENT_LENGTH, q.size)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from_stream(stream))
    {
        Ok(resp) => resp,
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn bench(Json(req): Json<BenchRequest>) -> Json<BenchResult> {
    if req.mode == "pull" {
        return Json(bench_pull(&req).await);
    }
    // Il cronometro parte prima di qualunque connessione.
    let start = Instant::now();
    let mut res = BenchResult { mode: req.mode.clone(), ..Default::default() };
    let n = req.streams.max(1);
    let part = BenchRequest { size_mb: req.size_mb / n, ..req.clone() };
    if n > 1 && (req.sink != "null" || part.size_mb == 0) {
        res.error = Some("streams > 1 richiede sink null e size_mb >= streams".into());
    } else {
        // La prima connessione porta le statistiche QUIC; i byte si sommano.
        let runs = futures::future::join_all((0..n).map(|_| async {
            let mut r = BenchResult::default();
            let e = run_bench(&part, &mut r).await.err();
            (r, e)
        }))
        .await;
        for (i, (r, e)) in runs.into_iter().enumerate() {
            if i == 0 {
                res = BenchResult { mode: res.mode, ..r };
            } else {
                res.bytes += r.bytes;
            }
            res.error = res.error.or(e);
        }
    }
    res.secs = start.elapsed().as_secs_f64();
    res.mbps = if res.secs > 0.0 { res.bytes as f64 / res.secs / 1e6 } else { 0.0 };
    Json(res)
}

/// Scarica il file condiviso `file_id` con `pull_file`, lo stesso codice del
/// direct share, e cancella il risultato.
async fn bench_pull(req: &BenchRequest) -> BenchResult {
    use crate::api::transfer::PullAttemptError;
    use crate::transfer::{TransferDirection, TransferNetwork, TransferSession};
    let mut res = BenchResult { mode: "pull".into(), ..Default::default() };
    let (Some(fid), Some(size)) = (&req.file_id, req.file_size) else {
        res.error = Some("pull richiede file_id e file_size".into());
        return res;
    };
    let id = uuid::Uuid::new_v4();
    let tmp = std::env::temp_dir().join(format!("droplink-bench-{id}.tmp"));
    let session = TransferSession::new(
        format!("bench-{id}"), "bench".into(),
        TransferDirection::Receiving, TransferNetwork::Lan,
        size, None, Some(fid.clone()),
    );
    let tmp_s = tmp.to_string_lossy();
    let pull = crate::api::transfer::pull_file(&req.peer_ip, req.peer_port, fid, size, &tmp_s, &session);
    // Allo scadere il future del pull viene abbandonato: le connessioni si chiudono.
    let outcome = match req.max_secs {
        Some(s) => tokio::time::timeout(std::time::Duration::from_secs(s), pull)
            .await
            .unwrap_or_else(|_| Err(PullAttemptError::Transient(format!("timeout dopo {s} s")))),
        None => pull.await,
    };
    res.secs = session.started_at.elapsed().as_secs_f64();
    res.bytes = session.entry.tracker.bytes_transferred.load(std::sync::atomic::Ordering::Relaxed);
    match outcome {
        Ok(()) => {
            res.bytes = size;
            session.complete_ok();
        }
        Err(PullAttemptError::Cancelled(m)) => {
            session.complete_cancelled(m);
            res.error = Some(m.into());
        }
        Err(PullAttemptError::Fatal(m) | PullAttemptError::Transient(m)) => {
            session.complete_failed(m.clone());
            res.error = Some(m);
        }
    }
    // Su Windows il writer del pull abbandonato può tenere aperto il file per un attimo.
    for _ in 0..20 {
        match tokio::fs::remove_file(&tmp).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await
            }
            _ => break,
        }
    }
    res.mbps = if res.secs > 0.0 { res.bytes as f64 / res.secs / 1e6 } else { 0.0 };
    res
}

async fn run_bench(req: &BenchRequest, res: &mut BenchResult) -> Result<(), String> {
    let mut sink = Sink::open(&req.sink).await?;
    let outcome = match req.mode.as_str() {
        "quic" => bench_quic(req, &mut sink, res).await,
        "http" => bench_http(req, &mut sink, res).await,
        other => Err(format!("mode sconosciuto: {other}")),
    };
    sink.close().await;
    outcome
}

async fn bench_quic(req: &BenchRequest, sink: &mut Sink, res: &mut BenchResult) -> Result<(), String> {
    let transport = crate::state::get_quic_transport().ok_or("QUIC transport non inizializzato")?;
    let ip: std::net::IpAddr = req.peer_ip.parse().map_err(|e| format!("peer_ip non valido: {e}"))?;
    let fingerprint = crate::peer_manager::get_peer_fingerprint(&req.peer_ip, req.peer_port)
        .ok_or("fingerprint del peer non noto")?;
    let quic_port = req.peer_port.checked_add(1).ok_or("peer_port non valido")?;
    let connect_start = Instant::now();
    let conn = transport
        .connect(SocketAddr::new(ip, quic_port), &fingerprint)
        .await
        .map_err(|e| format!("QUIC connect: {e:#}"))?;
    res.connect_ms = Some(connect_start.elapsed().as_secs_f64() * 1000.0);
    let (mut send, mut recv) = conn.open_bi().await.map_err(|e| format!("open_bi: {e}"))?;

    let file_id = match &req.file_id {
        Some(f) => f.clone(),
        None => format!(
            "bench:{}:{}:{}",
            req.size_mb.checked_mul(MIB).ok_or("size_mb troppo grande")?,
            req.rate_mbps,
            req.chunk_kb
        ),
    };
    let meta = serde_json::json!({ "file_id": file_id, "token": token() });
    quic::write_header(&mut send, quic::OP_DOWNLOAD_REQ, &meta)
        .await
        .map_err(|e| format!("write header: {e:#}"))?;
    let _ = send.finish();

    let resp = quic::read_response(&mut recv)
        .await
        .map_err(|e| format!("read resp: {e:#}"))?;
    if let Some(err) = resp.get("error") {
        return Err(format!("peer: {err}"));
    }

    loop {
        let chunk = recv
            .read_chunk(CHUNK, true)
            .await
            .map_err(|e| format!("read: {:#}", anyhow::Error::from(e)))?;
        match chunk {
            Some(chunk) => {
                sink.write(&chunk.bytes).await?;
                res.bytes += chunk.bytes.len() as u64;
            }
            None => break,
        }
    }

    let s = conn.stats();
    res.rtt_ms = Some(s.path.rtt.as_secs_f64() * 1000.0);
    res.cwnd_kb = Some(s.path.cwnd / 1024);
    res.lost_packets = Some(s.path.lost_packets);
    res.congestion_events = Some(s.path.congestion_events);
    res.mtu = Some(s.path.current_mtu);
    conn.close(0u32.into(), b"bench done");
    Ok(())
}

async fn bench_http(req: &BenchRequest, sink: &mut Sink, res: &mut BenchResult) -> Result<(), String> {
    let ip: std::net::IpAddr = req.peer_ip.parse().map_err(|e| format!("peer_ip non valido: {e}"))?;
    let size = req.size_mb.checked_mul(MIB).ok_or("size_mb troppo grande")?;
    let addr = SocketAddr::new(ip, req.peer_port);
    let url = format!("http://{addr}/api/dev/blob?size={size}&rate={}", req.rate_mbps);
    let mut resp = reqwest::Client::new()
        .get(url.as_str())
        .header("x-dev-token", token().unwrap_or_default())
        .send()
        .await
        .map_err(|e| format!("GET {url}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    while let Some(chunk) = resp.chunk().await.map_err(|e| format!("read body: {e}"))? {
        sink.write(&chunk).await?;
        res.bytes += chunk.len() as u64;
    }
    Ok(())
}

/// Destinazione dei dati letti: scartati, oppure un file temporaneo da cancellare.
enum Sink {
    Null,
    Disk { file: tokio::io::BufWriter<tokio::fs::File>, path: PathBuf },
}

impl Sink {
    async fn open(kind: &str) -> Result<Sink, String> {
        match kind {
            "null" => Ok(Sink::Null),
            "disk" => {
                let path = std::env::temp_dir()
                    .join(format!("droplink-bench-{}.bin", uuid::Uuid::new_v4()));
                let file = tokio::fs::File::create(&path)
                    .await
                    .map_err(|e| format!("sink disk: {e}"))?;
                // Come il pull reale: buffer grande, niente spawn_blocking per pacchetto.
                let cap = crate::tuning::get().pull_writer_buf_kb * 1024;
                let file = tokio::io::BufWriter::with_capacity(cap, file);
                Ok(Sink::Disk { file, path })
            }
            other => Err(format!("sink sconosciuto: {other}")),
        }
    }

    async fn write(&mut self, data: &[u8]) -> Result<(), String> {
        if let Sink::Disk { file, .. } = self {
            file.write_all(data)
                .await
                .map_err(|e| format!("sink disk: {e}"))?;
        }
        Ok(())
    }

    async fn close(self) {
        if let Sink::Disk { mut file, path } = self {
            let _ = file.flush().await;
            drop(file);
            let _ = tokio::fs::remove_file(path).await;
        }
    }
}

/// Lato mittente del bench QUIC: risponde a un OP_DOWNLOAD_REQ con
/// file_id "bench:<byte>" inviando dati generati in memoria.
pub async fn serve_quic_bench(mut send: SendStream, file_id: &str) -> anyhow::Result<()> {
    let (size, rate) = parse_bench_size(file_id)
        .ok_or_else(|| anyhow::anyhow!("file_id bench non valido: {file_id}"))?;
    let chunk_len = parse_bench_chunk(file_id)
        .ok_or_else(|| anyhow::anyhow!("chunk bench non valido: {file_id}"))?;
    let start = Instant::now();
    // Stesso framing di write_response: len u32 BE + JSON, poi i dati, poi finish.
    let meta = serde_json::to_vec(&serde_json::json!({ "content_length": size }))?;
    send.write_all(&(meta.len() as u32).to_be_bytes()).await?;
    send.write_all(&meta).await?;
    let chunk = random_chunk(chunk_len);
    let mut left = size;
    while left > 0 {
        pace(start, size - left, rate).await;
        let n = left.min(chunk_len as u64) as usize;
        send.write_all(&chunk[..n]).await?;
        left -= n as u64;
    }
    send.finish()?;
    Ok(())
}

/// "bench:<byte>" → byte. Altri formati → None.
/// "bench:<byte>[:<MB/s>]" → (byte, limite MB/s, 0 se assente).
fn parse_bench_size(file_id: &str) -> Option<(u64, f64)> {
    let mut it = file_id.strip_prefix("bench:")?.split(':');
    let size = it.next()?.parse().ok()?;
    let rate = it.next().map_or(Some(0.0), |r| r.parse().ok())?;
    Some((size, rate))
}

/// "bench:<byte>:<MB/s>:<kb>" → dimensione in byte di ogni write. Senza il terzo campo vale CHUNK.
fn parse_bench_chunk(file_id: &str) -> Option<usize> {
    let mut it = file_id.strip_prefix("bench:")?.split(':');
    it.nth(2).map_or(Some(CHUNK), |kb| {
        let kb: usize = kb.parse().ok()?;
        if kb == 0 {
            return None;
        }
        kb.checked_mul(1024)
    })
}


// ─── Sonde per i test reali (/api/dev/probe, /api/dev/fault, /api/dev/conns) ───

/// Contatori e tempi esposti da GET /api/dev/probe.
#[derive(Default)]
struct Probe {
    events: BTreeMap<String, u64>,
    mdns_restarts: u64,
    stop_count: u64,
    stop_last_ms: f64,
    stop_max_ms: f64,
}

static PROBE: std::sync::Mutex<Probe> = std::sync::Mutex::new(Probe {
    events: BTreeMap::new(),
    mdns_restarts: 0,
    stop_count: 0,
    stop_last_ms: 0.0,
    stop_max_ms: 0.0,
});

/// Ritardo in ms iniettato in `/api/ping`, impostato da PUT /api/dev/fault.
static FAULT_MS: std::sync::Mutex<u64> = std::sync::Mutex::new(0);

/// Conta un evento emesso verso la UI, per tipo (`DropLinkEvent` serializzato: campo "type").
pub fn note_event(event: &crate::event_bus::DropLinkEvent) {
    let Ok(value) = serde_json::to_value(event) else { return };
    if let Some(tipo) = value.get("type").and_then(|t| t.as_str()) {
        count_event(tipo);
    }
}

fn count_event(tipo: &str) {
    *PROBE.lock().unwrap_or_else(|e| e.into_inner()).events.entry(tipo.to_owned()).or_default() += 1;
}

/// Conta un riavvio di mDNS da `service_lifecycle`.
pub fn note_mdns_restart() {
    PROBE.lock().unwrap_or_else(|e| e.into_inner()).mdns_restarts += 1;
}

/// Registra la durata di una `stop_discovery`, in ms.
fn record_stop(ms: f64) {
    let mut p = PROBE.lock().unwrap_or_else(|e| e.into_inner());
    p.stop_count += 1;
    p.stop_last_ms = ms;
    p.stop_max_ms = p.stop_max_ms.max(ms);
}

/// Azzera contatori e tempi (non il ritardo di fault).
fn reset_counters() {
    *PROBE.lock().unwrap_or_else(|e| e.into_inner()) = Probe::default();
}

/// Ritardo iniettato in `/api/ping` (0 = nessuno), impostato da PUT /api/dev/fault.
pub async fn fault_delay() {
    let ms = *FAULT_MS.lock().unwrap_or_else(|e| e.into_inner());
    if ms > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
    }
}

/// Misura la durata di `stop_discovery`: registra al drop.
pub struct StopDiscoveryTimer(Instant);

impl StopDiscoveryTimer {
    pub fn start() -> Self { Self(Instant::now()) }
}

impl Drop for StopDiscoveryTimer {
    fn drop(&mut self) {
        record_stop(self.0.elapsed().as_secs_f64() * 1000.0);
    }
}

#[derive(Deserialize)]
pub struct FaultRequest {
    pub ping_delay_ms: u64,
}

/// GET /api/dev/probe: contatori, tempi e connessioni QUIC viste dalla sonda.
/// Secondi di CPU (utente + sistema) del processo: la differenza tra due letture, divisa
/// per i GB trasferiti, è l'indice di consumo di un trasferimento.
fn cpu_secs() -> Option<f64> {
    #[cfg(unix)]
    {
        let mut u: libc::rusage = unsafe { std::mem::zeroed() };
        let t = |v: libc::timeval| v.tv_sec as f64 + v.tv_usec as f64 / 1e6;
        (unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) } == 0).then(|| t(u.ru_utime) + t(u.ru_stime))
    }
    #[cfg(not(unix))]
    None
}

async fn get_probe(State(state): State<SharedState>) -> Json<serde_json::Value> {
    let mdns_instance_id = state.read().await.discovery.as_ref().map(|d| d.instance_id().to_string());
    let (events, mdns_restarts, stop) = {
        let p = PROBE.lock().unwrap_or_else(|e| e.into_inner());
        (
            serde_json::json!(p.events),
            p.mdns_restarts,
            serde_json::json!({ "count": p.stop_count, "last": p.stop_last_ms, "max": p.stop_max_ms }),
        )
    };
    let accepted: Vec<serde_json::Value> = ACCEPTED
        .lock()
        .unwrap()
        .iter()
        .map(|(c, at)| conn_entry(c, Some(at.elapsed().as_secs_f64())))
        .collect();
    let cached: Vec<serde_json::Value> = match crate::state::get_quic_transport() {
        Some(t) => t
            .cached_connections()
            .await
            .into_iter()
            .map(|(addr, c)| {
                let mut v = conn_entry(&c, None);
                v["addr"] = serde_json::json!(addr);
                v
            })
            .collect(),
        None => vec![],
    };
    Json(serde_json::json!({
        "events": events,
        "mdns_restarts": mdns_restarts,
        "stop_discovery_ms": stop,
        "ping_delay_ms": *FAULT_MS.lock().unwrap_or_else(|e| e.into_inner()),
        "mdns_instance_id": mdns_instance_id,
        "accepted": accepted,
        "cached": cached,
        "cpu_s": cpu_secs(),
    }))
}

/// DELETE /api/dev/probe: azzera contatori e tempi.
async fn reset_probe() -> StatusCode {
    reset_counters();
    StatusCode::NO_CONTENT
}

/// PUT /api/dev/fault: ritardo in ms per ogni `/api/ping`.
async fn put_fault(Json(req): Json<FaultRequest>) -> Json<serde_json::Value> {
    *FAULT_MS.lock().unwrap_or_else(|e| e.into_inner()) = req.ping_delay_ms;
    Json(serde_json::json!({ "ping_delay_ms": req.ping_delay_ms }))
}

/// DELETE /api/dev/conns: chiude le connessioni in cache e quelle accettate.
async fn close_conns() -> Json<serde_json::Value> {
    let cached = match crate::state::get_quic_transport() {
        Some(t) => t.close_cached().await,
        None => 0,
    };
    let accepted = std::mem::take(&mut *ACCEPTED.lock().unwrap_or_else(|e| e.into_inner()));
    for (c, _) in &accepted {
        c.close(0u32.into(), b"dev");
    }
    Json(serde_json::json!({ "cached": cached, "accepted": accepted.len() }))
}

#[derive(Deserialize)]
struct ReceivingRequest {
    enabled: bool,
    /// Default: `dev-recv` nella cartella dati.
    save_path: Option<std::path::PathBuf>,
}

/// PUT /api/dev/receiving: attiva o spegne la ricezione HTTP senza passare dalla UI.
async fn put_receiving(Json(req): Json<ReceivingRequest>) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let path = req.save_path
        .or_else(|| tuning::data_dir().map(|d| d.join("dev-recv")))
        .ok_or((StatusCode::INTERNAL_SERVER_ERROR, "cartella dati sconosciuta".into()))?;
    let p = path.clone();
    tokio::task::spawn_blocking(move || {
        if !req.enabled {
            return crate::api::disable_receiving();
        }
        let _ = std::fs::create_dir_all(&p);
        crate::api::enable_receiving(&p)
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| (StatusCode::BAD_REQUEST, format!("{e:?}")))?;
    Ok(Json(serde_json::json!({ "enabled": req.enabled, "save_path": path })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn merge_patch_unisce_chiavi_valide() {
        let base = Tuning::default();
        let patch = json!({ "quic_udp_buffer_mb": 16, "http_tcp_nodelay": false });
        let t = merge_patch(&base, &patch).unwrap();
        assert_eq!(t.quic_udp_buffer_mb, 16);
        assert!(!t.http_tcp_nodelay);
        assert_eq!(t.pull_channel_depth, base.pull_channel_depth);
    }

    #[test]
    fn merge_patch_rifiuta_chiave_sconosciuta() {
        let err = merge_patch(&Tuning::default(), &json!({ "non_esiste": 1 })).unwrap_err();
        assert!(err.contains("non_esiste"));
    }

    #[test]
    fn merge_patch_rifiuta_tipo_errato() {
        assert!(merge_patch(&Tuning::default(), &json!({ "pull_channel_depth": "x" })).is_err());
    }

    #[test]
    fn merge_patch_null_torna_al_default_della_chiave() {
        let mut current = Tuning::default();
        current.quic_udp_buffer_mb = 16;
        current.pull_channel_depth = 99;
        let t = merge_patch(&current, &json!({ "quic_udp_buffer_mb": null })).unwrap();
        assert_eq!(t.quic_udp_buffer_mb, Tuning::default().quic_udp_buffer_mb);
        assert_eq!(t.pull_channel_depth, 99);
    }

    #[test]
    fn parse_bench_size_legge_byte() {
        assert_eq!(parse_bench_size("bench:123"), Some((123, 0.0)));
        assert_eq!(parse_bench_size("bench:123:2.5"), Some((123, 2.5)));
        assert_eq!(parse_bench_size("bench:abc"), None);
        assert_eq!(parse_bench_size("altro:123"), None);
    }

    #[test]
    fn parse_bench_tre_campi() {
        assert_eq!(parse_bench_size("bench:123:2.5:64"), Some((123, 2.5)));
        assert_eq!(parse_bench_chunk("bench:123:2.5:64"), Some(64 * 1024));
        assert_eq!(parse_bench_chunk("bench:123:2.5"), Some(CHUNK));
        assert_eq!(parse_bench_chunk("bench:123:2.5:0"), None);
        assert_eq!(parse_bench_chunk("bench:123:2.5:x"), None);
    }

    #[test]
    fn sonde_reset_e_max_di_stop_discovery() {
        reset_counters();
        count_event("peer_added");
        count_event("peer_added");
        note_mdns_restart();
        record_stop(30.0);
        record_stop(10.0);
        {
            let p = PROBE.lock().unwrap_or_else(|e| e.into_inner());
            // Altri test emettono eventi in parallelo sugli stessi contatori globali:
            // qui solo limiti inferiori.
            assert!(p.events["peer_added"] >= 2);
            assert!(p.mdns_restarts >= 1);
            assert!(p.stop_max_ms >= 30.0);
        }
        {
            let _t = StopDiscoveryTimer::start();
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        let p = PROBE.lock().unwrap_or_else(|e| e.into_inner());
        assert!(p.stop_max_ms >= 15.0);
    }
}
