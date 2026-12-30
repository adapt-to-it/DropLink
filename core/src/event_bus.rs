// core/src/event_bus.rs
// Event Bus — push di eventi dal core Rust verso le piattaforme (iOS, macOS, Windows).
// Elimina il polling: la UI registra un callback e riceve JSON per ogni evento.

use serde::Serialize;
use std::ffi::CString;
use std::os::raw::c_char;
use std::sync::{Mutex, OnceLock};

// ── Event Types ─────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct FilePreview {
    pub name: String,
    pub size: u64,
    pub mime: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", content = "data")]
pub enum DropLinkEvent {
    // ── Peer Lifecycle ──────────────────────────────────────
    #[serde(rename = "peer_added")]
    PeerAdded {
        id: String,
        name: String,
        display_name: String,
        ip: String,
        port: u16,
        os: String,
        status: String,
        version: String,
    },
    #[serde(rename = "peer_removed")]
    PeerRemoved { id: String },
    #[serde(rename = "peer_updated")]
    PeerUpdated {
        id: String,
        status: String,
        display_name: String,
    },

    // ── Transfer Request (AirDrop-style) ────────────────────
    #[serde(rename = "transfer_request")]
    TransferRequest {
        request_id: String,
        sender_name: String,
        sender_ip: String,
        sender_port: u16,
        files: Vec<FilePreview>,
    },
    #[serde(rename = "transfer_request_accepted")]
    TransferRequestAccepted { request_id: String },
    #[serde(rename = "transfer_request_rejected")]
    TransferRequestRejected { request_id: String },
    /// Nessuna decisione entro `state::REQUEST_TTL`, o peer irraggiungibile.
    #[serde(rename = "transfer_request_expired")]
    TransferRequestExpired { request_id: String },

    // ── Transfer Lifecycle ──────────────────────────────────
    #[serde(rename = "transfer_started")]
    TransferStarted {
        id: String,
        filename: String,
        direction: String,
        total_bytes: u64,
        peer_name: String,
        network: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        total_files: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        session_total_bytes: Option<u64>,
    },
    #[serde(rename = "transfer_progress")]
    TransferProgress {
        id: String,
        bytes_transferred: u64,
        total_bytes: u64,
        speed_bps: u64,
        eta_secs: u64,
        elapsed_secs: f64,
        /// "lan" | "p2p" | "relay" | "unknown" — canale del transfer, riletto
        /// dal registry a ogni emit così il badge UI cattura l'upgrade
        /// relay→p2p a metà transfer (REM-01). Campo additivo: le UI vecchie
        /// lo ignorano.
        network: String,
        /// FFI-07: contesto dal registry così i client non devono fare merge
        /// con transfer_started (campi additivi, vuoti se ignoti).
        /// direction: "sending" | "receiving" — stessi valori di transfer_started.
        direction: String,
        filename: String,
        peer_name: String,
    },
    #[serde(rename = "transfer_completed")]
    TransferCompleted {
        id: String,
        filename: String,
        bytes_transferred: u64,
        /// FFI-07: campi additivi, vuoti se ignoti.
        direction: String,
        peer_name: String,
    },
    #[serde(rename = "transfer_failed")]
    TransferFailed {
        id: String,
        /// `cancelled_by_user` | `cancelled_by_sender` | `cancelled_by_receiver`
        /// | `connection_lost` | `error`: le UI decidono su questo, non su `error`.
        reason: String,
        error: String,
        /// FFI-07: campi additivi, vuoti se ignoti.
        direction: String,
        filename: String,
        peer_name: String,
    },

    // ── Compression ─────────────────────────────────────────
    #[serde(rename = "compression_progress")]
    CompressionProgress {
        progress: f64,
        current_file: String,
        processed: usize,
        total: usize,
    },
    #[serde(rename = "compression_completed")]
    CompressionCompleted { file_id: String, url: String, file_path: String, size: u64 },
    #[serde(rename = "compression_failed")]
    CompressionFailed { error: String },

    // ── Receiving ───────────────────────────────────────────
    #[serde(rename = "file_received")]
    FileReceived {
        filename: String,
        size: u64,
        path: String,
    },

