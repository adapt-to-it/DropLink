use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use std::fmt::Display;

use crate::error_code::{
    CANCELLED_BY_RECEIVER, CANCELLED_BY_SENDER, CANCELLED_BY_USER, CONNECTION_LOST, DISK_FULL,
    ERROR, FILE_UNAVAILABLE, INCOMPLETE, PEER_UNREACHABLE, SUPERSEDED, WRITE_FAILED,
};

// ─── Cancel reason convenzioni ───────────────────────────────────
//
// Messaggi passati come `error` a `complete()`. Restano per i log: le UI
// decidono sul campo `reason` di `TransferFailed`, ricavato da `failure_reason`.

pub const CANCEL_LOCAL_MSG:       &str = "Annullato dall'utente";
pub const CANCEL_BY_SENDER_MSG:   &str = "Annullato dal mittente";
pub const CANCEL_BY_RECEIVER_MSG: &str = "Annullato dal ricevente";
pub const SUPERSEDED_MSG:         &str = "Sostituito dalla ripresa";
/// Prefisso dei messaggi di connessione persa.
pub const CONNECTION_LOST_MSG:    &str = "Connessione interrotta";

/// Codici che `coded` può far precedere al messaggio di errore.
const CODED_REASONS: [&str; 6] = [DISK_FULL, WRITE_FAILED, FILE_UNAVAILABLE, PEER_UNREACHABLE, INCOMPLETE, CONNECTION_LOST];

/// Prefissa il dettaglio tecnico con il codice stabile: "<codice>: <dettaglio>".
pub fn coded(code: &str, detail: impl Display) -> String {
    format!("{code}: {detail}")
}

/// Codice di una scrittura fallita: disco pieno se lo spazio è esaurito, altrimenti errore di scrittura.
pub fn write_error_code(e: &std::io::Error) -> &'static str {
    if e.kind() == std::io::ErrorKind::StorageFull {
        DISK_FULL
    } else {
        WRITE_FAILED
    }
}

/// Esito strutturato di un trasferimento interrotto, per il campo `reason`.
pub fn failure_reason(state: TransferState, error: &str) -> &'static str {
    if let Some((code, _)) = error.split_once(':') {
        if let Some(c) = CODED_REASONS.iter().copied().find(|c| *c == code) {
            return c;
        }
    }
    match (state, error) {
        (_, CANCEL_BY_SENDER_MSG) => CANCELLED_BY_SENDER,
        (_, CANCEL_BY_RECEIVER_MSG) => CANCELLED_BY_RECEIVER,
        (_, SUPERSEDED_MSG) => SUPERSEDED,
        (TransferState::Cancelled, _) => CANCELLED_BY_USER,
        (_, e) if e.starts_with(CONNECTION_LOST_MSG) => CONNECTION_LOST,
        _ => ERROR,
    }
}

// ─── Enums ───────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum TransferDirection {
    Sending = 0,
    Receiving = 1,
}

impl TransferDirection {
    /// Valore stringa usato nei payload evento ("sending" | "receiving"),
    /// identico alla serializzazione serde di TransferInfo.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Sending => "sending",
            Self::Receiving => "receiving",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum TransferNetwork {
    Lan = 0,
    P2p = 1,
    Relay = 2,
    Unknown = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum TransferState {
    Active = 0,
    Completed = 1,
    Failed = 2,
    Cancelled = 3,
}

impl TransferNetwork {
    fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Lan,
            1 => Self::P2p,
            2 => Self::Relay,
            _ => Self::Unknown,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Lan => "lan",
            Self::P2p => "p2p",
            Self::Relay => "relay",
            Self::Unknown => "unknown",
        }
    }
}

impl TransferState {
    fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Active,
            1 => Self::Completed,
            2 => Self::Failed,
            3 => Self::Cancelled,
            _ => Self::Active,
        }
    }
}

// ─── ProgressTracker (lock-free) ─────────────────────────────────

pub struct ProgressTracker {
    pub bytes_transferred: AtomicU64,
    pub total_bytes: AtomicU64,
    pub speed_bps: AtomicU64,
    pub eta_secs: AtomicU64,
    pub cancelled: AtomicBool,
    // EWMA internal state
    last_sample_bytes: AtomicU64,
    last_sample_time_nanos: AtomicU64,
}

impl ProgressTracker {
    pub fn new(total_bytes: u64) -> Self {
        Self {
            bytes_transferred: AtomicU64::new(0),
            total_bytes: AtomicU64::new(total_bytes),
            speed_bps: AtomicU64::new(0),
            eta_secs: AtomicU64::new(u64::MAX),
            cancelled: AtomicBool::new(false),
            last_sample_bytes: AtomicU64::new(0),
            // Initialized to 0; first update() call will always exceed the 200ms threshold
            last_sample_time_nanos: AtomicU64::new(0),
        }
    }

    /// Atomically add `delta` bytes to bytes_transferred and recalculate speed/ETA.
    /// Used by parallel range connections sharing the same transfer.
    pub fn add_bytes(&self, delta: u64, now: Instant, base: Instant) {
        let new_total = self.bytes_transferred.fetch_add(delta, Ordering::Relaxed) + delta;
        self.update_speed_eta(new_total, now, base);
    }

    /// Called by the I/O producer thread to update progress (single-connection mode).
    /// `now` and `base` must use the same Instant reference (TransferEntry.started_at).
    pub fn update(&self, current_bytes: u64, now: Instant, base: Instant) {
        self.bytes_transferred.store(current_bytes, Ordering::Relaxed);
        self.update_speed_eta(current_bytes, now, base);
    }

    /// Una ripresa parte da `bytes` già consegnati: contano nel progresso, non nella velocità.
    pub fn resume_at(&self, bytes: u64) {
        self.bytes_transferred.store(bytes, Ordering::Relaxed);
        self.last_sample_bytes.store(bytes, Ordering::Relaxed);
    }

