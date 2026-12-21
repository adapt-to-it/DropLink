use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use tokio::runtime::Runtime;
use tokio::sync::RwLock;
use tokio_util::sync::CancellationToken;

use crate::compression::CompressionStatus;
#[cfg(feature = "local-network")]
use crate::discovery::Discovery;
use crate::remote::RemoteClient;
use crate::types::{CoreConfig, FileEntry, ShareResult, TransferRequest, TransferRequestStatus};

/// Vita di una transfer request in attesa: il ricevente la scade, il mittente smette di aspettarla.
pub const REQUEST_TTL: std::time::Duration = std::time::Duration::from_secs(30);

/// Maximum number of received files kept in memory. Oldest entries are evicted.
pub const MAX_RECEIVED_FILES: usize = 100;

// ─── Global singletons ──────────────────────────────────────────

static RUNTIME: OnceLock<Runtime> = OnceLock::new();
static STATE: OnceLock<SharedState> = OnceLock::new();
static QUIC_TRANSPORT: OnceLock<Arc<crate::quic::QuicTransport>> = OnceLock::new();
static NETWORK_ORCH: OnceLock<Arc<crate::network::orchestrator::NetworkOrchestrator>> = OnceLock::new();

/// Store the global QuicTransport instance (called once at startup).
pub fn init_quic_transport(transport: Arc<crate::quic::QuicTransport>) {
    let _ = QUIC_TRANSPORT.set(transport);
}

/// Get the global QuicTransport instance, if initialized.
pub fn get_quic_transport() -> Option<&'static Arc<crate::quic::QuicTransport>> {
    QUIC_TRANSPORT.get()
}

/// Get (or lazily init) the global NetworkOrchestrator singleton.
/// The orchestrator calls `tokio::spawn` internally, so it must be initialized
/// inside the runtime context — we use `get_runtime().enter()` for that.
pub fn network_orchestrator() -> Arc<crate::network::orchestrator::NetworkOrchestrator> {
    NETWORK_ORCH.get_or_init(|| {
        let _guard = get_runtime().enter();
        crate::network::orchestrator::NetworkOrchestrator::start()
    }).clone()
}

/// Alza il QoS del thread corrente su Apple platforms (macOS + iOS).
///
/// Default: `QOS_CLASS_USER_INITIATED`. Evita priority inversion quando chiamato
/// da thread XPC a QoS Default.
///
/// Override: se la env var `DROPLINK_QOS_INTERACTIVE` è settata e diversa da "0",
/// promuove a `QOS_CLASS_USER_INTERACTIVE`. Usato dal servizio DropLinkXPC su
/// macOS — il servizio non ha UI, quindi USER_INTERACTIVE è appropriato e
/// guadagna priorità sullo scheduler (P-core) senza rischiare di starvare UI.
/// Su iOS il core gira in-process con l'app → NON impostare la env var, per
/// non rubare cicli all'interazione utente.
#[cfg(target_vendor = "apple")]
pub fn ensure_qos_user_initiated() {
    use std::sync::atomic::{AtomicU8, Ordering};
    // 0 = unset, 1 = user_initiated, 2 = user_interactive
    static CACHED_QOS: AtomicU8 = AtomicU8::new(0);

    let selected = CACHED_QOS.load(Ordering::Relaxed);
    let selected = if selected == 0 {
        let interactive = std::env::var("DROPLINK_QOS_INTERACTIVE")
            .map(|v| v != "0")
            .unwrap_or(false);
        let val: u8 = if interactive { 2 } else { 1 };
        CACHED_QOS.store(val, Ordering::Relaxed);
        val
    } else {
        selected
    };

    let class = if selected == 2 {
        libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE
    } else {
        libc::qos_class_t::QOS_CLASS_USER_INITIATED
    };

    unsafe {
        libc::pthread_set_qos_class_self_np(class, 0);
    }
}

#[cfg(not(target_vendor = "apple"))]
pub fn ensure_qos_user_initiated() {}

