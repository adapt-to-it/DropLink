//! Condivisione remota: endpoint iroh, pubblicazione sul relay (`signaling`) e download
//! dei file sullo stream per offset (`droplink_proto::stream`, §8).

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use droplink_proto::stream::{self, Header, Request, Status};
use droplink_proto::{limits, ClientMsg, ErrorCode, FileInfo, RelayMsg};
use futures_util::{SinkExt, StreamExt};
use iroh::dns::{DnsResolver, FallbackMode};
use iroh::endpoint::{presets, Connection, RelayMode};
use iroh::protocol::{AcceptError, ProtocolHandler, Router};
use iroh::{Endpoint, EndpointAddr, RelayConfig, RelayMap, RelayUrl, SecretKey, TransportAddr};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tracing::{info, warn};

use crate::signaling::{self, RelayError, Ws};
use crate::state::SharedState;
use crate::transfer::{self, TransferDirection, TransferNetwork, TransferState};

/// `register` da mandare sul link e chi ne aspetta l'esito: true con `registered`.
type Outgoing = (ClientMsg, oneshot::Sender<bool>);

/// Un file condiviso in remoto: un file su disco o un archivio virtuale.
#[derive(Clone)]
pub struct ServedFile {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub vzip: Option<Arc<crate::vzip::VirtualZip>>,
}

/// File serviti, per id. Il handler del protocollo e `start_sharing` condividono la mappa.
pub type ServedFiles = Arc<Mutex<HashMap<String, ServedFile>>>;

/// Result of a remote file download, including transport type.
/// Errori di `download_file` dopo i quali non si riprova.
/// Download chiuso dallo sweeper `stale`: niente secondo tentativo, l'esito è già fallito.
pub const DOWNLOAD_STALE: &str = "download stale";
pub const DOWNLOAD_CANCELLED: &str = "Download cancelled";
pub const SHARE_INVALIDATED: &str = "Share invalidated by sender";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadResult {
    pub bytes: u64,
    /// Percorso finale del file (il nome può cambiare per le collisioni).
    pub path: std::path::PathBuf,
    pub transport: String,
    pub predicted_transport: String,
}

/// Un file da scaricare: lo share risolto e il file. `download_remote` lo legge in JSON.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Ticket {
    /// Relay che ha risolto lo share (`schema://host[:porta]`).
    pub relay: String,
    pub share_id: String,
    pub node_id: String,
    pub addresses: Vec<String>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(flatten)]
    pub file: FileInfo,
}

/// Serve i file condivisi sul canale 4 (§8): una richiesta per stream.
#[derive(Clone)]
pub struct RemoteStreamHandler {
    endpoint: Endpoint,
    served: ServedFiles,
    is_serving: Arc<AtomicBool>,
    transfer_count: Arc<AtomicU64>,
    download_count: Arc<AtomicU64>,
    last_download_at: Arc<Mutex<Option<std::time::Instant>>>,
}

// `ProtocolHandler` richiede Debug; `ServedFile` non lo implementa, quindi si stampa solo il conteggio.
impl std::fmt::Debug for RemoteStreamHandler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let files = self.served.lock().map(|s| s.len()).unwrap_or(0);
        f.debug_struct("RemoteStreamHandler").field("files", &files).finish()
    }
}

impl ProtocolHandler for RemoteStreamHandler {
    async fn accept(&self, conn: Connection) -> Result<(), AcceptError> {
        while let Ok((mut send, mut recv)) = conn.accept_bi().await {
            let handler = self.clone();
            let conn = conn.clone();
            tokio::spawn(async move {
                if let Err(e) = handler.serve_stream(&conn, &mut send, &mut recv).await {
                    warn!("[Remote] Stream request failed: {}", e);
                }
            });
        }
        Ok(())
    }
}

/// Quanto chi invia aspetta la ripresa di uno stream caduto: copre i 5 tentativi
/// di chi riceve con il connect che scade (circa 30 s l'uno), come nel giro 6.
const REMOTE_RESUME_GRACE: std::time::Duration = std::time::Duration::from_secs(180);

impl RemoteStreamHandler {
    async fn serve_stream(
        &self,
        conn: &Connection,
        send: &mut iroh::endpoint::SendStream,
        recv: &mut iroh::endpoint::RecvStream,
    ) -> Result<()> {
        let peer = conn.remote_id();
        let req = Request::decode(&recv.read_to_end(stream::MAX_REQUEST_LEN).await?).context("richiesta non valida")?;
        let id = &req.id;
        let file = self.served.lock().unwrap_or_else(|e| e.into_inner()).get(id).cloned();
        // offset == size è una richiesta vuota valida: chiude un parziale già completo.
        let size = file.as_ref().map_or(0, |f| f.size);
        let range = file.ok_or(Status::NotShared).and_then(|f| Ok((req.range(size)?, f)));
        let status = range.as_ref().err().copied().unwrap_or(Status::Ok);
        send.write_all(&Header { status, size }.encode()).await?;
        let Ok(((offset, end), file)) = range else {
            send.finish()?;
            return Ok(());
        };
        let len = end - offset;

        // Il network si rileva prima di registrare il transfer, come nel vecchio provider.
        let network = network_from_transport(&detect_actual_transport(&self.endpoint, peer).await);
        let tid = format!("remote-send-{}", uuid::Uuid::new_v4());
        let peer_key = peer.to_string();
        let resume = transfer::resume_arrived(id, &peer_key);
        let entry = transfer::register(
            tid.clone(),
            file.name.clone(),
            TransferDirection::Sending,
            network,
            end,
            None,
            None,
        );
        drop(resume);
        // Una ripresa parte dai byte già consegnati: il riepilogo conta tutto il file, come il pull LAN.
        entry.tracker.resume_at(offset);
        self.transfer_count.fetch_add(1, Ordering::Relaxed);
        self.is_serving.store(true, Ordering::Relaxed);
        info!("[Remote] Stream transfer started: {} ({} bytes, network={:?})", file.name, len, network);

        let copied = {
            let copy = crate::quic::stream_file_to_quic(
                send,
                &file.path,
                file.vzip.as_ref(),
                offset,
                len,
                &entry,
                std::time::Instant::now(),
            );
            tokio::pin!(copy);
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(1));
            let mut sent_ticks = 0u32;
            let mut last_progress_event = std::time::Instant::now();
            loop {
                tokio::select! {
                    r = &mut copy => break r,
                    _ = tick.tick() => {
                        if sent_ticks % 2 == 0 { log_paths("send", conn); }
                        sent_ticks += 1;
                        let detected = network_from_transport(
                            &detect_actual_transport(&self.endpoint, peer).await,
                        );
                        store_detected_network(&entry, detected);
                        let sent = entry.tracker.bytes_transferred.load(Ordering::Relaxed);
                        last_progress_event = emit_progress_if_due(last_progress_event, &tid, sent, &entry);
                    }
                }
            }
        };