    /// Recalculates EWMA speed and ETA every ≥200ms.
    fn update_speed_eta(&self, current_bytes: u64, now: Instant, base: Instant) {
        let now_nanos = now.duration_since(base).as_nanos() as u64;
        let last_nanos = self.last_sample_time_nanos.load(Ordering::Relaxed);
        let elapsed_nanos = now_nanos.saturating_sub(last_nanos);

        // Sample every ≥200ms
        if elapsed_nanos < 200_000_000 {
            return;
        }

        let last_bytes = self.last_sample_bytes.load(Ordering::Relaxed);
        let delta_bytes = current_bytes.saturating_sub(last_bytes);
        let elapsed_secs_f64 = elapsed_nanos as f64 / 1_000_000_000.0;

        if elapsed_secs_f64 > 0.0 {
            let instant_bps = (delta_bytes as f64 / elapsed_secs_f64) as u64;
            let prev_speed = self.speed_bps.load(Ordering::Relaxed);

            // EWMA: speed = (3 * instant_bps + 7 * prev_speed) / 10
            let new_speed = if prev_speed == 0 {
                instant_bps
            } else {
                (3 * instant_bps + 7 * prev_speed) / 10
            };
            self.speed_bps.store(new_speed, Ordering::Relaxed);

            // ETA
            if new_speed > 0 {
                let total = self.total_bytes.load(Ordering::Relaxed);
                let remaining = total.saturating_sub(current_bytes);
                self.eta_secs.store(remaining / new_speed, Ordering::Relaxed);
            } else {
                self.eta_secs.store(u64::MAX, Ordering::Relaxed);
            }
        }

        self.last_sample_bytes.store(current_bytes, Ordering::Relaxed);
        self.last_sample_time_nanos.store(now_nanos, Ordering::Relaxed);
    }
}

// ─── TransferEntry ───────────────────────────────────────────────

pub struct TransferEntry {
    pub id: String,
    pub filename: String,
    pub direction: TransferDirection,
    pub peer_name: Option<String>,
    pub started_at: Instant,
    pub started_at_epoch: u64,
    pub tracker: ProgressTracker,
    pub network: AtomicU8,
    pub state: AtomicU8,
    pub completed_at_epoch: AtomicU64,
    pub error: Mutex<Option<String>>,
    // Backward compat: file_id for LAN downloads
    pub file_id: Option<String>,
    /// Number of active range connections sharing this transfer (for parallel range downloads).
    /// When 0 (or for non-range requests), there's a single connection.
    pub range_count: AtomicU64,
    /// Download HTTP: byte inviati da tutte le connessioni chiuse e inizio del
    /// range più basso. Il transfer è completo solo se coprono il file
    /// (una sonda `Range: bytes=0-0` non lo è).
    pub served_bytes: AtomicU64,
    pub min_range_start: AtomicU64,
    /// Final save path on disk (set before completion snapshot).
    pub save_path: Mutex<Option<String>>,
    /// Pull-send QUIC: IP del vicino che scarica. Una ripresa supera solo il suo invio.
    pub peer_ip: Mutex<Option<std::net::IpAddr>>,
    /// Number of files in the upload session (browser multi-file upload). 0 = single file.
    pub total_files: AtomicU64,
    /// Total bytes across all files in the session (browser multi-file upload). 0 = single file.
    pub session_total_bytes: AtomicU64,
    /// Optional background task that emits `TransferProgress` at 1 Hz.
    /// Spawned by the HTTP download path in `server.rs` to match the QUIC pattern
    /// (data loop updates the tracker only; events are emitted off the hot path).
    /// Aborted by `complete()` to prevent late progress events after the terminal state.
    pub progress_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl TransferEntry {
    /// Valore corrente del canale come stringa evento ("lan"|"p2p"|"relay"|"unknown").
    /// Letto dall'atomic a ogni chiamata: riflette gli upgrade live (REM-01/REM-02).
    pub fn network_str(&self) -> &'static str {
        TransferNetwork::from_u8(self.network.load(Ordering::Relaxed)).as_str()
    }

    /// peer_name per i payload evento: stringa vuota se ignoto (FFI-07).
    pub fn peer_name_str(&self) -> String {
        self.peer_name.clone().unwrap_or_default()
    }

    pub fn snapshot(&self) -> TransferInfo {
        let bytes_transferred = self.tracker.bytes_transferred.load(Ordering::Relaxed);
        let total_bytes = self.tracker.total_bytes.load(Ordering::Relaxed);
        let progress = if total_bytes > 0 {
            (bytes_transferred as f64 / total_bytes as f64).min(1.0)
        } else {
            -1.0
        };
        let speed_bps = self.tracker.speed_bps.load(Ordering::Relaxed);
        let raw_eta = self.tracker.eta_secs.load(Ordering::Relaxed);
        let eta_secs = if raw_eta == u64::MAX { None } else { Some(raw_eta) };
        let completed_epoch = self.completed_at_epoch.load(Ordering::Relaxed);

        TransferInfo {
            id: self.id.clone(),
            filename: self.filename.clone(),
            direction: self.direction,
            network: TransferNetwork::from_u8(self.network.load(Ordering::Relaxed)),
            state: TransferState::from_u8(self.state.load(Ordering::Relaxed)),
            bytes_transferred,
            total_bytes,
            progress,
            speed_bps,
            eta_secs,
            elapsed_secs: self.started_at.elapsed().as_secs_f64(),
            peer_name: self.peer_name.clone(),
            started_at_epoch: self.started_at_epoch,
            completed_at_epoch: if completed_epoch == 0 { None } else { Some(completed_epoch) },
            error: self.error.lock().ok().and_then(|g| g.clone()),
            file_id: self.file_id.clone(),
            save_path: self.save_path.lock().ok().and_then(|g| g.clone()),
            total_files: {
                let v = self.total_files.load(Ordering::Relaxed);
                if v > 0 { Some(v) } else { None }
            },
            session_total_bytes: {
                let v = self.session_total_bytes.load(Ordering::Relaxed);
                if v > 0 { Some(v) } else { None }
            },
        }
    }
}

// ─── TransferInfo (snapshot, serializable) ───────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct TransferInfo {
    pub id: String,
    pub filename: String,
    pub direction: TransferDirection,
    pub network: TransferNetwork,
    pub state: TransferState,
    pub bytes_transferred: u64,
    pub total_bytes: u64,
    pub progress: f64,
    pub speed_bps: u64,
    pub eta_secs: Option<u64>,
    pub elapsed_secs: f64,
    pub peer_name: Option<String>,
    pub started_at_epoch: u64,
    pub completed_at_epoch: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub save_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_files: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_total_bytes: Option<u64>,
}

// ─── TransferRegistry (global singleton) ─────────────────────────

struct RegistryInner {
    active: HashMap<String, Arc<TransferEntry>>,
    completed: VecDeque<TransferInfo>,
    /// file_ids rejected by user cancel — download requests for these get 410 Gone
    rejected_file_ids: HashSet<String>,
    /// When true, all new uploads are rejected (user cancelled receiving)
    uploads_rejected: bool,
    /// When true, all new LAN downloads are rejected (mutual exclusion with remote)
    downloads_paused: bool,
}

static REGISTRY: OnceLock<Mutex<RegistryInner>> = OnceLock::new();

const MAX_COMPLETED: usize = 50;