pub fn get_runtime() -> &'static Runtime {
    RUNTIME.get_or_init(|| {
        // Promuove subito il thread chiamante così da inizializzare anche la
        // cache di CACHED_QOS prima che la env var possa cambiare sotto.
        ensure_qos_user_initiated();
        #[cfg(target_vendor = "apple")]
        {
            let interactive = std::env::var("DROPLINK_QOS_INTERACTIVE")
                .map(|v| v != "0")
                .unwrap_or(false);
            tracing::info!(
                "[QoS] Tokio worker class = {}",
                if interactive { "USER_INTERACTIVE" } else { "USER_INITIATED" }
            );
        }
        let mut builder = tokio::runtime::Builder::new_multi_thread();
        builder.enable_all();
        // Limita i blocking thread: default Tokio è 512, eccessivo per mobile.
        // ~10 blocking thread concorrenti reali (pull writers + download readers + upload writer).
        builder.max_blocking_threads(32);
        builder.on_thread_start(ensure_qos_user_initiated);
        builder.build().expect("Failed to create tokio runtime")
    })
}

/// Wrapper per rt.block_on che alza il QoS del thread corrente prima di bloccare.
/// Evita priority inversion quando il thread XPC (Default QoS) chiama block_on
/// che attende worker thread (User-initiated QoS).
pub fn block_on_with_qos<F: std::future::Future>(f: F) -> F::Output {
    ensure_qos_user_initiated();
    get_runtime().block_on(f)
}

pub fn get_state() -> &'static SharedState {
    STATE.get_or_init(|| Arc::new(RwLock::new(CoreState::new(CoreConfig::default()))))
}

// ─── Browse health flag (lock-free global) ────────────────────────
// Readable from any thread without acquiring the tokio RwLock.

static BROWSE_ALIVE: OnceLock<AtomicBool> = OnceLock::new();

// ─── Discoverable flag (lock-free global) ─────────────────────────
// When false, Discovery::announce non pubblica il servizio mDNS: il dispositivo
// vede i vicini ma loro non vedono lui. Vale anche per i ri-annunci automatici
// (riavvio mDNS dopo un trasferimento, cambio di nome o porta).

static DISCOVERABLE: AtomicBool = AtomicBool::new(true);

pub fn set_discoverable(discoverable: bool) {
    DISCOVERABLE.store(discoverable, std::sync::atomic::Ordering::Relaxed);
}

pub fn is_discoverable() -> bool {
    DISCOVERABLE.load(std::sync::atomic::Ordering::Relaxed)
}

// ─── Accepting peers flag (lock-free global) ─────────────────────
// When false, /health returns 503 so remote peers mark this device
// as unreachable and remove it from their discovered list.
// Set to false whenever the local UI leaves the home screen.

static ACCEPTING_PEERS: OnceLock<AtomicBool> = OnceLock::new();

pub fn accepting_peers_flag() -> &'static AtomicBool {
    ACCEPTING_PEERS.get_or_init(|| AtomicBool::new(true))
}

pub fn set_accepting_peers(accepting: bool) {
    accepting_peers_flag().store(accepting, std::sync::atomic::Ordering::Relaxed);
}

pub fn is_accepting_peers() -> bool {
    accepting_peers_flag().load(std::sync::atomic::Ordering::Relaxed)
}

// ─── Compression slot (lock-free global) ─────────────────────────
// Previene due share_files concorrenti: finché un archivio è in compressione,
// try_acquire_compression_slot() ritorna false. Liberato dal CompressionGuard
// in compression.rs (drop RAII) e da clear_compression_slot().

static COMPRESSION_ACTIVE: OnceLock<AtomicBool> = OnceLock::new();

fn compression_active_flag() -> &'static AtomicBool {
    COMPRESSION_ACTIVE.get_or_init(|| AtomicBool::new(false))
}

pub fn try_acquire_compression_slot() -> bool {
    compression_active_flag()
        .compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        )
        .is_ok()
}

pub fn release_compression_slot() {
    compression_active_flag().store(false, std::sync::atomic::Ordering::Release);
}

pub fn is_compression_active() -> bool {
    compression_active_flag().load(std::sync::atomic::Ordering::Acquire)
}

// ─── ZIP-only web UI flag (lock-free global) ─────────────────────
// When true, the web download page hides individual file links and
// shows only a single "Download ZIP" button. Intended for iOS shares
// where multiple files are served without server-side compression.

static ZIP_ONLY_WEB: OnceLock<AtomicBool> = OnceLock::new();

pub fn zip_only_web_flag() -> &'static AtomicBool {
    ZIP_ONLY_WEB.get_or_init(|| AtomicBool::new(false))
}

pub fn set_zip_only_web(enabled: bool) {
    zip_only_web_flag().store(enabled, std::sync::atomic::Ordering::Relaxed);
}

pub fn is_zip_only_web() -> bool {
    zip_only_web_flag().load(std::sync::atomic::Ordering::Relaxed)
}