        let prev = self.transfer_count.fetch_sub(1, Ordering::Relaxed);
        if prev <= 1 {
            self.is_serving.store(false, Ordering::Relaxed);
        }
        match copied {
            Ok(n) if n == len => {
                transfer::complete(&tid, TransferState::Completed, None);
                if end == size {
                    self.download_count.fetch_add(1, Ordering::Relaxed);
                    if let Ok(mut g) = self.last_download_at.lock() {
                        *g = Some(std::time::Instant::now());
                    }
                }
            }
            // Il ricevente ha annullato (STOP_SENDING o reset): non è una connessione persa.
            Err(crate::quic::TransferError::CancelledByRemote) => {
                transfer::complete(&tid, TransferState::Cancelled, Some(transfer::CANCEL_BY_RECEIVER_MSG.into()))
            }
            _ => {
                // Come il pull LAN: chi riceve ritenta, e l'esito di chi invia è quello della ripresa.
                let served = self.served.lock().unwrap_or_else(|e| e.into_inner()).contains_key(id);
                if served && !entry.tracker.cancelled.load(Ordering::Relaxed) {
                    transfer::hold_for_resume(id, &peer_key, REMOTE_RESUME_GRACE);
                }
                transfer::complete(&tid, TransferState::Failed, Some(transfer::CONNECTION_LOST_MSG.into()))
            }
        }
        send.finish()?;
        Ok(())
    }
}

/// Status of the remote sharing client.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum RemoteStatus {
    Disconnected,
    Connected {
        node_id: String,
        relay_url: String,
    },
    Sharing {
        node_id: String,
        relay_url: String,
        files: Vec<FileInfo>,
    },
    Error {
        message: String,
    },
}

/// Stato del link con il relay. Ortogonale a `RemoteStatus`, che descrive la condivisione.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteConnectionState {
    /// Link attivo, o nessuno share ancora pubblicato.
    Active,
    /// Link caduto, tentativi in corso.
    Reconnecting,
    /// Tentativi esauriti: serve un'azione dell'utente.
    Lost,
    /// `stop_sharing()`. Stato terminale.
    Closed,
}

/// Cambia stato, tranne dopo `Closed`: in quel caso ritorna false.
fn advance(conn_state: &Mutex<RemoteConnectionState>, next: RemoteConnectionState) -> bool {
    let mut current = conn_state.lock().unwrap_or_else(|e| e.into_inner());
    if *current == RemoteConnectionState::Closed {
        return false;
    }
    *current = next;
    true
}

/// Tiene viva la connessione che porta lo share e manda i `register` di aggiornamento.
/// Se il client chiude il canale manda `unregister`; se cade la connessione avvia il recupero.
fn spawn_link(
    mut ws: Ws,
    share_id: String,
    mut out: mpsc::Receiver<Outgoing>,
    conn_state: Arc<Mutex<RemoteConnectionState>>,
    state: SharedState,
) {
    tokio::spawn(async move {
        let mut ping = tokio::time::interval(Duration::from_secs(limits::PING_INTERVAL));
        ping.tick().await;
        // Il relay risponde a ogni `register`, nell'ordine.
        let mut waiting: VecDeque<oneshot::Sender<bool>> = VecDeque::new();
        loop {
            tokio::select! {
                msg = ws.next() => match msg {
                    Some(Ok(WsMessage::Text(text))) => {
                        let reply = serde_json::from_str(&text);
                        let ok = matches!(&reply, Ok(RelayMsg::Registered { .. }));
                        if !ok { warn!("[Remote] relay: {}", text); }
                        if let Some(tx) = waiting.pop_front() { let _ = tx.send(ok); }
                        // Share scaduto e ricreato con un altro codice: lo annuncia il recupero.
                        if matches!(reply, Ok(RelayMsg::Registered { share_id: id, .. }) if id != share_id) { break; }
                    }
                    Some(Ok(WsMessage::Close(_))) | Some(Err(_)) | None => break,
                    Some(Ok(_)) => {}
                },
                next = out.recv() => match next {
                    Some((msg, tx)) => {
                        waiting.push_back(tx);
                        if signaling::send(&mut ws, &msg).await.is_err() { break; }
                    }
                    None => {
                        let _ = signaling::send(&mut ws, &ClientMsg::Unregister).await;
                        let _ = ws.close(None).await;
                        info!("[Remote] Share {} closed", share_id);
                        return;
                    }
                },
                _ = ping.tick() => if ws.send(WsMessage::Ping(vec![])).await.is_err() { break },
            }
        }
        info!("[Remote] Link with the relay lost: share_id={}", share_id);
        if advance(&conn_state, RemoteConnectionState::Reconnecting) {
            crate::api::link_changed(crate::api::LinkEvent::Dropped);
            start_recovery(state, conn_state, &limits::RECONNECT_DELAYS);
        }
    });
}

/// Un tentativo di recupero: nuova connessione e `register` con il codice che lo share aveva.
/// Ritorna codice, link e se il codice è cambiato.
async fn try_reconnect_once(state: &SharedState) -> Option<(String, String, bool)> {
    // REM-05: il client esce dallo stato durante il tentativo. Tenerlo sotto write lock
    // bloccherebbe ogni FFI che passa da get_state.
    let mut client = {
        let mut s = state.write().await;
        let client = s.remote.take()?;
        s.remote_recovering = true;
        client
    };
    let old_share_id = client.share_id.clone();
    let result = client.register(state.clone()).await;

    let mut s = state.write().await;
    s.remote_recovering = false;
    // Fermato o sostituito mentre era fuori dallo stato: si chiude invece di rientrare.
    if std::mem::take(&mut s.remote_stop_requested) || s.remote.is_some() {
        drop(s);
        let _ = client.stop_sharing().await;
        info!("[Remote] Client stopped or replaced during recovery");
        return None;
    }
    // La password cambiata durante il tentativo non è arrivata al client.
    if client.password != s.share_password {
        if let Some(ack) = client.publish_password(s.share_password.clone()).await {
            crate::api::close_unless_protected(ack);
        }
    }
    s.remote = Some(client);
    match result {
        Ok((code, url)) => {
            let renewed = old_share_id.is_some_and(|old| old != code);
            Some((code, url, renewed))
        }
        Err(e) => {
            warn!("[Remote] Recovery attempt failed: {:?}", e);
            None
        }
    }
}

/// Recupero dello share (§5.6): un tentativo dopo ogni attesa di `delays`, in secondi.
pub fn start_recovery(
    state: SharedState,
    conn_state: Arc<Mutex<RemoteConnectionState>>,
    delays: &'static [u64],
) {
    use crate::api::{link_changed, LinkEvent};
    if !advance(&conn_state, RemoteConnectionState::Reconnecting) {
        return;
    }
    tokio::spawn(async move {
        let max = delays.len() as u8;
        for (attempt, delay) in (1..).zip(delays) {
            link_changed(LinkEvent::Retrying { attempt, max });
            tokio::time::sleep(Duration::from_secs(*delay)).await;
            if !advance(&conn_state, RemoteConnectionState::Reconnecting) {
                return;
            }
            if let Some((code, url, renewed)) = try_reconnect_once(&state).await {
                info!("[Remote] Recovered on attempt {}: share_id={}", attempt, code);
                link_changed(LinkEvent::Restored { code, url, renewed });
                return;
            }
        }
        if advance(&conn_state, RemoteConnectionState::Lost) {
            link_changed(LinkEvent::Lost);
        }
    });
}