fn registry() -> &'static Mutex<RegistryInner> {
    REGISTRY.get_or_init(|| {
        Mutex::new(RegistryInner {
            active: HashMap::new(),
            completed: VecDeque::new(),
            rejected_file_ids: HashSet::new(),
            uploads_rejected: false,
            downloads_paused: false,
        })
    })
}

/// Register a new transfer. Returns the entry for the caller to update progress.
pub fn register(
    id: String,
    filename: String,
    direction: TransferDirection,
    network: TransferNetwork,
    total_bytes: u64,
    peer_name: Option<String>,
    file_id: Option<String>,
) -> Arc<TransferEntry> {
    let now = Instant::now();
    let epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let entry = Arc::new(TransferEntry {
        id: id.clone(),
        filename,
        direction,
        peer_name,
        started_at: now,
        started_at_epoch: epoch,
        tracker: ProgressTracker::new(total_bytes),
        network: AtomicU8::new(network as u8),
        state: AtomicU8::new(TransferState::Active as u8),
        completed_at_epoch: AtomicU64::new(0),
        error: Mutex::new(None),
        file_id,
        range_count: AtomicU64::new(0),
        served_bytes: AtomicU64::new(0),
        min_range_start: AtomicU64::new(u64::MAX),
        save_path: Mutex::new(None),
        peer_ip: Mutex::new(None),
        total_files: AtomicU64::new(0),
        session_total_bytes: AtomicU64::new(0),
        progress_task: Mutex::new(None),
    });

    // Scope ristretto per il lock del registry: emit evento e
    // service_lifecycle avvengono DOPO il drop, simmetrico a
    // maybe_exit_transfer_mode. Protegge contro deadlock futuri se gli
    // helper del service_lifecycle dovessero toccare il registry.
    {
        let mut reg = registry().lock().unwrap();
        reg.active.insert(id, entry.clone());
        // Sweeper periodico: avviato alla transizione vuoto→non-vuoto.
        // Lo swap del flag avviene sotto il lock del registry, simmetrico
        // al reset nel task (anch'esso sotto lock) — niente race in cui un
        // transfer attivo resta senza sweeper.
        if !SWEEPER_ACTIVE.swap(true, Ordering::SeqCst) {
            spawn_stale_sweeper();
        }
    }

    // Emetti evento TransferStarted
    let dir_str = direction.as_str();
    let net_str = network.as_str();
    crate::event_bus::emit(crate::event_bus::DropLinkEvent::TransferStarted {
        id: entry.id.clone(),
        filename: entry.filename.clone(),
        direction: dir_str.into(),
        total_bytes,
        peer_name: entry.peer_name.clone().unwrap_or_default(),
        network: net_str.into(),
        total_files: None,
        session_total_bytes: None,
    });

    crate::transfer_session::on_changed(false);

    // Service lifecycle: spegni i servizi collaterali non necessari a
    // questo canale. Idempotente: per transfer concorrenti (non dovrebbe
    // succedere per constraint UI) solo il primo registrato attiva il
    // mode.
    if let Some(ch) = crate::service_lifecycle::TransferChannel::from_network(network) {
        crate::service_lifecycle::try_enter_transfer_mode(ch);
    }

    entry
}

static MODE_HOLDS: AtomicU64 = AtomicU64::new(0);

/// Tiene il transfer mode tra un file e l'altro della stessa richiesta: senza,
/// ogni parte di un upload multipart spegne e riaccende i servizi.
pub struct ModeHold(());

pub fn hold_transfer_mode() -> ModeHold {
    MODE_HOLDS.fetch_add(1, Ordering::SeqCst);
    ModeHold(())
}

impl Drop for ModeHold {
    fn drop(&mut self) {
        MODE_HOLDS.fetch_sub(1, Ordering::SeqCst);
        maybe_exit_transfer_mode();
    }
}

/// Finestre di ripresa aperte da un invio caduto: (id, file_id, vicino, hold).
/// Il vicino è l'IP del pull LAN o il node id del link remoto.
static RESUME_HOLDS: Mutex<Vec<(u64, String, String, ModeHold)>> = Mutex::new(Vec::new());
static RESUME_SEQ: AtomicU64 = AtomicU64::new(0);

/// Tiene aperta la sessione per `grace` in attesa del pull che riprende `file_id`.
/// La chiude prima la ripresa stessa (`supersede_sending`) o `release_resume_holds`.
pub fn hold_for_resume(file_id: &str, peer: &str, grace: std::time::Duration) {
    let id = RESUME_SEQ.fetch_add(1, Ordering::SeqCst);
    RESUME_HOLDS.lock().unwrap().push((id, file_id.to_string(), peer.to_string(), hold_transfer_mode()));
    tokio::spawn(async move {
        tokio::time::sleep(grace).await;
        drop_resume_holds(|h| h.0 == id);
    });
}

/// Chiude tutte le finestre di ripresa e la sessione che tenevano aperta: il ritorno
/// alla home o un invio nuovo non aspettano più la ripresa del pull caduto (BUG-35).
pub fn release_resume_holds() {
    if drop_resume_holds(|_| true) {
        crate::transfer_session::close_now();
    }
}

fn drop_resume_holds(f: impl Fn(&(u64, String, String, ModeHold)) -> bool) -> bool {
    // I ModeHold si rilasciano fuori dal lock: il drop richiama la sessione.
    let gone: Vec<_> = {
        let mut v = RESUME_HOLDS.lock().unwrap();
        let (gone, keep) = std::mem::take(&mut *v).into_iter().partition(|h| f(h));
        *v = keep;
        gone
    };
    !gone.is_empty()
}

/// Nessun trasferimento attivo e nessun `ModeHold`.
pub fn is_idle() -> bool {
    registry().lock().unwrap().active.is_empty() && MODE_HOLDS.load(Ordering::SeqCst) == 0
}

/// Se non ci sono più transfer attivi in registry, esce dal transfer mode.
/// Chiamato dai path terminali (complete/fail/cancel).
fn maybe_exit_transfer_mode() {
    let idle = is_idle();
    crate::transfer_session::on_changed(idle);
    if idle {
        crate::service_lifecycle::try_exit_transfer_mode();
    }
}