pub fn browse_alive_flag() -> &'static AtomicBool {
    BROWSE_ALIVE.get_or_init(|| AtomicBool::new(false))
}

/// Un file ricevuto da un peer via upload HTTP.
pub struct ReceivedFile {
    pub name: String,
    pub size: u64,
    pub path: String,
    pub received_at: Instant,
}

/// Un trasferimento in corso (upload in ricezione).
/// I bytes ricevuti vivono nel registry unificato (`transfer::get_entry`):
/// qui restano solo i metadati statici per `compute_device_status` e
/// la riconciliazione iOS post-background.
pub struct ActiveTransfer {
    pub id: String,
    pub name: String,
    pub total_bytes: Option<u64>,
    pub started_at: Instant,
}

/// Un download in corso (invio verso browser).
pub struct ActiveDownload {
    pub id: String,
    pub file_id: String,
    pub name: String,
    pub bytes_sent: Arc<AtomicU64>,
    pub total_bytes: u64,
    pub started_at: Instant,
    /// Bytes sent at last poll (for stale download detection).
    pub last_poll_bytes: AtomicU64,
    /// Elapsed seconds when last progress was observed.
    pub last_progress_time: AtomicU64,
}

/// Stato globale condiviso del core DropLink.
/// Protetto da RwLock per accesso concorrente sicuro.
pub struct CoreState {
    pub config: CoreConfig,
    pub started_at: Option<Instant>,
    pub shared_files: HashMap<String, SharedFile>,
    pub receiving_enabled: bool,
    pub receive_save_path: Option<PathBuf>,
    pub cancel_token: CancellationToken,
    /// Cancel token del loop `accept()` HTTP axum. Separato da `cancel_token`
    /// (che è lo shutdown globale) in modo che il service_lifecycle possa
    /// fermare solo l'accept loop durante un transfer relay senza uccidere
    /// il resto del core.
    pub http_accept_cancel: CancellationToken,
    /// Cancel token del loop `accept()` QUIC. Indipendente da `cancel_token`
    /// per lo stesso motivo. Il QuicTransport singleton e le connessioni
    /// esistenti NON sono toccati dalla cancellazione.
    pub quic_accept_cancel: CancellationToken,
    pub local_ip: String,
    pub received_files: VecDeque<ReceivedFile>,
    /// Total number of files received since start (not capped).
    pub received_total_count: u64,
    pub active_transfers: HashMap<String, ActiveTransfer>,
    pub active_downloads: HashMap<String, ActiveDownload>,
    pub compression_status: CompressionStatus,
    pub compression_result: Option<ShareResult>,
    pub compression_cancelled: Option<Arc<AtomicBool>>,
    #[cfg(feature = "local-network")]
    pub discovery: Option<Discovery>,
    /// Browse loop cancellation flag. Intentionally not gated by `local-network` feature:
    /// `droplink_stop` resets it unconditionally so the field must always exist.
    pub browse_cancel: Arc<AtomicBool>,
    pub remote: Option<RemoteClient>,
    /// Last transport type detected during remote download ("p2p" or "relay").
    pub last_remote_transport: Option<String>,
    /// Optional password protecting shared files and receiving.
    pub share_password: Option<String>,
    /// Impostazione "Password obbligatoria" delle app (api::set_require_password).
    pub require_password: bool,
    /// Validated auth tokens (UUID strings) for web sessions that passed password check.
    pub auth_tokens: HashSet<String>,
    /// Limits concurrent file downloads.
    pub download_semaphore: Arc<tokio::sync::Semaphore>,
    /// Limits concurrent file uploads.
    pub upload_semaphore: Arc<tokio::sync::Semaphore>,
    /// Pending transfer requests from peers (request_id -> TransferRequest).
    pub pending_requests: HashMap<String, TransferRequest>,
    /// Accepted request IDs that authorize upload without password/receiving_enabled.
    pub accepted_request_ids: HashSet<String>,
    /// Status of transfer requests visible to the sender via polling.
    pub request_statuses: HashMap<String, TransferRequestStatus>,
    /// REM-05: `stop_remote` arrivato mentre il client era "checked out"
    /// dal recovery WS (fuori da `remote`). Il recovery lo consuma al
    /// rientro: chiude il client invece di reinserirlo.
    pub remote_stop_requested: bool,
    /// REM-05: il recovery WS ha il client "checked out". `get_remote_status`
    /// risponde `reconnecting`, così la UI non scambia l'attesa per uno stop.
    pub remote_recovering: bool,
}