    // ── Service Lifecycle (shutdown services during transfer) ───
    #[serde(rename = "service_suspend_requested")]
    ServiceSuspendRequested {
        /// "lan" | "p2p" | "relay" — canale del transfer che ha scatenato la sospensione.
        channel: String,
    },
    #[serde(rename = "service_resume_requested")]
    ServiceResumeRequested,

    // ── Certificato LAN ─────────────────────────────────────
    /// Il nome `<ip>.<id>.<zone>` non risolve nell'IP LAN: il router blocca
    /// il DNS rebinding. Le app mostrano il link HTTP di ripiego.
    #[serde(rename = "lan_dns_blocked")]
    LanDnsBlocked { host: String },

    // ── Network Snapshot ────────────────────────────────────────
    #[serde(rename = "network_snapshot_changed")]
    NetworkSnapshotChanged(crate::network::NetworkSnapshot),
    #[serde(rename = "network_snapshot_computing")]
    NetworkSnapshotComputing { reason: crate::network::snapshot::ChangeReason },
    #[serde(rename = "network_snapshot_error")]
    NetworkSnapshotError { reason: String },

    // ── AP Isolation (verdetto unificato per il banner delle 4 UI) ──
    // Emesso SOLO quando (status, confidence) cambia rispetto allo snapshot
    // precedente, più replay dell'ultimo verdetto a ogni register_callback.
    // suggest_remote = isolated && confidence != low && internet_reachable:
    // la decisione "mostra il fallback remoto" vive nel core.
    #[serde(rename = "ap_isolation_changed")]
    ApIsolationChanged {
        status: crate::network::APisolationStatus,
        confidence: crate::network::Confidence,
        change_reason: crate::network::ChangeReason,
        suggest_remote: bool,
    },

    // ── Sessione di trasferimento (transfer_session) ────────────
    /// Stato aggregato dei trasferimenti in corso: le app lo disegnano così com'è
    /// (schermate, barra dei menu, Live Activity, notifica). Emesso all'inizio,
    /// alla fine di ogni file e a 1 Hz mentre la sessione è attiva.
    #[serde(rename = "transfer_session_state")]
    TransferSessionState {
        /// `active` | `finished`.
        phase: String,
        /// `sending` | `receiving`, del primo trasferimento della sessione.
        direction: String,
        peer_name: String,
        /// `lan` | `p2p` | `relay` | `unknown`, del trasferimento più recente.
        network: String,
        /// File in corso (con `finished`, l'ultimo).
        filename: String,
        files_done: u64,
        files_total: u64,
        bytes: u64,
        total_bytes: u64,
        /// Somma delle velocità dei trasferimenti attivi; 0 con `finished`.
        speed_bps: u64,
        /// 0 se ignoto o con `finished`.
        eta_secs: u64,
        elapsed_secs: f64,
        /// bytes / elapsed_secs.
        avg_speed_bps: u64,
        /// Con `finished`: `completed` | `partial` | `cancelled` | `failed`; altrimenti null.
        outcome: Option<String>,
        /// Con `finished` e outcome diverso da `completed`: `reason` del primo file non riuscito
        /// (vedi `transfer_failed`).
        reason: Option<String>,
        /// Messaggio d'errore dello stesso file (come `transfer_failed.error`), da mostrare.
        error: Option<String>,
        completed: u64,
        failed: u64,
        cancelled: u64,
        /// Secondi da cui i byte della sessione non avanzano, da `STALL_SECS` in su; altrimenti 0.
        /// Con un valore diverso da 0 velocità ed ETA sono 0: l'altro lato è fermo, la ripresa resta possibile.
        stalled_secs: u64,
    },

    // ── Link remoto della condivisione (api::remote_share) ──────
    /// Fase della card "remoto": la decide il core, le app la disegnano.
    #[serde(rename = "remote_share_state")]
    RemoteShareState {
        /// `off` | `connecting` | `preparing` | `active` | `reconnecting` | `lost` | `error`.
        /// `reconnecting`: il link attivo è caduto e il core lo ricollega da solo.
        /// `lost`: tentativi esauriti, serve `remote_manual_reconnect`.
        phase: String,
        /// Tentativo in corso (1..=max_attempts) in `connecting` e `reconnecting`,
        /// 0 appena il link cade; altrimenti 0.
        attempt: u8,
        max_attempts: u8,
        /// Con `active`, `reconnecting` e `lost`: codice di 6 caratteri e link pubblico.
        code: Option<String>,
        url: Option<String>,
        /// Con `active`: true se la riconnessione ha dato un codice nuovo.
        renewed: bool,
        /// Con `error`: `relay_unreachable` | `network` | `no_files` | `connection`
        /// | `closed_by_local_transfer` | `too_many_files` | `relay_busy` | `rate_limited`.
        /// Le app traducono il codice in testo.
        error: Option<String>,
    },