/// Spawn a background task that emits `TransferProgress` every second.
///
/// Matches the QUIC direct-send pattern (zero emits in the hot path): the data
/// loop updates only `bytes_transferred`/`speed_bps`/`eta_secs` in the tracker;
/// this reporter reads them at 1 Hz and pushes events to the UI.
///
/// - Emits an immediate snapshot before the first tick so the UI sees activity
///   within milliseconds instead of waiting up to 1 s.
/// - Exits when `entry.state != Active` (Completed/Failed/Cancelled).
/// - Caller should store the `JoinHandle` in `entry.progress_task` so
///   `complete()` can abort it and prevent a late progress event following the
///   terminal TransferCompleted/Failed event.
pub fn spawn_progress_reporter(
    transfer_id: String,
    entry: Arc<TransferEntry>,
    total_bytes: u64,
    started_at: Instant,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        use std::sync::atomic::Ordering::Relaxed;

        // Emit an initial zero-progress snapshot so the UI renders immediately
        // without waiting 1 s for the first interval tick.
        crate::event_bus::emit(crate::event_bus::DropLinkEvent::TransferProgress {
            id: transfer_id.clone(),
            bytes_transferred: 0,
            total_bytes,
            speed_bps: 0,
            eta_secs: 0,
            elapsed_secs: 0.0,
            network: entry.network_str().into(),
            direction: entry.direction.as_str().into(),
            filename: entry.filename.clone(),
            peer_name: entry.peer_name_str(),
        });

        let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // First tick fires immediately — burn it so the first emitted event
        // after the initial snapshot is ~1 s later, not back-to-back.
        interval.tick().await;
        loop {
            interval.tick().await;
            let state = TransferState::from_u8(entry.state.load(Relaxed));
            if state != TransferState::Active {
                break;
            }
            let transferred = entry.tracker.bytes_transferred.load(Relaxed);
            let speed = entry.tracker.speed_bps.load(Relaxed);
            let eta_raw = entry.tracker.eta_secs.load(Relaxed);
            let elapsed = started_at.elapsed().as_secs_f64();
            crate::event_bus::emit(crate::event_bus::DropLinkEvent::TransferProgress {
                id: transfer_id.clone(),
                bytes_transferred: transferred,
                total_bytes,
                speed_bps: speed,
                eta_secs: if eta_raw == u64::MAX { 0 } else { eta_raw },
                elapsed_secs: elapsed,
                network: entry.network_str().into(),
                direction: entry.direction.as_str().into(),
                filename: entry.filename.clone(),
                peer_name: entry.peer_name_str(),
            });
        }
    })
}

/// Set multi-file session metadata for a browser upload transfer.
/// Called by upload_raw handler when X-Total-Files / X-Session-Total-Bytes headers are present.
pub fn set_multifile_session(id: &str, total_files: u64, session_total_bytes: u64) {
    let reg = registry().lock().unwrap();
    if let Some(entry) = reg.active.get(id) {
        // Early-exit: values are constant across all files in a session — only store once.
        if entry.total_files.load(Ordering::Relaxed) == 0 {
            entry.total_files.store(total_files, Ordering::Relaxed);
            entry.session_total_bytes.store(session_total_bytes, Ordering::Relaxed);
        }
    } else {
        tracing::warn!("[Transfer] set_multifile_session: transfer {} not found in active registry", id);
    }
}

/// Mark a transfer as completed/failed/cancelled and move to completed ring buffer.
/// Set the final save path on disk for a transfer (call before `complete()`).
pub fn set_save_path(id: &str, path: String) {
    let reg = registry().lock().unwrap();
    if let Some(entry) = reg.active.get(id) {
        if let Ok(mut guard) = entry.save_path.lock() {
            *guard = Some(path);
        }
    }
}

pub fn complete(id: &str, state: TransferState, error: Option<String>) {
    // Scope ristretto per il lock: finalizza l'entry e mantieni il
    // guard attivo il minimo necessario. maybe_exit_transfer_mode viene
    // chiamato dopo il drop.
    {
        let mut reg = registry().lock().unwrap();
        if let Some(entry) = reg.active.remove(id) {
            entry.state.store(state as u8, Ordering::Relaxed);
            // Abort the 1 Hz progress reporter (if any) so no late TransferProgress
            // arrives after the terminal TransferCompleted/Failed event.
            if let Ok(mut guard) = entry.progress_task.lock() {
                if let Some(handle) = guard.take() {
                    handle.abort();
                }
            }
            let epoch = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            entry.completed_at_epoch.store(epoch, Ordering::Relaxed);
            if let Some(err) = error {
                if let Ok(mut guard) = entry.error.lock() {
                    *guard = Some(err);
                }
            }

            // Emetti evento di completamento
            match state {
                TransferState::Completed => {
                    let bytes = entry.tracker.bytes_transferred.load(Ordering::Relaxed);
                    crate::event_bus::emit(crate::event_bus::DropLinkEvent::TransferCompleted {
                        id: id.to_string(),
                        filename: entry.filename.clone(),
                        bytes_transferred: bytes,
                        direction: entry.direction.as_str().into(),
                        peer_name: entry.peer_name_str(),
                    });
                }
                // Il pull-send superato dalla ripresa non ha un esito proprio: conta la ripresa.
                TransferState::Failed | TransferState::Cancelled
                    if entry.error.lock().ok().and_then(|g| g.clone()).as_deref() != Some(SUPERSEDED_MSG) =>
                {
                    let err_msg = entry.error.lock().ok()
                        .and_then(|g| g.clone())
                        .unwrap_or_else(|| format!("{:?}", state));
                    crate::event_bus::emit(crate::event_bus::DropLinkEvent::TransferFailed {
                        id: id.to_string(),
                        reason: failure_reason(state, &err_msg).into(),
                        error: err_msg,
                        direction: entry.direction.as_str().into(),
                        filename: entry.filename.clone(),
                        peer_name: entry.peer_name_str(),
                    });
                }
                _ => {}
            }

            let info = entry.snapshot();
            if reg.completed.len() >= MAX_COMPLETED {
                reg.completed.pop_front();
            }
            reg.completed.push_back(info);
        }
    }

    // Dopo il drop del lock: se il registry è vuoto, esci dal transfer mode.
    maybe_exit_transfer_mode();
}

/// Un nuovo pull dello stesso file chiude il pull-send che serviva ancora la connessione
/// caduta: senza, il mittente resta al 100 % finché quinn non la chiude per inattività.
/// Il motivo `superseded` lo distingue dall'annullamento dell'utente. Solo l'invio allo
/// stesso vicino (`peer_ip`): lo stesso file scaricato da un altro dispositivo resta.
/// Restituisce un hold che il chiamante tiene fino alla registrazione del pull nuovo:
/// tolti il pull vecchio e la sua finestra, il transfer mode non deve uscire e rientrare.
#[must_use]
pub fn supersede_sending(file_id: &str, peer_ip: std::net::IpAddr) -> ModeHold {
    let hold = resume_arrived(file_id, &peer_ip.to_string());
    let ids: Vec<(String, Arc<TransferEntry>)> = {
        let reg = registry().lock().unwrap();
        reg.active.values()
            .filter(|e| {
                e.file_id.as_deref() == Some(file_id)
                    && e.direction == TransferDirection::Sending
                    && *e.peer_ip.lock().unwrap() == Some(peer_ip)
            })
            .map(|e| (e.id.clone(), e.clone()))
            .collect()
    };
    for (id, entry) in ids {
        complete(&id, TransferState::Cancelled, Some(SUPERSEDED_MSG.into()));
        // Il flusso vecchio lo chiude `stream_file_to_quic`, che vede il flag.
        entry.tracker.cancelled.store(true, Ordering::Relaxed);
    }
    hold
}