pub struct SharedFile {
    pub entry: FileEntry,
    /// Per un archivio virtuale è il file scratch (intestazioni e dati compressi).
    pub path: PathBuf,
    /// true after the temp file has been cleaned up post-download.
    pub cleaned: bool,
    /// Archivio zip virtuale: il contenuto si legge da qui, non da `path`.
    pub vzip: Option<Arc<crate::vzip::VirtualZip>>,
    /// Offerto a un peer con invio diretto: lo serve solo il pull QUIC, mai HTTP né il relay.
    pub peer_only: bool,
}

/// Apre il contenuto condiviso dall'offset `offset`: il file su disco o l'archivio virtuale.
pub async fn open_shared(
    path: &std::path::Path,
    vzip: Option<&Arc<crate::vzip::VirtualZip>>,
    offset: u64,
) -> std::io::Result<Box<dyn tokio::io::AsyncRead + Send + Unpin>> {
    if let Some(vz) = vzip {
        return vz.async_reader_at(offset);
    }
    use tokio::io::AsyncSeekExt;
    let mut file = tokio::fs::File::open(path).await?;
    if offset > 0 {
        file.seek(std::io::SeekFrom::Start(offset)).await?;
    }
    Ok(Box::new(file))
}

pub type SharedState = Arc<RwLock<CoreState>>;

/// Computes the current device status for mDNS announcement.
/// Returns "busy" if any transfer is active, "available" otherwise.
pub fn compute_device_status(state: &CoreState) -> &'static str {
    if !state.active_transfers.is_empty() || !state.active_downloads.is_empty() {
        "busy"
    } else {
        "available"
    }
}

impl CoreState {
    /// Password obbligatoria e vuota: il server chiede una password che non esiste e il link remoto non parte.
    pub fn password_locked(&self) -> bool {
        self.require_password && self.share_password.is_none()
    }

    pub fn new(config: CoreConfig) -> Self {
        #[cfg(feature = "local-network")]
        let local_ip = local_ip_address::local_ip()
            .map(|ip| ip.to_string())
            .unwrap_or_else(|_| "127.0.0.1".to_string());
        #[cfg(not(feature = "local-network"))]
        let local_ip = "127.0.0.1".to_string();

        let dl_sem = Arc::new(tokio::sync::Semaphore::new(config.max_concurrent_downloads));
        let ul_sem = Arc::new(tokio::sync::Semaphore::new(config.max_concurrent_uploads));

        Self {
            config,
            started_at: None,
            shared_files: HashMap::new(),
            receiving_enabled: false,
            receive_save_path: None,
            cancel_token: CancellationToken::new(),
            http_accept_cancel: CancellationToken::new(),
            quic_accept_cancel: CancellationToken::new(),
            local_ip,
            received_files: VecDeque::new(),
            received_total_count: 0,
            active_transfers: HashMap::new(),
            active_downloads: HashMap::new(),
            compression_status: CompressionStatus::default(),
            compression_result: None,
            compression_cancelled: None,
            #[cfg(feature = "local-network")]
            discovery: None,
            browse_cancel: Arc::new(AtomicBool::new(false)),
            remote: None,
            last_remote_transport: None,
            share_password: None,
            require_password: false,
            auth_tokens: HashSet::new(),
            download_semaphore: dl_sem,
            upload_semaphore: ul_sem,
            pending_requests: HashMap::new(),
            accepted_request_ids: HashSet::new(),
            request_statuses: HashMap::new(),
            remote_stop_requested: false,
            remote_recovering: false,
        }
    }

    pub fn uptime_secs(&self) -> u64 {
        self.started_at
            .map(|t| t.elapsed().as_secs())
            .unwrap_or(0)
    }

    /// Toglie dallo share i file creati dal core (scratch degli archivi) e li
    /// cancella dal disco. I file dell'utente restano.
    pub fn remove_temp_shares(&mut self) {
        let temp_dir = crate::paths::temp_dir();
        self.shared_files.retain(|_, file| {
            let is_temp = file.vzip.is_some() || file.path.starts_with(&temp_dir);
            if is_temp {
                let _ = std::fs::remove_file(&file.path);
            }
            !is_temp
        });
    }