/// Client remoto: endpoint iroh, file serviti e link con il relay.
pub struct RemoteClient {
    pub endpoint: Endpoint,
    /// Relay configurato (`schema://host[:porta]`).
    relay: String,
    /// File del token di questo relay (`relay_token_path`).
    token_file: PathBuf,
    status: RemoteStatus,
    /// File serviti, per id (condivisi con il handler del protocollo).
    served: ServedFiles,
    router: Option<Router>,
    /// Connessione ammessa da `new`, finché qualcuno non la usa.
    ws: Option<(Ws, Instant)>,
    /// Canale verso la task del link. Chiuderlo chiude lo share (`unregister`).
    link: Option<mpsc::Sender<Outgoing>>,
    /// Stato completo dello share, come lo descrive `register`.
    share_id: Option<String>,
    files: Vec<FileInfo>,
    password: Option<String>,
    download_count: Arc<AtomicU64>,
    last_download_at: Arc<Mutex<Option<Instant>>>,
    /// True when actively serving blob data to a downloader (set by provider events).
    is_serving_blob: Arc<AtomicBool>,
    /// Count of currently active blob transfers.
    active_transfer_count: Arc<AtomicU64>,
    connection_state: Arc<Mutex<RemoteConnectionState>>,
}

/// Load or generate a persistent SecretKey.
pub fn load_or_generate_secret_key(path: &std::path::Path) -> Result<SecretKey> {
    if path.exists() {
        // Un file creato da versioni precedenti può avere permessi larghi.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        let bytes = std::fs::read(path).context("Failed to read secret key file")?;
        match <[u8; 32]>::try_from(bytes.as_slice()) {
            Ok(arr) => return Ok(SecretKey::from_bytes(&arr)),
            Err(_) => warn!("[Remote] Secret key file has wrong size ({}), regenerating", bytes.len()),
        }
    }

    let key = SecretKey::generate();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create dir: {}", parent.display()))?;
    }
    // Chiave privata dell'endpoint: il file nasce leggibile solo dall'utente.
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, &key.to_bytes()))
        .with_context(|| format!("Failed to write secret key to {}", path.display()))?;
    info!("[Remote] Generated and saved new SecretKey to {}", path.display());
    Ok(key)
}

/// Base dir for persistent data. Respects DROPLINK_DATA_DIR env var (for sandboxed XPC),
/// falls back to platform-appropriate home directory.
pub(crate) fn droplink_data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("DROPLINK_DATA_DIR") {
        PathBuf::from(dir)
    } else {
        // Windows: LOCALAPPDATA\droplink, Unix: $HOME/.droplink
        #[cfg(target_os = "windows")]
        {
            let base = std::env::var("LOCALAPPDATA")
                .unwrap_or_else(|_| std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\Users\\Default".to_string()));
            PathBuf::from(base).join("droplink")
        }
        #[cfg(not(target_os = "windows"))]
        {
            let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
            PathBuf::from(home).join(".droplink")
        }
    }
}

/// Get the default secret key path for the client
pub(crate) fn default_secret_key_path() -> PathBuf {
    droplink_data_dir().join("secret_key")
}