/// La ripresa è arrivata: la finestra dell'invio caduto non serve più (BUG-32).
/// L'hold restituito tiene il transfer mode fino alla registrazione dell'invio nuovo.
#[must_use]
pub fn resume_arrived(file_id: &str, peer: &str) -> ModeHold {
    let hold = hold_transfer_mode();
    drop_resume_holds(|h| h.1 == file_id && h.2 == peer);
    hold
}

/// Look up an active transfer by file_id. Returns (transfer_id, entry) if found.
pub fn find_by_file_id(file_id: &str) -> Option<(String, Arc<TransferEntry>)> {
    let reg = registry().lock().unwrap();
    for entry in reg.active.values() {
        if entry.file_id.as_deref() == Some(file_id) {
            return Some((entry.id.clone(), entry.clone()));
        }
    }
    None
}

/// Increment the ref-count of range connections attached to a transfer.
/// When the last range disconnects (detach returns 0), the caller completes the transfer.
pub fn attach_range(id: &str) {
    let reg = registry().lock().unwrap();
    if let Some(entry) = reg.active.get(id) {
        entry.range_count.fetch_add(1, Ordering::Relaxed);
    }
}

/// Decrement the range ref-count. Returns the new count.
pub fn detach_range(id: &str) -> u64 {
    let reg = registry().lock().unwrap();
    if let Some(entry) = reg.active.get(id) {
        entry.range_count.fetch_sub(1, Ordering::Relaxed) - 1
    } else {
        0
    }
}

/// Cancel a transfer by setting the cancelled flag.
pub fn cancel(id: &str) {
    let reg = registry().lock().unwrap();
    if let Some(entry) = reg.active.get(id) {
        entry.tracker.cancelled.store(true, Ordering::Relaxed);
    }
}

/// Get a reference to an active transfer entry (for external progress updates).
pub fn get_entry(id: &str) -> Option<Arc<TransferEntry>> {
    let reg = registry().lock().unwrap();
    reg.active.get(id).cloned()
}

/// Guard: al più uno stale sweeper attivo. Letto/scritto sotto il lock del registry.
/// Cresce a ogni `cancel_all`: un download in blocco che lo vede cambiare si ferma.
static CANCEL_EPOCH: AtomicU64 = AtomicU64::new(0);
pub fn cancel_epoch() -> u64 { CANCEL_EPOCH.load(Ordering::Relaxed) }

static SWEEPER_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Task periodico che marca Failed i transfer senza progresso da 30 s.
/// Avviato da `register()` quando il registry passa da vuoto a non-vuoto;
/// termina quando il registry torna vuoto. Senza di esso un transfer appeso
/// (es. upload HTTP su TCP half-open, server.rs non ha read-timeout) terrebbe
/// service_lifecycle in transfer mode per sempre (mDNS/heartbeat spenti):
/// `sweep_stale` girava solo dentro `snapshot()`, che le UI event-driven
/// non pollano più.
fn spawn_stale_sweeper() {
    crate::state::get_runtime().spawn(async {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(10));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        interval.tick().await; // il primo tick è immediato — bruciato
        loop {
            interval.tick().await;
            sweep_stale(STALE_SECS);
            let reg = registry().lock().unwrap();
            if reg.active.is_empty() {
                // Reset sotto il lock: register() fa insert+swap sotto lo
                // stesso lock, quindi nessun transfer può sfuggire al sweeper.
                SWEEPER_ACTIVE.store(false, Ordering::SeqCst);
                break;
            }
        }
    });
}

/// Oltre l'idle timeout QUIC (25 s) più i retry del pull: con 30 s il pull
/// veniva segnato fallito mentre riprendeva e completava il file (I2).
const STALE_SECS: u64 = 60;

/// Oltre questo intervallo fra due sweep (che ne fanno uno ogni 10 s) il processo era sospeso:
/// iOS congela l'app a schermo bloccato. Il tempo da fermo non conta come «nessun progresso»,
/// altrimenti allo sblocco lo sweep fa fallire il pull che sta riprendendo (BUG-42).
const SUSPEND_GAP_SECS: u64 = 30;
/// (ultimo sweep, fine dell'ultima sospensione vista).
static SWEEP_CLOCK: Mutex<(Option<Instant>, Option<Instant>)> = Mutex::new((None, None));

/// Sweep stale active transfers: if no progress for `stale_secs` seconds, mark as failed.
/// Called periodically by the stale sweeper task (see `spawn_stale_sweeper`).
pub fn sweep_stale(stale_secs: u64) {
    sweep_stale_at(Instant::now(), stale_secs);
}

fn sweep_stale_at(now: Instant, stale_secs: u64) {
    let resumed_at = {
        let mut c = SWEEP_CLOCK.lock().unwrap();
        if c.0.is_some_and(|t| now.saturating_duration_since(t).as_secs() > SUSPEND_GAP_SECS) {
            c.1 = Some(now);
        }
        c.0 = Some(c.0.map_or(now, |t| t.max(now)));
        c.1
    };
    let mut to_fail: Vec<String> = Vec::new();
    {
        let reg = registry().lock().unwrap();
        for entry in reg.active.values() {
            let last_nanos = entry.tracker.last_sample_time_nanos.load(Ordering::Relaxed);
            let last_update = if last_nanos > 0 {
                entry.started_at + std::time::Duration::from_nanos(last_nanos)
            } else {
                entry.started_at
            };
            let last_update = resumed_at.map_or(last_update, |r| last_update.max(r));
            if now.saturating_duration_since(last_update).as_secs() >= stale_secs {
                to_fail.push(entry.id.clone());
            }
        }
    }
    for id in to_fail {
        tracing::warn!("[DropLink] Transfer stale, marking as failed: {}", id);
        complete(&id, TransferState::Failed, Some("Connessione interrotta (nessun progresso)".into()));
    }
}