    /// Genera un nuovo file_id, costruisce l'URL, inserisce in shared_files.
    /// Ritorna (file_id, url).
    pub fn register_shared_file(
        &mut self,
        path: PathBuf,
        name: String,
        size: u64,
        mime: String,
    ) -> (String, String) {
        let file_id = uuid::Uuid::new_v4().to_string();
        let url = format!("http://{}:{}/download/{}", self.local_ip, self.config.port, file_id);
        self.shared_files.insert(
            file_id.clone(),
            SharedFile {
                entry: FileEntry {
                    id: file_id.clone(),
                    name,
                    size,
                    mime,
                    url: url.clone(),
                    https_url: crate::lan_cert::https_base(&self.local_ip, self.config.port)
                        .map(|base| format!("{base}/download/{file_id}")),
                    downloads: 0,
                },
                path,
                cleaned: false,
                vzip: None,
                peer_only: false,
            },
        );
        (file_id, url)
    }

    /// TT-04: sweep unico delle transfer request Pending scadute (oltre `REQUEST_TTL`).
    /// Condiviso dai path QUIC, HTTP e FFI (prima copiato in 4 punti).
    pub fn sweep_expired_requests(&mut self) {
        let now = Instant::now();
        let expired: Vec<String> = self
            .pending_requests
            .iter()
            .filter(|(_, r)| {
                r.status == TransferRequestStatus::Pending
                    && r.created_at.is_some_and(|t| now.duration_since(t) > REQUEST_TTL)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            self.request_statuses
                .insert(id.clone(), TransferRequestStatus::Expired);
            self.pending_requests.remove(&id);
            // Il destinatario chiude la richiesta a schermo con lo stesso evento del mittente.
            crate::event_bus::emit(crate::event_bus::DropLinkEvent::TransferRequestExpired { request_id: id });
        }
        // Una richiesta già decisa esce dopo 60 s, e con lei l'id che autorizza un upload legacy.
        const DECIDED_TTL: std::time::Duration = std::time::Duration::from_secs(60);
        self.pending_requests.retain(|_, r| {
            r.status == TransferRequestStatus::Pending
                || r.created_at.is_some_and(|t| now.duration_since(t) <= DECIDED_TTL)
        });
        let pending = &self.pending_requests;
        self.accepted_request_ids.retain(|id| pending.contains_key(id));
        // Gli stati servono al polling del mittente per poco: oltre 256 restano solo quelli vivi.
        if self.request_statuses.len() > 256 {
            self.request_statuses.retain(|id, _| pending.contains_key(id));
        }
    }

    /// TT-04: registrazione condivisa di una transfer request in arrivo
    /// (path QUIC e HTTP): sweep scadute, rate-limit (max 3 pending),
    /// insert ed emissione dell'evento `TransferRequest` verso la UI.
    /// Ritorna `false` se rifiutata per troppe richieste pending.
    pub fn register_transfer_request(&mut self, req: TransferRequest) -> bool {
        self.sweep_expired_requests();

        let pending_count = self
            .pending_requests
            .values()
            .filter(|r| r.status == TransferRequestStatus::Pending)
            .count();
        if pending_count >= 3 {
            return false;
        }

        let files: Vec<crate::event_bus::FilePreview> = req
            .files
            .iter()
            .map(|f| crate::event_bus::FilePreview {
                name: f.name.clone(),
                size: f.size,
                mime: f.mime.clone(),
                file_id: f.file_id.clone(),
            })
            .collect();
        let event = crate::event_bus::DropLinkEvent::TransferRequest {
            request_id: req.request_id.clone(),
            sender_name: req.sender_name.clone(),
            sender_ip: req.sender_ip.clone(),
            sender_port: req.sender_port,
            files,
        };

        self.request_statuses
            .insert(req.request_id.clone(), TransferRequestStatus::Pending);
        self.pending_requests.insert(req.request_id.clone(), req);

        crate::event_bus::emit(event);
        // Allo scadere del TTL lo sweep emette `TransferRequestExpired` anche senza altre chiamate.
        get_runtime().spawn(async {
            tokio::time::sleep(REQUEST_TTL + std::time::Duration::from_secs(1)).await;
            get_state().write().await.sweep_expired_requests();
        });
        true
    }

    /// Compute and broadcast the current device status via mDNS.
    pub fn notify_discovery_status(&mut self) {
        #[cfg(feature = "local-network")]
        {
            let status = compute_device_status(self);
            if let Some(ref mut d) = self.discovery {
                let _ = d.update_status(status);
            }
        }
    }
}