/// File in `dir` del token di `welcome` (§5.1), uno per relay. L'host arriva anche da un link: nel nome
/// entrano solo lettere, cifre, `.` e `-`.
pub(crate) fn relay_token_path(dir: &std::path::Path, relay: &str) -> PathBuf {
    let host = droplink_proto::relay_host(relay).unwrap_or_default();
    let name = host.replace(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-'), "_");
    dir.join(format!("relay_token_{name}"))
}

/// URL del DERP di un relay: lo stesso host, e la porta 3340 per un relay di prova
/// `http://host` sulla porta 80 (dietro HTTPS lo serve il reverse proxy).
fn derp_url(relay: &str) -> String {
    match droplink_proto::relay_host(relay) {
        Some(host) if relay.starts_with("http://") && !host.contains(':') => format!("http://{host}:3340"),
        _ => relay.to_string(),
    }
}

impl RemoteClient {
    /// Si fa ammettere dal relay e solo dopo crea l'endpoint iroh: il DERP accetta solo chi
    /// presenta il token di `welcome` (§6). L'errore è un codice per le app.
    pub async fn new(relay: &str, key: SecretKey, token_file: PathBuf) -> Result<Self, &'static str> {
        let (ws, derp_token) = signaling::admit(relay, &key, &token_file).await.map_err(|e| {
            warn!("[Remote] Admission failed on {}: {:?}", relay, e);
            e.code()
        })?;
        let derp: RelayUrl = derp_url(relay).parse().map_err(|_| "connection")?;
        // `RelayConfig::from(RelayUrl)` accende anche la QUIC address discovery (porta 7842).
        let endpoint = Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Custom(RelayMap::from(RelayConfig::from(derp).with_auth_token(derp_token))))
            // DNS pubblici (Cloudflare, Google) solo se manca la configurazione di sistema: è il caso di Android.
            .dns_resolver(
                DnsResolver::builder().with_system_defaults().with_fallback_mode(FallbackMode::IfSystemEmpty).build(),
            )
            .secret_key(key)
            .bind()
            .await
            .map_err(|e| {
                warn!("[Remote] Failed to bind iroh endpoint: {}", e);
                "network"
            })?;
        info!("[Remote] Endpoint created: relay={}, NodeID={}", relay, endpoint.id());

        Ok(Self {
            status: RemoteStatus::Connected { node_id: endpoint.id().to_string(), relay_url: relay.to_string() },
            endpoint,
            relay: relay.to_string(),
            token_file,
            served: Arc::default(),
            router: None,
            ws: Some((ws, Instant::now())),
            link: None,
            share_id: None,
            files: Vec::new(),
            password: None,
            download_count: Arc::default(),
            last_download_at: Arc::default(),
            is_serving_blob: Arc::default(),
            active_transfer_count: Arc::default(),
            connection_state: Arc::new(Mutex::new(RemoteConnectionState::Active)),
        })
    }

    /// Handle dello stato del link, per il recupero in background.
    pub(crate) fn connection_state(&self) -> &Arc<Mutex<RemoteConnectionState>> {
        &self.connection_state
    }

    /// Get the iroh EndpointId (public key) as a string.
    pub fn node_id(&self) -> String {
        self.endpoint.id().to_string()
    }

    /// Relay configurato.
    pub fn relay(&self) -> &str {
        &self.relay
    }

    /// La connessione ammessa da `new`, se è di `relay` ed è ancora fresca: più tardi il
    /// relay può averla già chiusa per inattività.
    pub fn take_ws(&mut self, relay: &str) -> Option<Ws> {
        let (ws, at) = self.ws.take()?;
        (self.relay == relay && at.elapsed().as_secs() < limits::PING_INTERVAL).then_some(ws)
    }

    /// Get current status.
    pub fn status(&self) -> &RemoteStatus {
        &self.status
    }

    /// Serve i file condivisi sul canale 4 (§8). Ogni file riceve
    /// un nuovo id; la mappa `served` viene sostituita a ogni condivisione.
    /// Un archivio virtuale (`Some`) viene servito come zip virtuale, senza
    /// scriverlo su disco.
    pub fn start_sharing(
        &mut self,
        files: &[(PathBuf, String, u64, Option<Arc<crate::vzip::VirtualZip>>)],
        password: Option<String>,
    ) {
        let mut file_infos = Vec::with_capacity(files.len());
        {
            let mut served = self.served.lock().unwrap_or_else(|e| e.into_inner());
            served.clear();
            for (path, name, size, vzip) in files {
                let id = uuid::Uuid::new_v4().simple().to_string();
                served.insert(id.clone(), ServedFile {
                    path: path.clone(),
                    name: name.clone(),
                    size: *size,
                    vzip: vzip.clone(),
                });
                info!("[Remote] Shared file: {} ({} bytes, id={})", name, size, id);
                file_infos.push(FileInfo { id, name: name.clone(), size: *size });
            }
        }

        // Avvia il router una sola volta: la mappa `served` è condivisa con il handler
        if self.router.is_none() {
            let handler = RemoteStreamHandler {
                endpoint: self.endpoint.clone(),
                served: self.served.clone(),
                is_serving: self.is_serving_blob.clone(),
                transfer_count: self.active_transfer_count.clone(),
                download_count: self.download_count.clone(),
                last_download_at: self.last_download_at.clone(),
            };
            let router = Router::builder(self.endpoint.clone())
                .accept(stream::ALPN, handler)
                .spawn();
            self.router = Some(router);
            info!("[Remote] Stream router started with transfer tracking");
        }

        self.status = RemoteStatus::Sharing {
            node_id: self.node_id(),
            relay_url: self.relay.clone(),
            files: file_infos.clone(),
        };
        // Share nuovo: codice nuovo e conteggi da zero.
        self.share_id = None;
        self.files = file_infos;
        self.password = password;
        self.download_count.store(0, Ordering::Relaxed);
        *self.last_download_at.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Get the number of completed downloads reported by the relay.
    pub fn download_count(&self) -> u64 {
        self.download_count.load(Ordering::Relaxed)
    }

    /// Get seconds since last download, if any.
    pub fn last_download_secs_ago(&self) -> Option<u64> {
        self.last_download_at
            .lock()
            .ok()
            .and_then(|guard| guard.map(|t| t.elapsed().as_secs()))
    }

    /// Check if actively serving blob data to a downloader.
    pub fn is_serving_blob(&self) -> bool {
        self.is_serving_blob.load(Ordering::Relaxed)
    }

    /// Return the current status as a JSON value enriched with WS health,
    /// download stats, and upload activity metrics.
    pub fn enriched_status_json(&self) -> serde_json::Value {
        let mut val = serde_json::to_value(self.status())
            .unwrap_or_else(|_| serde_json::json!({"status": "unknown"}));
        if let serde_json::Value::Object(ref mut map) = val {
            map.insert("ws_connected".to_string(), serde_json::json!(self.link.as_ref().is_some_and(|l| !l.is_closed())));
            map.insert("download_count".to_string(), serde_json::json!(self.download_count()));
            if let Some(secs) = self.last_download_secs_ago() {
                map.insert("last_download_secs_ago".to_string(), serde_json::json!(secs));
            }
            map.insert("is_serving_blob".to_string(), serde_json::json!(self.is_serving_blob()));
            map.insert("active_transfer_count".to_string(), serde_json::json!(self.active_transfer_count.load(Ordering::Relaxed)));
        }
        val
    }

    /// Colleziona gli indirizzi diretti correnti dell'endpoint iroh (LAN IP +
    /// QAD-discovered) filtrati per la pubblicazione al relay (CGNAT/CLAT/
    /// non-routable esclusi — vedi `crate::network::addr_filter`).
    fn collect_direct_addresses(&self) -> Vec<String> {
        let raw_addrs: Vec<std::net::SocketAddr> =
            self.endpoint.addr().ip_addrs().copied().collect();
        let filtered_addrs = crate::network::addr_filter::filter_for_relay_publication(&raw_addrs);
        let direct_addresses: Vec<String> =
            filtered_addrs.iter().map(|a| a.to_string()).collect();
        info!(
            "[Remote] Direct addresses: {:?} (count={}, filtered={} of {})",
            direct_addresses,
            direct_addresses.len(),
            raw_addrs.len().saturating_sub(direct_addresses.len()),
            raw_addrs.len()
        );
        direct_addresses
    }

    /// Stato completo dello share (§5.2).
    fn register_msg(&self) -> ClientMsg {
        let mut addresses = self.collect_direct_addresses();
        addresses.truncate(limits::MAX_ADDRESSES);
        ClientMsg::Register {
            share_id: self.share_id.clone(),
            addresses,
            files: self.files.clone(),
            password: self.password.clone(),
        }
    }

    /// Rimanda `register` con lo stato corrente, per esempio al cambio di rete (REM-04).
    /// L'esito arriva sul canale; `None` se non c'è uno share pubblicato.
    pub async fn republish(&self) -> Option<oneshot::Receiver<bool>> {
        let link = self.link.as_ref()?;
        let (tx, rx) = oneshot::channel();
        if link.send((self.register_msg(), tx)).await.is_err() {
            warn!("[Remote] republish: link down");
        }
        Some(rx)
    }

    /// Porta al relay la password cambiata a condivisione attiva. Con una password
    /// ritorna la conferma da attendere.
    pub async fn publish_password(&mut self, password: Option<String>) -> Option<oneshot::Receiver<bool>> {
        self.password = password;
        self.republish().await.filter(|_| self.password.is_some())
    }

    /// Pubblica lo share su una connessione sua (§5.2): la prima volta senza codice, al
    /// recupero con quello che aveva. Ritorna codice e link completo (§4.2).
    pub async fn register(&mut self, state: SharedState) -> Result<(String, String), RelayError> {
        self.link = None;
        let relay = self.relay.clone();
        let mut ws = match self.take_ws(&relay) {
            Some(ws) => ws,
            None => signaling::admit(&relay, self.endpoint.secret_key(), &self.token_file).await?.0,
        };
        // A4/REM-04: subito dopo il bind l'indirizzo pubblico può mancare ancora.
        let endpoint = self.endpoint.clone();
        wait_for_public_addr(|| endpoint.addr().ip_addrs().copied().collect(), Duration::from_secs(2)).await;

        signaling::send(&mut ws, &self.register_msg()).await?;
        let RelayMsg::Registered { share_id, share_url } = signaling::recv(&mut ws).await? else {
            return Err(RelayError::Refused(ErrorCode::Unknown));
        };
        info!("[Remote] Registered at relay: share_id={}", share_id);

        self.share_id = Some(share_id.clone());
        advance(&self.connection_state, RemoteConnectionState::Active);
        let (tx, rx) = mpsc::channel(8);
        self.link = Some(tx);
        spawn_link(ws, share_id.clone(), rx, self.connection_state.clone(), state);
        Ok((share_id, droplink_proto::share_link(&share_url, &self.node_id())))
    }

    /// Stop sharing and shut down the router.
    pub async fn stop_sharing(&mut self) -> Result<()> {
        advance(&self.connection_state, RemoteConnectionState::Closed);
        self.link = None;
        self.ws = None;
        self.share_id = None;

        if let Some(router) = self.router.take() {
            router.shutdown().await?;
            info!("[Remote] Router shut down");
        }
        self.served.lock().unwrap_or_else(|e| e.into_inner()).clear();

        // Chiude esplicitamente l'endpoint iroh: invalida i path attivi e fa sì
        // che i consumer pendenti su `endpoint.connect()` falliscano subito con
        // ConnectionClosed invece di restare appesi al connect timeout (~minuti).
        // L'endpoint resta tecnicamente vivo (sarà droppato con RemoteClient) ma
        // chiamare close() esplicitamente forza l'invio dei CONNECTION_CLOSE QUIC.
        self.endpoint.close().await;
        info!("[Remote] iroh endpoint closed");

        self.status = RemoteStatus::Disconnected;
        Ok(())
    }

    /// Scarica il file di un ticket in `save_path`. Ogni tentativo chiede dal byte già su
    /// disco fino a fine file. Ogni 2 tentativi falliti ripete `resolve`: lo share chiuso
    /// ferma il download, quello vivo può avere indirizzi nuovi.
    pub async fn download_file(
        endpoint: &Endpoint,
        ticket: &Ticket,
        save_path: &std::path::Path,
        last_attempt: bool,
    ) -> Result<DownloadResult> {
        use tokio::io::{AsyncWriteExt, AsyncSeekExt};

        const MAX_RETRIES: u32 = 5;
        const READ_BUF_SIZE: usize = 1024 * 1024;
        // Reti di sicurezza sopra l'idle timeout di QUIC (30 s): con iroh sano scade prima lui
        // («timed out», «connection lost») e i tentativi durano come prima, quindi un taglio di
        // 150 o 300 s riprende ancora dal .part. Scattano solo se iroh si blocca (BUG-40).
        const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(40);
        const STALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);
        // Prima il diretto: lo stream parte via relay solo se entro questo tempo non c'è un percorso IP.
        const DIRECT_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

        let FileInfo { id: file_id, name: filename, size: file_size } = &ticket.file;
        let relay: RelayUrl = derp_url(&ticket.relay).parse()?;
        let node_id: iroh::EndpointId = ticket.node_id.parse().context("Invalid NodeID")?;
        let mut request = Request { id: file_id.clone(), offset: 0, end: stream::END_OPEN };
        // L'id entra nel nome del parziale: si accettano solo quelli che il mittente accetterebbe.
        if Request::decode(&request.encode()).is_none() {
            anyhow::bail!("Invalid file id");
        }

        let has_private_ip = ticket.addresses.iter().filter_map(|a| a.parse::<std::net::SocketAddr>().ok()).any(|a| match a.ip() {
            std::net::IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
            std::net::IpAddr::V6(v6) => v6.is_loopback(),
        });
        let predicted = if ticket.addresses.is_empty() {
            "relay"
        } else if has_private_ip {
            "p2p"
        } else {
            "relay-likely"
        };
        let addr_of = |addresses: &[String]| {
            let direct = addresses.iter().filter_map(|a| a.parse().ok()).map(TransportAddr::Ip);
            EndpointAddr::from_parts(node_id, direct.chain([TransportAddr::Relay(relay.clone())]))
        };
        let mut node_addr = addr_of(&ticket.addresses);
        info!(
            "[Remote] Connecting to {} for file {} (direct_addrs: {:?}, prediction={})",
            node_id, file_id, ticket.addresses, predicted
        );

        // Il nome arriva dal mittente tramite il relay: tieni solo il basename,
        // mai `..`, separatori o percorsi assoluti.
        let filename = &crate::server::sanitize_upload_filename(filename);
        // Il parziale porta l'id del file: un file omonimo già presente nella cartella
        // non viene né ripreso né sovrascritto. Il nome finale si sceglie a download finito.
        let file_path = save_path.join(format!("{}.droplink.part", file_id));
        let actual_filename = crate::server::unique_path(save_path, filename).1;

        // Register in unified transfer registry (network=Unknown pre-connection)
        let transfer_id = uuid::Uuid::new_v4().to_string();
        let transfer_entry = transfer::register(
            transfer_id.clone(),
            actual_filename,
            TransferDirection::Receiving,
            TransferNetwork::Unknown,
            *file_size,
            None,
            None,
        );

        // Check disk space before downloading
        if let Err(msg) = crate::disk::check_space(save_path, 0) {
            anyhow::bail!("Cannot download: {}", msg);
        }

        // Check how many bytes are already on disk (for resume)
        let mut bytes_on_disk: u64 = tokio::fs::metadata(&file_path)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        // Il parziale conta da subito: l'anello non torna a 0 mentre il connect riprova (BUG-33).
        transfer_entry.tracker.resume_at(bytes_on_disk);

        // Riassegnato a ogni attempt subito dopo il connect (detection).
        let mut transport;
        let time_base = transfer_entry.started_at;
        // Ultimo errore di rete: è il motivo mostrato all'utente se i tentativi finiscono.
        let mut last_err = String::new();

        // Helpers using the integrated tracker flags
        let check_cancelled = |file_path: &std::path::Path, transfer_id: &str| {
            if transfer_entry.tracker.cancelled.load(Ordering::Relaxed) {
                let fp = file_path.to_path_buf();
                let tid = transfer_id.to_string();
                // Schedule cleanup — caller will bail
                tokio::spawn(async move { let _ = tokio::fs::remove_file(&fp).await; });
                transfer::complete(&tid, TransferState::Cancelled, Some(DOWNLOAD_CANCELLED.to_string()));
                return Err(anyhow::anyhow!(DOWNLOAD_CANCELLED));
            }
            // Chiuso dallo sweeper `stale`: la UI ha già l'esito, il download non continua da solo.
            if transfer_entry.state.load(Ordering::Relaxed) != TransferState::Active as u8 {
                anyhow::bail!(DOWNLOAD_STALE);
            }
            Ok(())
        };

        for attempt in 0..=MAX_RETRIES {
            check_cancelled(&file_path, &transfer_id)?;

            if attempt > 0 {
                let delay = std::time::Duration::from_millis(500 * 2u64.pow(attempt - 1));
                info!("[Remote] Retry {}/{} after {:?} (bytes_on_disk={})", attempt, MAX_RETRIES, delay, bytes_on_disk);
                // Un nuovo tentativo è un segno di vita: senza, lo sweeper `stale` dichiara
                // perso il trasferimento mentre i tentativi lo stanno ancora riprendendo (BUG-24).
                transfer_entry.tracker.add_bytes(0, std::time::Instant::now(), time_base); // come il pull LAN
                tokio::time::sleep(delay).await;

                if attempt % 2 == 0 {
                    let resolved = signaling::resolve(
                        None,
                        &ticket.relay,
                        endpoint.secret_key(),
                        &relay_token_path(&droplink_data_dir(), &ticket.relay),
                        &ticket.share_id,
                        Some(&ticket.node_id),
                        ticket.password.as_deref(),
                    )
                    .await;
                    match resolved {
                        Ok(session) => node_addr = addr_of(&session.addresses),
                        Err(RelayError::Refused(ErrorCode::NotFound | ErrorCode::Gone) | RelayError::SenderMismatch) => {
                            info!("[Remote] Share closed by sender (after {} attempts)", attempt);
                            // Lo share non torna: il parziale non serve più a una ripresa (BUG-29).
                            let _ = tokio::fs::remove_file(&file_path).await;
                            transfer::complete(
                                &transfer_id,
                                TransferState::Cancelled,
                                Some(transfer::CANCEL_BY_SENDER_MSG.into()),
                            );
                            anyhow::bail!(SHARE_INVALIDATED);
                        }
                        // Password, limiti o rete: non dice nulla dello share, si riprova.
                        Err(e) => info!("[Remote] resolve during retry: {:?}", e),
                    }
                }
            }

            // Connect to the sender
            let conn = match tokio::time::timeout(CONNECT_TIMEOUT, endpoint.connect(node_addr.clone(), stream::ALPN)).await {
                Ok(Ok(c)) => c,
                Ok(Err(e)) => {
                    warn!("[Remote] Connect failed (attempt {}): {}", attempt, e);
                    last_err = e.to_string();
                    continue;
                }
                Err(_) => {
                    warn!("[Remote] Connect stalled (attempt {}): nessuna risposta in {:?}", attempt, CONNECT_TIMEOUT);
                    last_err = "connect bloccato".to_string();
                    continue;
                }
            };

            let waited = std::time::Instant::now();
            let direct = tokio::time::timeout(DIRECT_WAIT, conn.paths_stream().wait_any(|p| p.is_ip() && p.is_selected())).await.is_ok_and(|p| p.is_some());
            info!("[Remote] direct path: {} dopo {} ms", direct, waited.elapsed().as_millis());

            // Detect actual transport AFTER connection — ad ogni attempt, e
            // ri-rilevato ogni 2s nel loop sotto (A1/REM-01: l'upgrade
            // relay→p2p a metà transfer arriva in UI via TransferProgress).
            transport = detect_actual_transport(endpoint, node_id).await;
            info!("[Remote] Transport prediction={}, actual={}", predicted, transport);
            // A3/REM-03: aggiorna il registry e attiva la policy
            // service_lifecycle col canale rilevato.
            store_detected_network(&transfer_entry, network_from_transport(&transport));

            // Apre lo stream e chiede dal byte già su disco fino a fine file
            let (mut send, mut recv) = match conn.open_bi().await {
                Ok(s) => s,
                Err(e) => {
                    warn!("[Remote] open_bi failed (attempt {}): {}", attempt, e);
                    last_err = e.to_string();
                    continue;
                }
            };
            if bytes_on_disk > 0 {
                info!("[Remote] Resuming from byte offset {}", bytes_on_disk);
            }
            request.offset = bytes_on_disk;
            if let Err(e) = send.write_all(&request.encode()).await {
                warn!("[Remote] Request failed (attempt {}): {}", attempt, e);
                last_err = e.to_string();
                continue;
            }
            let _ = send.finish();
            // Connesso è un segno di vita, come il nuovo tentativo: tra connect e header lo
            // sweeper `stale` non deve chiudere il download che sta riprendendo.
            transfer_entry.tracker.add_bytes(0, std::time::Instant::now(), time_base);
            // Un mittente che accetta la connessione ma non risponde non blocca il tentativo.
            let mut header = [0u8; stream::HEADER_LEN];
            let header = match tokio::time::timeout(STALL_TIMEOUT, recv.read_exact(&mut header)).await {
                Ok(Ok(())) => Header::decode(&header).context("stato sconosciuto"),
                Ok(Err(e)) => Err(e.into()),
                Err(_) => Err(anyhow::anyhow!("nessuna risposta in {:?}", STALL_TIMEOUT)),
            };
            let size = match header {
                Ok(Header { status: Status::Ok, size }) => size,
                refused => {
                    last_err = match &refused {
                        Ok(h) => format!("{:?} (size {})", h.status, h.size),
                        Err(e) => e.to_string(),
                    };
                    warn!("[Remote] Header failed (attempt {}): {}", attempt, last_err);
                    // Il parziale è più grande del file del mittente: ricomincia da zero
                    if matches!(refused, Ok(Header { status: Status::BadRange, .. })) {
                        if let Err(e) = tokio::fs::write(&file_path, b"").await {
                            anyhow::bail!("reset partial file: {e}");
                        }
                        bytes_on_disk = 0;
                    }
                    continue;
                }
            };

            transfer_entry.tracker.total_bytes.store(size, Ordering::Relaxed);

            // I byte già su disco contano nel progresso, non nella velocità.
            transfer_entry.tracker.resume_at(bytes_on_disk);

            // Open file for writing: append mode (no truncate) for resume
            let mut file = match tokio::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .open(&file_path)
                .await
            {
                Ok(f) => f,
                Err(e) => {
                    transfer::complete(&transfer_id, TransferState::Failed, Some(crate::transfer::coded(crate::transfer::write_error_code(&e), format!("Impossibile scrivere il file: {e}"))));
                    anyhow::bail!("file open {}: {e}", file_path.display());
                }
            };
            if let Err(e) = file.seek(std::io::SeekFrom::Start(bytes_on_disk)).await {
                transfer::complete(&transfer_id, TransferState::Failed, Some(crate::transfer::coded(crate::transfer::write_error_code(&e), format!("Impossibile scrivere il file: {e}"))));
                anyhow::bail!("file seek {}: {e}", file_path.display());
            }

            let mut bytes_read = bytes_on_disk;
            let mut stream_error = false;
            let mut last_progress_event_dl = std::time::Instant::now();
            let mut last_transport_check = std::time::Instant::now();
            let mut buf = vec![0u8; READ_BUF_SIZE];

            loop {
                check_cancelled(&file_path, &transfer_id)?;
                if bytes_read >= size {
                    break;
                }

                let Ok(read) = tokio::time::timeout(STALL_TIMEOUT, recv.read(&mut buf)).await else {
                    warn!("[Remote] Stream stalled (attempt {}) at {} of {} bytes", attempt, bytes_read, size);
                    conn.close(0u32.into(), b"stall");
                    last_err = "trasferimento bloccato".to_string();
                    stream_error = true;
                    break;
                };
                match read {
                    Ok(Some(n)) => {
                        file.write_all(&buf[..n]).await?;
                        bytes_read += n as u64;
                        transfer_entry.tracker.update(bytes_read, std::time::Instant::now(), time_base);
                        last_progress_event_dl = emit_progress_if_due(
                            last_progress_event_dl, &transfer_id, bytes_read, &transfer_entry,
                        );
                        // A1/REM-01: re-detection throttled (~2s) del transport.
                        // MAI per-chunk: remote_info è async e degraderebbe il
                        // hot path. Il valore fluisce in UI col prossimo
                        // TransferProgress (campo `network`).
                        if last_transport_check.elapsed() >= TRANSPORT_RECHECK_INTERVAL {
                            last_transport_check = std::time::Instant::now();
                            log_paths("recv", &conn);
                            let detected = detect_actual_transport(endpoint, node_id).await;
                            if detected != "unknown" && detected != transport {
                                info!("[Remote] Transport changed mid-transfer: {} → {}", transport, detected);
                                transport = detected;
                            }
                            store_detected_network(&transfer_entry, network_from_transport(&transport));
                        }
                    }
                    Ok(None) => {
                        warn!("[Remote] Stream ended early (attempt {}) at {} of {} bytes", attempt, bytes_read, size);
                        last_err = "connessione interrotta dal mittente".to_string();
                        stream_error = true;
                        break;
                    }
                    Err(e) => {
                        warn!("[Remote] Stream error (attempt {}): {}", attempt, e);
                        last_err = e.to_string();
                        stream_error = true;
                        break;
                    }
                }
            }

            let _ = file.flush().await;

            if stream_error {
                bytes_on_disk = tokio::fs::metadata(&file_path)
                    .await
                    .map(|m| m.len())
                    .unwrap_or(bytes_read);
                continue;
            }

            let final_path = crate::server::unique_path(save_path, filename).0;
            if let Err(e) = tokio::fs::rename(&file_path, &final_path).await {
                transfer::complete(&transfer_id, TransferState::Failed, Some(crate::transfer::coded(crate::error_code::WRITE_FAILED, format!("Rename failed: {e}"))));
                anyhow::bail!("rename {}: {e}", final_path.display());
            }

            // Complete in unified registry
            transfer::complete(&transfer_id, TransferState::Completed, None);

            info!(
                "[Remote] Saved {} bytes to {} (transport: {}, attempts: {})",
                bytes_read,
                final_path.display(),
                transport,
                attempt + 1
            );
            return Ok(DownloadResult {
                bytes: bytes_read,
                path: final_path.clone(),
                transport,
                predicted_transport: predicted.to_string(),
            });
        }

        // All retry attempts exhausted. Se il batch riprova, questo tentativo non ha un esito
        // proprio: la sessione lo sostituisce col prossimo e non parte `transfer_failed` (BUG-33).
        if last_attempt {
            transfer::complete(&transfer_id, TransferState::Failed, Some(crate::transfer::coded(crate::error_code::PEER_UNREACHABLE, format!("Mittente non raggiungibile: {last_err}"))));
        } else {
            transfer::complete(&transfer_id, TransferState::Cancelled, Some(crate::transfer::SUPERSEDED_MSG.into()));
        }
        anyhow::bail!("Download failed after {} retries: {last_err}", MAX_RETRIES + 1)
    }

}