/// Cancel ALL active transfers, reject their file_ids, and block new uploads.
/// Called when the user presses "Annulla" in the macOS UI.
pub fn cancel_all() {
    let ids = {
        let mut reg = registry().lock().unwrap();
        let ids: Vec<String> = reg.active.keys().cloned().collect();
        // Collect file_ids first to avoid borrow conflict
        let fids: Vec<String> = reg.active.values()
            .filter_map(|entry| {
                entry.tracker.cancelled.store(true, Ordering::Relaxed);
                entry.file_id.clone()
            })
            .collect();
        for fid in fids {
            reg.rejected_file_ids.insert(fid);
        }
        reg.uploads_rejected = true;
        CANCEL_EPOCH.fetch_add(1, Ordering::Relaxed);
        ids
    };

    // Complete them outside the lock (complete() takes the lock itself)
    for id in ids {
        complete(&id, TransferState::Cancelled, Some(CANCEL_LOCAL_MSG.into()));
    }
}

/// Check if a file_id has been rejected (user cancelled download).
pub fn is_download_rejected(file_id: &str) -> bool {
    let reg = registry().lock().unwrap();
    reg.rejected_file_ids.contains(file_id)
}

/// Check if uploads are currently rejected (user cancelled receiving).
pub fn are_uploads_rejected() -> bool {
    let reg = registry().lock().unwrap();
    reg.uploads_rejected
}

/// Clear all rejection flags. Called when starting a new share or enabling receiving.
pub fn clear_rejections() {
    let mut reg = registry().lock().unwrap();
    reg.rejected_file_ids.clear();
    reg.uploads_rejected = false;
    reg.downloads_paused = false;
}

/// Svuota il buffer dei trasferimenti completati. Chiamata all'inizio di
/// una nuova sessione di share/receive per evitare che il poll ri-attivi
/// trasferimenti terminali della sessione precedente.
pub fn clear_completed() {
    let mut reg = registry().lock().unwrap();
    reg.completed.clear();
}

/// Pause LAN downloads (mutual exclusion: remote download in progress).
pub fn pause_downloads() {
    let mut reg = registry().lock().unwrap();
    reg.downloads_paused = true;
}

/// Resume LAN downloads.
pub fn resume_downloads() {
    let mut reg = registry().lock().unwrap();
    reg.downloads_paused = false;
}

/// Check if LAN downloads are paused.
pub fn are_downloads_paused() -> bool {
    let reg = registry().lock().unwrap();
    reg.downloads_paused
}

/// Snapshot all transfers (active + recent completed).
/// Also sweeps stale transfers (no progress for STALE_SECS) before snapshot.
pub fn snapshot() -> Vec<TransferInfo> {
    {
        let reg = registry().lock().unwrap();
        if !reg.active.is_empty() {
            drop(reg);
            sweep_stale(STALE_SECS);
        }
    }
    let reg = registry().lock().unwrap();
    let mut result: Vec<TransferInfo> = reg.active.values().map(|e| e.snapshot()).collect();
    result.extend(reg.completed.iter().cloned());
    result
}

/// Snapshot only active transfers matching the given filters.
pub fn snapshot_active_filtered(
    direction: Option<TransferDirection>,
    network: Option<TransferNetwork>,
) -> Vec<TransferInfo> {
    let reg = registry().lock().unwrap();
    reg.active
        .values()
        .filter(|e| {
            if let Some(d) = direction {
                if e.direction != d {
                    return false;
                }
            }
            if let Some(n) = network {
                if TransferNetwork::from_u8(e.network.load(Ordering::Relaxed)) != n {
                    return false;
                }
            }
            true
        })
        .map(|e| e.snapshot())
        .collect()
}

/// Cancel all active transfers matching the given direction.
pub fn cancel_by_direction(direction: TransferDirection) {
    let ids: Vec<String> = {
        let reg = registry().lock().unwrap();
        reg.active
            .values()
            .filter(|e| e.direction == direction)
            .map(|e| {
                e.tracker.cancelled.store(true, Ordering::Relaxed);
                e.id.clone()
            })
            .collect()
    };
    for id in ids {
        complete(&id, TransferState::Cancelled, Some(CANCEL_LOCAL_MSG.into()));
    }
}

/// Returns the number of active Sending transfers (i.e. downloads in progress from our side).
/// Lock-free path: uses the sync Mutex directly, safe to call from any thread.
pub fn active_sending_count() -> usize {
    let reg = registry().lock().unwrap();
    reg.active
        .values()
        .filter(|e| e.direction == TransferDirection::Sending)
        .count()
}

// ─── User-Agent parsing ──────────────────────────────────────────

pub fn parse_browser_name(ua: &str) -> &'static str {
    if ua.contains("DropLink") {
        return "DropLink";
    }
    // Order matters: Edge contains "Chrome", Chrome contains "Safari"
    if ua.contains("Edg/") || ua.contains("Edge/") {
        return "Edge";
    }
    if ua.contains("Firefox/") {
        return "Firefox";
    }
    if ua.contains("Chrome/") || ua.contains("CriOS/") {
        return "Chrome";
    }
    if ua.contains("Safari/") {
        return "Safari";
    }
    "Browser"
}

// ─── TransferSession (lifecycle + progress reporter) ─────────────

/// High-level handle for a transfer's lifecycle.
///
/// Encapsulates registration, periodic progress reporting (1/sec),
/// and completion/failure/cancel events. Drop aborts the progress
/// reporter as a safety net.
pub struct TransferSession {
    pub transfer_id: String,
    pub entry: Arc<TransferEntry>,
    pub started_at: Instant,
    pub total_bytes: u64,
    progress_task: Option<tokio::task::JoinHandle<()>>,
}

impl TransferSession {
    /// Register a new transfer and spawn a 1 Hz progress reporter.
    pub fn new(
        transfer_id: String,
        filename: String,
        direction: TransferDirection,
        network: TransferNetwork,
        total_bytes: u64,
        peer_name: Option<String>,
        file_id: Option<String>,
    ) -> Self {
        let entry = register(
            transfer_id.clone(),
            filename.clone(),
            direction,
            network,
            total_bytes,
            peer_name,
            file_id,
        );
        let started_at = entry.started_at;

        let progress_task = Self::spawn_progress_reporter(
            transfer_id.clone(),
            entry.clone(),
            total_bytes,
            started_at,
        );

        Self {
            transfer_id,
            entry,
            started_at,
            total_bytes,
            progress_task: Some(progress_task),
        }
    }