    // ── Ricezione da codice o link (api::remote_receive) ────────
    /// Fase della ricezione da codice: la decide il core, le app la disegnano.
    #[serde(rename = "remote_receive_state")]
    RemoteReceiveState {
        /// `off` | `resolving` | `password` | `downloading` | `done` | `error`.
        phase: String,
        /// Con `password`: `wrong_password` dopo una password errata.
        /// Con `error`: `invalid_code` | `not_found` | `gone` | `sender_mismatch`
        /// | `unsupported_version` | `rate_limited` | `relay_unreachable` | `network_error`
        /// | `invalid_response`, o un altro codice di error_code.rs.
        error: Option<String>,
        /// Da `downloading` in poi: codice dello share e tutti i suoi file, nell'ordine del relay.
        share_id: Option<String>,
        /// Origine del relay che ha risolto lo share, es. `https://share.droplnk.app`.
        relay: Option<String>,
        files: Vec<RemoteReceiveFile>,
        /// Con `downloading`: file di questo giro (tutti, o i falliti con `remote_receive_retry`).
        total: u32,
        /// Con `done`: ricevuti di tutti i giri della sessione, e falliti dell'ultimo.
        received: Vec<RemoteReceiveFile>,
        failed: Vec<RemoteReceiveFile>,
    },

    // ── Password obbligatoria (api::sharing) ────────────────────
    /// Emesso a ogni cambio di `set_require_password` o `set_share_password`.
    /// `locked`: obbligatoria e vuota. Il server LAN chiede una password che non esiste
    /// (download e pagina di caricamento chiusi) e il link remoto non parte.
    #[serde(rename = "share_password_state")]
    SharePasswordState { required: bool, locked: bool },

    // ── Invio a un vicino (api::peer_send) ──────────────────────
    /// Fase dell'invio a un vicino dopo la preparazione dei file: la decide il core.
    #[serde(rename = "peer_send_state")]
    PeerSendState {
        /// `sending` | `waiting` | `accepted` | `rejected` | `expired` | `failed` | `off`
        phase: String,
        /// Presente da `waiting` in poi.
        request_id: Option<String>,
        /// Nome del vicino passato da `peer_send_start`.
        peer_name: String,
        /// Con `failed`: `busy` | `unreachable`. Le app traducono il codice in testo.
        error: Option<String>,
    },

    // ── Appunti condivisi (clipboard.rs) ────────────────────────
    /// Fase dell'abbinamento in corso, su entrambi i dispositivi.
    #[serde(rename = "clipboard_pair_state")]
    ClipboardPairState {
        /// `code`: mostra `code` e chiedi conferma | `done` | `error`.
        phase: String,
        peer_name: String,
        /// Con `code`: 6 cifre, uguali sui due dispositivi.
        code: Option<String>,
        /// Con `error`: `not_ready` | `busy` | `rejected` | `cancelled` | `timeout` | `unreachable` | `unsupported`.
        error: Option<String>,
    },
    /// Esito di un invio, uno per dispositivo. `peer_name` vuoto: non è partito verso nessuno.
    #[serde(rename = "clipboard_sent")]
    ClipboardSent { peer_name: String, ok: bool },
    /// Solo app mobili: contenuto ricevuto, nel file `path`. L'app lo mette negli appunti.
    #[serde(rename = "clipboard_received")]
    ClipboardReceived {
        /// `text` | `png`.
        kind: String,
        path: String,
    },
}

// ── Callback Registration ───────────────────────────────────

/// Tipo del callback C: riceve un puntatore a stringa JSON UTF-8, null-terminated.
/// La piattaforma DEVE copiare la stringa se vuole tenerla — il puntatore è valido
/// solo per la durata della chiamata.
type EventCallback = unsafe extern "C" fn(*const c_char);