/// Intervallo minimo fra due re-detection del transport durante un transfer
/// (A1/A2). `Endpoint::remote_info` è async: mai chiamarla per-chunk.
const TRANSPORT_RECHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);

/// Percorsi della connessione iroh, per misurare P2P e velocità sul campo: indirizzo,
/// selezionato (`*` = quello che porta i byte) e RTT. Ogni 2 s durante un trasferimento.
fn log_paths(side: &str, conn: &Connection) {
    let paths: Vec<String> = conn
        .paths()
        .iter()
        .map(|p| format!("{}{:?} rtt={}ms", if p.is_selected() { "*" } else { "" }, p.remote_addr(), p.rtt().as_millis()))
        .collect();
    info!("[Remote] paths {}: {}", side, paths.join(", "));
}

/// Mappa la stringa di `detect_actual_transport` su `TransferNetwork`.
fn network_from_transport(transport: &str) -> TransferNetwork {
    match transport {
        "p2p" => TransferNetwork::P2p,
        "relay" => TransferNetwork::Relay,
        _ => TransferNetwork::Unknown,
    }
}

/// Aggiorna `entry.network` col canale rilevato e attiva la policy
/// service_lifecycle (A3/REM-03). No-op su Unknown (mai downgrade).
/// `try_enter_transfer_mode` è idempotente (CAS) e applica la policy su un
/// OS thread dedicato: sicuro da contesto async, mai bloccante qui.
fn store_detected_network(entry: &transfer::TransferEntry, network: TransferNetwork) {
    if network == TransferNetwork::Unknown {
        return;
    }
    entry.network.store(network as u8, Ordering::Relaxed);
    if let Some(ch) = crate::service_lifecycle::TransferChannel::from_network(network) {
        crate::service_lifecycle::try_enter_transfer_mode(ch);
    }
}