    /// Spawns a background task that emits `TransferProgress` every second.
    /// Automatically stops when the transfer leaves `Active` state.
    ///
    /// Thin wrapper around the module-level `spawn_progress_reporter` so
    /// the HTTP download path in `server.rs` can reuse the same implementation.
    fn spawn_progress_reporter(
        transfer_id: String,
        entry: Arc<TransferEntry>,
        total_bytes: u64,
        started_at: Instant,
    ) -> tokio::task::JoinHandle<()> {
        spawn_progress_reporter(transfer_id, entry, total_bytes, started_at)
    }

    fn stop_progress(&mut self) {
        if let Some(task) = self.progress_task.take() {
            task.abort();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.entry.tracker.cancelled.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Complete the transfer successfully.
    /// Emits a final 100% progress event, then calls `complete(Completed)`.
    /// NOTE: `complete()` already emits `TransferCompleted` via event_bus.
    pub fn complete_ok(mut self) {
        self.stop_progress();
        // Già chiuso altrove (es. dallo stale sweep): un progress al 100% su un id chiuso
        // le app lo leggono come trasferimento attivo, e iOS ci apriva una Live Activity mai chiusa.
        if get_entry(&self.transfer_id).is_none() {
            return;
        }

        // Final 100% progress snap so the UI can settle before the Completed event.
        let speed = self.entry.tracker.speed_bps.load(std::sync::atomic::Ordering::Relaxed);
        let elapsed = self.started_at.elapsed().as_secs_f64();
        crate::event_bus::emit(crate::event_bus::DropLinkEvent::TransferProgress {
            id: self.transfer_id.clone(),
            bytes_transferred: self.total_bytes,
            total_bytes: self.total_bytes,
            speed_bps: speed,
            eta_secs: 0,
            elapsed_secs: elapsed,
            network: self.entry.network_str().into(),
            direction: self.entry.direction.as_str().into(),
            filename: self.entry.filename.clone(),
            peer_name: self.entry.peer_name_str(),
        });

        complete(&self.transfer_id, TransferState::Completed, None);
    }

    /// Mark the transfer as cancelled.
    /// NOTE: `complete()` already emits `TransferFailed` via event_bus.
    pub fn complete_cancelled(mut self, reason: &str) {
        self.stop_progress();
        complete(
            &self.transfer_id,
            TransferState::Cancelled,
            Some(reason.into()),
        );
    }

    /// Mark the transfer as failed.
    /// NOTE: `complete()` already emits `TransferFailed` via event_bus.
    pub fn complete_failed(mut self, error: String) {
        self.stop_progress();
        complete(
            &self.transfer_id,
            TransferState::Failed,
            Some(error),
        );
    }

    /// Set the final save path (call before complete_ok for receiver transfers).
    pub fn set_save_path(&self, path: String) {
        set_save_path(&self.transfer_id, path);
    }
}

impl Drop for TransferSession {
    fn drop(&mut self) {
        // Safety net: abort the progress reporter if not already stopped.
        if let Some(task) = self.progress_task.take() {
            task.abort();
        }
    }
}

// ─── Tests ───────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #[tokio::test]
    #[allow(clippy::await_holding_lock)] // tiene il transfer mode: serializzato con gli altri test
    async fn la_ripresa_chiude_la_sua_finestra_e_lascia_le_altre() {
        use super::*;
        let _g = crate::service_lifecycle::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (a, b): (std::net::IpAddr, std::net::IpAddr) = ("10.0.0.1".parse().unwrap(), "10.0.0.2".parse().unwrap());
        let fid = format!("test-grace-{}", uuid::Uuid::new_v4());
        let open = |ip: std::net::IpAddr| RESUME_HOLDS.lock().unwrap().iter().any(|h| h.1 == fid && h.2 == ip.to_string());
        let long = std::time::Duration::from_secs(600);
        hold_for_resume(&fid, &a.to_string(), long);
        let base = MODE_HOLDS.load(Ordering::SeqCst);
        let resume = supersede_sending(&fid, a);
        assert!(!open(a), "la ripresa dallo stesso vicino chiude la finestra");
        assert_eq!(MODE_HOLDS.load(Ordering::SeqCst), base, "fino alla registrazione del pull nuovo il transfer mode non esce");
        drop(resume);
        hold_for_resume(&fid, &b.to_string(), long);
        let _ = supersede_sending(&fid, a);
        assert!(open(b), "la finestra di un altro vicino resta");
        hold_for_resume(&fid, &a.to_string(), std::time::Duration::from_millis(50));
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert!(!open(a), "la finestra scade da sola");
        release_resume_holds();
        assert!(!open(b), "il ritorno alla home o un invio nuovo chiudono tutte le finestre");
    }

    #[test]
    fn la_ripresa_supera_solo_l_invio_allo_stesso_vicino() {
        use super::*;
        // Registra invii LAN: entra nel transfer mode globale come i test di service_lifecycle.
        let _g = crate::service_lifecycle::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (a, b): (std::net::IpAddr, std::net::IpAddr) = ("10.0.0.1".parse().unwrap(), "10.0.0.2".parse().unwrap());
        let fid = format!("test-supersede-{}", uuid::Uuid::new_v4());
        for (id, ip) in [("sup-a", a), ("sup-b", b)] {
            let e = register(format!("{id}-{fid}"), "f.bin".into(), TransferDirection::Sending,
                TransferNetwork::Lan, 10, None, Some(fid.clone()));
            *e.peer_ip.lock().unwrap() = Some(ip);
        }
        let _ = supersede_sending(&fid, a);
        let active = |id: &str| registry().lock().unwrap().active.contains_key(&format!("{id}-{fid}"));
        assert!(!active("sup-a"));
        assert!(active("sup-b"));
        complete(&format!("sup-b-{fid}"), TransferState::Completed, None);
    }

    #[test]
    fn failure_reason_values() {
        use super::{failure_reason as r, TransferState::*, *};
        assert_eq!(r(Cancelled, CANCEL_LOCAL_MSG), "cancelled_by_user");
        assert_eq!(r(Cancelled, "Trasferimento annullato"), "cancelled_by_user");
        assert_eq!(r(Cancelled, CANCEL_BY_SENDER_MSG), "cancelled_by_sender");
        assert_eq!(r(Cancelled, CANCEL_BY_RECEIVER_MSG), "cancelled_by_receiver");
        assert_eq!(r(Failed, "Connessione interrotta (nessun progresso)"), "connection_lost");
        assert_eq!(r(Failed, "Errore scrittura disco"), "error");
    }

    #[test]
    fn failure_reason_coded() {
        use super::{failure_reason as r, TransferState::*, *};
        assert_eq!(r(Failed, &coded(DISK_FULL, "copy_buf: no space")), DISK_FULL);
        assert_eq!(r(Failed, &coded(WRITE_FAILED, "create failed")), WRITE_FAILED);
        assert_eq!(r(Failed, &coded(FILE_UNAVAILABLE, "pull: remote error")), FILE_UNAVAILABLE);
        assert_eq!(r(Failed, &coded(PEER_UNREACHABLE, "last error")), PEER_UNREACHABLE);
        assert_eq!(r(Cancelled, SUPERSEDED_MSG), SUPERSEDED);
        assert_eq!(r(Failed, &coded(INCOMPLETE, "got 1/2 bytes")), INCOMPLETE);
        assert_eq!(r(Failed, &coded(CONNECTION_LOST, "pull QUIC connect")), CONNECTION_LOST);
        assert_eq!(r(Failed, "codice_ignoto: dettaglio"), ERROR);
    }

    #[test]
    fn write_error_code_storage_full() {
        use super::*;
        let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
        let other = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_eq!(write_error_code(&full), DISK_FULL);
        assert_eq!(write_error_code(&other), WRITE_FAILED);
    }

    use super::*;
    use std::time::Duration;

    #[test]
    fn test_ewma_speed_calculation() {
        let tracker = ProgressTracker::new(1_000_000);
        let base = Instant::now();

        // Simulate 500KB transferred over 1 second
        let now = base + Duration::from_secs(1);
        tracker.update(500_000, now, base);

        let speed = tracker.speed_bps.load(Ordering::Relaxed);
        assert!(speed > 0, "Speed should be > 0, got {}", speed);
        // First sample: speed = instant_bps (since prev was 0)
        assert!(speed > 400_000 && speed < 600_000, "Speed ~500KB/s, got {}", speed);

        // Second sample: 1MB total over 2 seconds
        let now2 = base + Duration::from_secs(2);
        tracker.update(1_000_000, now2, base);

        let speed2 = tracker.speed_bps.load(Ordering::Relaxed);
        assert!(speed2 > 0, "Speed2 should be > 0, got {}", speed2);

        // ETA should be 0 since we reached total
        let eta = tracker.eta_secs.load(Ordering::Relaxed);
        assert_eq!(eta, 0, "ETA should be 0 at completion, got {}", eta);
    }

    #[test]
    fn test_registry_lifecycle() {
        // Serializza con i test che osservano il registry globale e il flag
        // TRANSFER_MODE (register(Lan) lo flippa): senza lock il transfer
        // attivo "test-1" fa fallire maybe_exit_transfer_mode altrove.
        let _guard = crate::service_lifecycle::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        let entry = register(
            "test-1".to_string(),
            "file.txt".to_string(),
            TransferDirection::Sending,
            TransferNetwork::Lan,
            1000,
            Some("Chrome".to_string()),
            None,
        );

        // Should be in active
        assert!(get_entry("test-1").is_some());

        // Update progress
        let base = entry.started_at;
        let now = Instant::now() + Duration::from_millis(300);
        entry.tracker.update(500, now, base);

        let infos = snapshot();
        let t = infos.iter().find(|i| i.id == "test-1").unwrap();
        assert_eq!(t.bytes_transferred, 500);
        assert_eq!(t.state, TransferState::Active);

        // Complete
        complete("test-1", TransferState::Completed, None);
        assert!(get_entry("test-1").is_none());

        // Should be in completed
        let infos = snapshot();
        let t = infos.iter().find(|i| i.id == "test-1").unwrap();
        assert_eq!(t.state, TransferState::Completed);
    }


    #[test]
    fn test_sweep_ignora_la_sospensione() {
        let _guard = crate::service_lifecycle::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let s = Duration::from_secs;
        let entry = register("sosp".into(), "f.bin".into(), TransferDirection::Receiving,
            TransferNetwork::Lan, 1000, None, None);
        let t0 = Instant::now();
        entry.tracker.update(450, t0, entry.started_at);
        sweep_stale_at(t0, 60);
        // App congelata 90 s: il primo sweep dopo lo sblocco non fa fallire il pull che riprende.
        sweep_stale_at(t0 + s(90), 60);
        sweep_stale_at(t0 + s(100), 60);
        assert!(get_entry("sosp").is_some());
        entry.tracker.update(1000, t0 + s(105), entry.started_at);
        complete("sosp", TransferState::Completed, None);
        let t = snapshot().into_iter().find(|i| i.id == "sosp").unwrap();
        assert_eq!(t.state, TransferState::Completed);

        // Controllo: senza sospensione, 60 s senza progresso fanno ancora fallire.
        let _ctrl = register("fermo".into(), "g.bin".into(), TransferDirection::Receiving,
            TransferNetwork::Lan, 1000, None, None);
        for k in 11..=14 { sweep_stale_at(t0 + s(10 * k), 60); }
        assert!(get_entry("fermo").is_some(), "50 s dopo la ripresa è ancora attivo");
        sweep_stale_at(t0 + s(150), 60);
        assert!(get_entry("fermo").is_none(), "60 s senza progresso: fallito");
    }

    #[test]
    fn test_parse_browser_name() {
        assert_eq!(parse_browser_name("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15"), "Safari");
        assert_eq!(parse_browser_name("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36"), "Chrome");
        assert_eq!(parse_browser_name("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36 Edg/120.0.0.0"), "Edge");
        assert_eq!(parse_browser_name("Mozilla/5.0 (X11; Linux x86_64; rv:109.0) Gecko/20100101 Firefox/119.0"), "Firefox");
        assert_eq!(parse_browser_name("DropLink/1.0"), "DropLink");
        assert_eq!(parse_browser_name("curl/7.88.1"), "Browser");
    }

    #[test]
    fn register_then_complete_triggers_lifecycle_transition() {
        use crate::service_lifecycle::{current_channel, try_exit_transfer_mode, TransferChannel, TEST_LOCK};

        // Serializza con i test del modulo service_lifecycle: entrambi
        // mutano il flag globale TRANSFER_MODE.
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        // Clean slate — altri test potrebbero aver lasciato flag attivo.
        try_exit_transfer_mode();
        assert_eq!(current_channel(), None);

        // In test build `try_enter_transfer_mode` NON chiama apply_shutdown_policy
        // (gate cfg(not(test))), quindi nessun side effect reale sui servizi.
        // Verifichiamo solo la transizione del flag.
        let entry = register(
            "test-lifecycle-id".to_string(),
            "file.txt".to_string(),
            TransferDirection::Sending,
            TransferNetwork::P2p,
            1000,
            Some("peer".to_string()),
            None,
        );
        assert_eq!(current_channel(), Some(TransferChannel::P2p));

        complete(&entry.id, TransferState::Completed, None);

        assert_eq!(current_channel(), None, "exit_transfer_mode dovrebbe aver resettato il flag");
    }
}