/// Hook di replay: viene invocato subito dopo `register_callback` per permettere
/// ai moduli che mantengono stato (es. peer_manager) di re-emettere un "snapshot"
/// degli eventi correnti verso il nuovo consumer. Risolve la race in cui la UI
/// si collega al bus eventi dopo che il core ha già scoperto dei peer.
///
/// Il hook viene registrato una volta a livello di modulo (non per-callback) e
/// non deve tenere lock durante l'invocazione dell'`emit` per evitare deadlock:
/// tipicamente clona uno snapshot sotto lock e poi emette fuori dal lock.
/// File di `RemoteReceiveState`. `path` solo tra i ricevuti.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RemoteReceiveFile {
    /// Id del file sul relay.
    pub id: String,
    pub name: String,
    pub size: u64,
    pub path: Option<String>,
}

pub type ReplayHook = fn();

static EVENT_CALLBACK: OnceLock<Mutex<Option<EventCallback>>> = OnceLock::new();
static REPLAY_HOOKS: OnceLock<Mutex<Vec<ReplayHook>>> = OnceLock::new();

fn callback_lock() -> &'static Mutex<Option<EventCallback>> {
    EVENT_CALLBACK.get_or_init(|| Mutex::new(None))
}

fn replay_hooks_lock() -> &'static Mutex<Vec<ReplayHook>> {
    REPLAY_HOOKS.get_or_init(|| Mutex::new(Vec::new()))
}

/// Registra un hook di replay eseguito dopo ogni `register_callback`.
///
/// NOTA: **non** idempotente. Il confronto di puntatori a `fn` in Rust non e
/// stabile tra build/ottimizzazioni, quindi non possiamo deduplicare qui.
/// Il chiamante deve garantire di invocare questa funzione una sola volta
/// per hook (es. tramite `OnceLock`/`Once`).
pub fn register_replay_hook(hook: ReplayHook) {
    if let Ok(mut hooks) = replay_hooks_lock().lock() {
        hooks.push(hook);
    }
}

/// Registra il callback per ricevere eventi. Chiamare una sola volta per piattaforma.
/// Thread-safe: puo essere chiamata da qualsiasi thread.
///
/// Dopo aver registrato il callback, invoca tutti i `ReplayHook` registrati
/// in modo che moduli stateful (peer_manager, transfer) possano re-emettere
/// lo stato corrente verso il nuovo consumer. Questo evita di perdere eventi
/// emessi prima che la UI si connettesse al bus.
pub fn register_callback(cb: EventCallback) {
    if let Ok(mut guard) = callback_lock().lock() {
        *guard = Some(cb);
        tracing::debug!("[EventBus] Callback registered");
    }

    // Snapshot dei hooks sotto lock, poi rilascia il lock prima di invocarli:
    // i hook potrebbero a loro volta chiamare `emit` che prende `callback_lock`,
    // quindi non dobbiamo tenere lock non correlati durante la chiamata.
    let hooks: Vec<ReplayHook> = replay_hooks_lock()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();

    for hook in hooks {
        hook();
    }
}

/// Deregistra il callback. Gli eventi emessi dopo questa chiamata saranno no-op.
pub fn unregister_callback() {
    if let Ok(mut guard) = callback_lock().lock() {
        *guard = None;
        tracing::debug!("[EventBus] Callback unregistered");
    }
}

/// Emette un evento. Serializza in JSON e chiama il callback registrato.
/// No-op se nessun callback registrato. Thread-safe, chiamabile da qualsiasi thread.
pub fn emit(event: DropLinkEvent) {
    #[cfg(feature = "dev-tuning")]
    crate::dev_api::note_event(&event);
    let cb = match callback_lock().lock() {
        Ok(guard) => *guard,
        Err(_) => return,
    };

    let Some(cb) = cb else { return };

    let json = match serde_json::to_string(&event) {
        Ok(j) => j,
        Err(e) => {
            tracing::error!("[EventBus] Serialization failed: {}", e);
            return;
        }
    };

    let c_str = match CString::new(json) {
        Ok(s) => s,
        Err(_) => return,
    };

    // Chiama il callback. Il puntatore e valido fino al drop di c_str.
    unsafe { cb(c_str.as_ptr()) };
}

// ── Convenience helpers ─────────────────────────────────────