/// A4/REM-04: attende che `get_addrs()` contenga almeno un indirizzo publicly
/// routable, con polling a passi di 200ms entro `deadline`. Ritorna `true`
/// appena trovato, `false` a deadline scaduta (il caller procede comunque).
async fn wait_for_public_addr<F>(mut get_addrs: F, deadline: std::time::Duration) -> bool
where
    F: FnMut() -> Vec<std::net::SocketAddr>,
{
    let start = std::time::Instant::now();
    loop {
        if get_addrs()
            .iter()
            .any(|a| crate::network::addr_filter::is_publicly_routable(*a))
        {
            return true;
        }
        if start.elapsed() >= deadline {
            return false;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
}

/// Emits a throttled `TransferProgress` event (max once per 200ms).
/// Returns the updated `last_event` instant.
fn emit_progress_if_due(
    last_event: std::time::Instant,
    id: &str,
    bytes_transferred: u64,
    entry: &transfer::TransferEntry,
) -> std::time::Instant {
    if last_event.elapsed() < std::time::Duration::from_millis(200) {
        return last_event;
    }
    let speed = entry.tracker.speed_bps.load(std::sync::atomic::Ordering::Relaxed);
    let eta = entry.tracker.eta_secs.load(std::sync::atomic::Ordering::Relaxed);
    crate::event_bus::emit(crate::event_bus::DropLinkEvent::TransferProgress {
        id: id.to_string(),
        bytes_transferred,
        total_bytes: entry.tracker.total_bytes.load(std::sync::atomic::Ordering::Relaxed),
        speed_bps: speed,
        eta_secs: if eta == u64::MAX { 0 } else { eta },
        elapsed_secs: entry.started_at.elapsed().as_secs_f64(),
        network: entry.network_str().into(),
        direction: entry.direction.as_str().into(),
        filename: entry.filename.clone(),
        peer_name: entry.peer_name_str(),
    });
    std::time::Instant::now()
}

/// Returns a destination path that does not collide with a fully-downloaded file.
/// Detect actual transport type AFTER connection using `Endpoint::remote_info`.
/// Checks which transport address is actively used by iroh:
/// - If a direct IP address is Active → "p2p"
/// - If only relay address is Active → "relay"
/// - Fallback: "unknown"
async fn detect_actual_transport(endpoint: &Endpoint, node_id: iroh::EndpointId) -> String {
    use iroh::endpoint::TransportAddrUsage;
    match endpoint.remote_info(node_id).await {
        Some(info) => {
            let mut has_active_ip = false;
            let mut has_active_relay = false;
            for addr_info in info.addrs() {
                let is_active = matches!(addr_info.usage(), TransportAddrUsage::Active);
                match addr_info.addr() {
                    TransportAddr::Ip(ip) => {
                        info!("[Remote] addr {} (active={})", ip, is_active);
                        if is_active { has_active_ip = true; }
                    }
                    TransportAddr::Relay(url) => {
                        info!("[Remote] relay {} (active={})", url, is_active);
                        if is_active { has_active_relay = true; }
                    }
                    other => {
                        info!("[Remote] other addr {:?} (active={})", other, is_active);
                    }
                }
            }
            if has_active_ip {
                "p2p".to_string()
            } else if has_active_relay {
                "relay".to_string()
            } else {
                "unknown".to_string()
            }
        }
        None => {
            warn!("[Remote] No remote_info available for {}", node_id);
            "unknown".to_string()
        }
    }
}

impl Drop for RemoteClient {
    fn drop(&mut self) {
        info!("[Remote] RemoteClient dropped");
    }
}

#[cfg(test)]
#[test]
fn derp_url_porta_di_prova() {
    for relay in ["http://localhost", "http://localhost:80"] {
        assert_eq!(derp_url(relay), "http://localhost:3340");
    }
    for relay in ["https://share.droplnk.app", "http://localhost:8080"] {
        assert_eq!(derp_url(relay), relay);
    }
}

#[cfg(test)]
mod transport_detection_tests {
    use super::*;

    #[test]
    fn network_from_transport_maps_known_values() {
        assert_eq!(network_from_transport("p2p"), TransferNetwork::P2p);
        assert_eq!(network_from_transport("relay"), TransferNetwork::Relay);
        assert_eq!(network_from_transport("unknown"), TransferNetwork::Unknown);
        assert_eq!(network_from_transport("relay-likely"), TransferNetwork::Unknown);
        assert_eq!(network_from_transport(""), TransferNetwork::Unknown);
    }
}

#[cfg(test)]
mod wait_for_public_addr_tests {
    //! A4/REM-04: la wait deve ritornare subito se un indirizzo pubblico è già
    //! presente, agganciare quello che compare durante il polling, e cedere
    //! alla deadline senza bloccare la creazione dello share.
    use super::wait_for_public_addr;
    use std::time::Duration;

    fn sa(s: &str) -> std::net::SocketAddr {
        s.parse().unwrap()
    }

    #[tokio::test]
    async fn returns_true_immediately_when_public_present() {
        let start = std::time::Instant::now();
        let ok = wait_for_public_addr(
            || vec![sa("192.168.1.10:7842"), sa("93.184.216.34:7842")],
            Duration::from_secs(2),
        )
        .await;
        assert!(ok);
        assert!(start.elapsed() < Duration::from_millis(100), "no sleep expected");
    }

    #[tokio::test]
    async fn returns_false_at_deadline_with_only_private_addrs() {
        let ok = wait_for_public_addr(
            || vec![sa("10.0.0.2:7842"), sa("100.64.0.1:7842")],
            Duration::from_millis(0),
        )
        .await;
        assert!(!ok);
    }

    #[tokio::test(start_paused = true)]
    async fn picks_up_public_addr_appearing_during_polling() {
        let mut calls = 0u32;
        let ok = wait_for_public_addr(
            move || {
                calls += 1;
                if calls >= 3 {
                    vec![sa("93.184.216.34:7842")]
                } else {
                    vec![sa("192.168.1.10:7842")]
                }
            },
            Duration::from_secs(2),
        )
        .await;
        assert!(ok);
    }

    #[tokio::test]
    async fn empty_addr_list_times_out() {
        let ok = wait_for_public_addr(Vec::new, Duration::from_millis(0)).await;
        assert!(!ok);
    }
}

#[cfg(test)]
mod stream_download_tests {
    //! Round trip del canale 4 su due endpoint iroh locali, senza relay.
    use super::*;
    use iroh::protocol::Router;
    use std::net::{Ipv4Addr, SocketAddr};

    fn handler_for(endpoint: &Endpoint, served: ServedFiles) -> RemoteStreamHandler {
        RemoteStreamHandler {
            endpoint: endpoint.clone(),
            served,
            is_serving: Arc::new(AtomicBool::new(true)),
            transfer_count: Arc::new(AtomicU64::new(0)),
            download_count: Arc::new(AtomicU64::new(0)),
            last_download_at: Arc::new(Mutex::new(None)),
        }
    }

    fn loopback_addr(endpoint: &Endpoint) -> SocketAddr {
        let port = endpoint.bound_sockets()[0].port();
        SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port)
    }

    #[tokio::test]
    async fn download_riprende_dal_parziale_e_produce_file_identico() {
        // Registra transfer: serializza con i test che leggono il flag globale del lifecycle.
        let _guard = crate::service_lifecycle::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("droplink-stream-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        let src = dir.join("src.bin");
        std::fs::write(&src, &data).unwrap();

        let server = Endpoint::bind(iroh::endpoint::presets::Minimal).await.unwrap();
        let client = Endpoint::bind(iroh::endpoint::presets::Minimal).await.unwrap();
        let served: ServedFiles = Arc::new(Mutex::new(HashMap::new()));
        let file_id = "0123456789abcdef".to_string();
        served.lock().unwrap().insert(file_id.clone(), ServedFile {
            path: src,
            name: "src.bin".to_string(),
            size: data.len() as u64,
            vzip: None,
        });
        let router = Router::builder(server.clone())
            .accept(stream::ALPN, handler_for(&server, served))
            .spawn();

        let save_dir = dir.join("out");
        std::fs::create_dir_all(&save_dir).unwrap();
        std::fs::write(save_dir.join(format!("{file_id}.droplink.part")), &data[..1_000_000]).unwrap();

        let addr = loopback_addr(&server).to_string();
        let result = RemoteClient::download_file(
            &client,
            &Ticket {
                relay: "https://relay.invalid".into(),
                share_id: "AB12CD".into(),
                node_id: server.id().to_string(),
                addresses: vec![addr],
                password: None,
                file: FileInfo { id: file_id.clone(), name: "out.bin".into(), size: data.len() as u64 },
            },
            &save_dir,
            true,
        )
        .await
        .unwrap();

        assert_eq!(result.bytes, data.len() as u64);
        assert_eq!(std::fs::read(save_dir.join("out.bin")).unwrap(), data);
        router.shutdown().await.ok();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn id_sconosciuto_restituisce_errore_nell_header() {
        let dir = std::env::temp_dir().join(format!("droplink-stream-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        let server = Endpoint::bind(iroh::endpoint::presets::Minimal).await.unwrap();
        let client = Endpoint::bind(iroh::endpoint::presets::Minimal).await.unwrap();
        let served: ServedFiles = Arc::new(Mutex::new(HashMap::new()));
        let router = Router::builder(server.clone())
            .accept(stream::ALPN, handler_for(&server, served))
            .spawn();

        let node_addr = EndpointAddr::from_parts(server.id(), vec![TransportAddr::Ip(loopback_addr(&server))]);
        let conn = client.connect(node_addr, stream::ALPN).await.unwrap();
        let (mut send, mut recv) = conn.open_bi().await.unwrap();
        let request = Request { id: "0000000000000000".into(), offset: 0, end: stream::END_OPEN };
        send.write_all(&request.encode()).await.unwrap();
        send.finish().unwrap();
        let mut header = [0u8; stream::HEADER_LEN];
        recv.read_exact(&mut header).await.unwrap();
        assert_eq!(Header::decode(&header), Some(Header { status: Status::NotShared, size: 0 }));

        router.shutdown().await.ok();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod download_filename_tests {
    #[test]
    fn nome_remoto_resta_nella_cartella_di_destinazione() {
        let dir = std::path::Path::new("/tmp/dest");
        for raw in ["../../evil.sh", "/etc/passwd", "..", "a/../../b.txt", "..\\..\\x.bat", "C:\\Windows\\x.bat"] {
            let name = crate::server::sanitize_upload_filename(raw);
            assert_eq!(dir.join(&name).parent(), Some(dir), "{raw} -> {name}");
            assert!(name != ".." && !name.contains(['/', '\\']), "{raw} -> {name}");
        }
    }
}