/// Emette un evento solo se un callback e registrato (evita serializzazione inutile).
#[inline]
pub fn has_callback() -> bool {
    callback_lock()
        .lock()
        .map(|g| g.is_some())
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// Serializza i test che toccano lo stato globale `EVENT_CALLBACK` per
    /// evitare interferenze tra test che registrano/deregistrano il callback.
    static TEST_MUTEX: Mutex<()> = Mutex::new(());

    static TEST_CALL_COUNT: AtomicU32 = AtomicU32::new(0);

    unsafe extern "C" fn test_callback(json: *const c_char) {
        assert!(!json.is_null());
        let s = unsafe { std::ffi::CStr::from_ptr(json).to_str().unwrap() };
        // Verifica che sia JSON valido
        assert!(s.starts_with('{'));
        TEST_CALL_COUNT.fetch_add(1, Ordering::SeqCst);
    }

    #[test]
    fn test_event_bus_lifecycle() {
        let _guard = TEST_MUTEX.lock().unwrap_or_else(|e| e.into_inner());

        // Senza callback: no-op, non crasha
        emit(DropLinkEvent::PeerRemoved {
            id: "test".into(),
        });

        // Registra callback
        let before = TEST_CALL_COUNT.load(Ordering::SeqCst);
        register_callback(test_callback);

        emit(DropLinkEvent::PeerAdded {
            id: "test-id".into(),
            name: "test".into(),
            display_name: "Test Device".into(),
            ip: "192.168.1.1".into(),
            port: 7878,
            os: "mac".into(),
            status: "available".into(),
            version: "2.0".into(),
        });
        assert!(TEST_CALL_COUNT.load(Ordering::SeqCst) > before);

        // Deregistra
        unregister_callback();
        let after = TEST_CALL_COUNT.load(Ordering::SeqCst);
        emit(DropLinkEvent::PeerRemoved {
            id: "test2".into(),
        });
        assert_eq!(TEST_CALL_COUNT.load(Ordering::SeqCst), after);
    }

    #[test]
    fn test_transfer_progress_serializes_network_field() {
        // A1/REM-01: contratto consumato dalle UI per il badge p2p/relay.
        // FFI-07: direction/filename/peer_name additivi — i client possono
        // creare la entry da un progress senza merge con transfer_started.
        let json = serde_json::to_value(DropLinkEvent::TransferProgress {
            id: "t1".into(),
            bytes_transferred: 10,
            total_bytes: 100,
            speed_bps: 5,
            eta_secs: 18,
            elapsed_secs: 2.0,
            network: "p2p".into(),
            direction: "sending".into(),
            filename: "file.txt".into(),
            peer_name: "Chrome".into(),
        })
        .unwrap();
        assert_eq!(json["type"], "transfer_progress");
        assert_eq!(json["data"]["id"], "t1");
        assert_eq!(json["data"]["bytes_transferred"], 10);
        assert_eq!(json["data"]["network"], "p2p");
        assert_eq!(json["data"]["direction"], "sending");
        assert_eq!(json["data"]["filename"], "file.txt");
        assert_eq!(json["data"]["peer_name"], "Chrome");
    }

    #[test]
    fn test_has_callback() {
        // Nota: lo stato globale e condiviso tra test, quindi questo test
        // verifica solo la logica base
        let _ = has_callback(); // non deve crashare
    }

    static REPLAY_INVOKED: AtomicU32 = AtomicU32::new(0);
    static REPLAY_REGISTERED: OnceLock<()> = OnceLock::new();

    fn replay_probe() {
        REPLAY_INVOKED.fetch_add(1, Ordering::SeqCst);
    }

    #[test]
    fn test_register_replay_hook_invoked_on_register_callback() {
        let _guard = TEST_MUTEX.lock().unwrap_or_else(|e| e.into_inner());

        // Idempotenza garantita dal chiamante tramite OnceLock.
        REPLAY_REGISTERED.get_or_init(|| {
            register_replay_hook(replay_probe);
        });

        let before = REPLAY_INVOKED.load(Ordering::SeqCst);
        register_callback(test_callback);
        let after = REPLAY_INVOKED.load(Ordering::SeqCst);

        // Il probe deve essere invocato ad ogni `register_callback`.
        assert!(
            after > before,
            "replay hook must be invoked after register_callback"
        );

        unregister_callback();
    }
}
