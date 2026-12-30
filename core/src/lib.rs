// core/src/lib.rs
// Entry point del backend DropLink
// Espone API C-compatible per XPC (Mac) e iOS
// Tutta la business logic risiede in api.rs — questo file è solo un thin FFI layer.

pub mod api;
pub mod build_version;
pub mod error_code;
pub mod cert;
pub mod clipboard;
pub mod compression;
pub mod conn_limit;
pub mod vzip;
pub mod disk;
pub mod event_bus;
pub mod h3;
pub mod lan_cert;
pub mod ffi_discovery;
pub mod peer_manager;
pub mod quic;
#[cfg(feature = "local-network")]
pub mod discovery;
pub mod network;
pub mod paths;
pub mod remote;
pub mod signaling;

#[cfg(target_os = "android")]
mod jni_glue;
pub mod server;
pub mod service_lifecycle;
pub mod state;
pub mod transfer;
pub mod transfer_session;
pub mod tuning;
pub mod udp_socket;
#[cfg(feature = "dev-tuning")]
pub mod dev_api;
pub mod types;

use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::path::PathBuf;
#[cfg(feature = "local-network")]
use std::sync::atomic::AtomicBool;
#[cfg(feature = "local-network")]
use std::sync::atomic::Ordering;
#[cfg(feature = "local-network")]
use std::sync::Arc;
#[cfg(feature = "local-network")]
use std::time::Duration;

use state::get_runtime;
#[cfg(feature = "local-network")]
use state::{browse_alive_flag, SharedState};

// ─── Helper per stringhe C ───────────────────────────────────────

/// Converte una stringa C in &str. Ritorna None se il puntatore e null o non valido.
unsafe fn cstr_to_str<'a>(ptr: *const c_char) -> Option<&'a str> {
    if ptr.is_null() {
        return None;
    }
    CStr::from_ptr(ptr).to_str().ok()
}

/// Alloca una CString e ritorna il puntatore. Il chiamante deve liberarla con droplink_free_string.
fn string_to_c(s: &str) -> *mut c_char {
    CString::new(s)
        .unwrap_or_else(|_| CString::new("").unwrap())
        .into_raw()
}

// ─── Macro helper FFI ────────────────────────────────────────────

/// Mappa Result<(), ApiError> → i32 (0 = ok, -1 = errore)
macro_rules! ffi_i32 {
    ($expr:expr) => {
        match $expr {
            Ok(()) => 0,
            Err(e) => {
                tracing::error!("{}", e);
                -1
            }
        }
    };
}

/// Mappa Result<T: serde::Serialize, ApiError> → *mut c_char (JSON)
macro_rules! ffi_json {
    ($expr:expr) => {
        match $expr {
            Ok(val) => string_to_c(
                &serde_json::to_string(&val).unwrap_or_else(|_| "{}".to_string()),
            ),
            Err(e) => string_to_c(
                &serde_json::json!({"error": e.to_string(), "code": e.code()}).to_string(),
            ),
        }
    };
}

// ─── Lifecycle ───────────────────────────────────────────────────

/// Avvia il core DropLink sulla porta specificata.
/// Spawna il server in background e ritorna immediatamente.
/// Ritorna 0 in caso di successo, -1 in caso di errore.
#[no_mangle]
pub extern "C" fn droplink_start(port: u16) -> i32 {
    ffi_i32!(api::start(port))
}

/// Ferma il core DropLink (shutdown graceful).
#[no_mangle]
pub extern "C" fn droplink_stop() {
    let _ = api::stop();
}

/// Ritorna la versione del core come stringa C.
/// Il chiamante NON deve liberare la memoria (stringa statica in cache).
#[no_mangle]
pub extern "C" fn droplink_version() -> *const c_char {
    use std::sync::OnceLock;
    static VERSION_C: OnceLock<CString> = OnceLock::new();
    VERSION_C
        .get_or_init(|| CString::new(api::version()).unwrap_or_default())
        .as_ptr()
}

/// Ritorna lo stato corrente come JSON.
/// Il chiamante DEVE liberare la memoria con droplink_free_string.
#[no_mangle]
pub extern "C" fn droplink_status() -> *mut c_char {
    ffi_json!(api::get_status())
}

// ─── Password Protection ─────────────────────────────────────────

/// "Password obbligatoria" (vedi api::set_require_password).
#[no_mangle]
pub extern "C" fn droplink_set_require_password(required: i32) {
    let _ = api::set_require_password(required != 0);
}

/// Set or clear the share password.
/// Pass null to clear. The caller MUST NOT free this pointer.
///
/// # Safety
/// `password` deve essere null oppure un puntatore valido a una stringa C terminata da NUL.
#[no_mangle]
pub unsafe extern "C" fn droplink_set_share_password(password: *const c_char) {
    let pw = if password.is_null() {
        None
    } else {
        cstr_to_str(password)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
    };
    let _ = api::set_share_password(pw);
}

// ─── File Sharing ────────────────────────────────────────────────

/// Condividi un file singolo. Ritorna JSON con url e file_id.
/// Il chiamante DEVE liberare la memoria con droplink_free_string.
///
/// # Safety
/// `path` deve essere null oppure un puntatore valido a una stringa C terminata da NUL.
#[no_mangle]
pub unsafe extern "C" fn droplink_share_file(path: *const c_char) -> *mut c_char {
    let file_path = match cstr_to_str(path) {
        Some(s) => PathBuf::from(s),
        None => return string_to_c("{\"error\": \"invalid path\"}"),
    };
    ffi_json!(api::share_file(&file_path))
}

/// Smetti di condividere tutto.
#[no_mangle]
pub extern "C" fn droplink_stop_all_sharing() {
    let _ = api::stop_all_sharing();
}

/// Lista file condivisi come JSON array.
/// Il chiamante DEVE liberare la memoria con droplink_free_string.
#[no_mangle]
pub extern "C" fn droplink_list_shared() -> *mut c_char {
    ffi_json!(api::list_shared())
}

// ─── Multi-File Compression + Sharing ────────────────────────────

/// Comprime e condivide più file. paths_json è un JSON array di path.
/// Ritorna immediatamente con {"status":"compressing"}.
/// Il chiamante DEVE liberare la memoria con droplink_free_string.
///
/// # Safety
/// `paths_json` e `archive_name` devono essere null oppure puntatori validi a stringhe C terminate da NUL.
#[no_mangle]
pub unsafe extern "C" fn droplink_share_files(
    paths_json: *const c_char,
    archive_name: *const c_char,
) -> *mut c_char {
    let paths_str = match cstr_to_str(paths_json) {
        Some(s) => s,
        None => return string_to_c("{\"error\": \"invalid paths_json\"}"),
    };

    let name_str = match cstr_to_str(archive_name) {
        Some(s) => s.to_string(),
        None => return string_to_c("{\"error\": \"invalid archive_name\"}"),
    };

    let file_paths: Vec<PathBuf> = match serde_json::from_str(paths_str) {
        Ok(v) => v,
        Err(_) => return string_to_c("{\"error\": \"invalid json array\"}"),
    };

    match api::share_files(&file_paths, &name_str) {
        Ok(()) => string_to_c("{\"status\":\"compressing\"}"),
        Err(e) => {
            let msg = format!("{{\"error\": \"{}\"}}", e);
            string_to_c(&msg)
        }
    }
}

/// Ritorna lo stato della compressione come JSON.
/// Se completata, include url e file_id.
/// Il chiamante DEVE liberare la memoria con droplink_free_string.
#[no_mangle]
pub extern "C" fn droplink_compression_status() -> *mut c_char {
    ffi_json!(api::get_compression_status())
}

/// Cancella la compressione in corso.
#[no_mangle]
pub extern "C" fn droplink_cancel_compression() {
    let _ = api::cancel_compression();
}

// ─── File Receiving ──────────────────────────────────────────────

/// Abilita la ricezione file. Ritorna 0 se ok, -1 se errore.
///
/// # Safety
/// `save_path` deve essere null oppure un puntatore valido a una stringa C terminata da NUL.
#[no_mangle]
pub unsafe extern "C" fn droplink_enable_receiving(save_path: *const c_char) -> i32 {
    let path = match cstr_to_str(save_path) {
        Some(s) => PathBuf::from(s),
        None => return -3,
    };
    ffi_i32!(api::enable_receiving(&path))
}

/// Disabilita la ricezione file.
#[no_mangle]
pub extern "C" fn droplink_disable_receiving() {
    let _ = api::disable_receiving();
}

/// Ritorna lo stato ricezione come JSON.
/// Include: enabled, save_path, received_count, files[], local_ip.
/// Il chiamante DEVE liberare la memoria con droplink_free_string.
#[no_mangle]
pub extern "C" fn droplink_receiving_status() -> *mut c_char {
    ffi_json!(api::get_receiving_status())
}

/// Versione leggera per il polling rapido (ogni 500ms).
/// Ritorna: received_count, active_transfers[], local_ip.
/// Omette received_files[] per evitare lock contention durante ricezione attiva.
/// Il chiamante DEVE liberare la memoria con droplink_free_string.
#[no_mangle]
pub extern "C" fn droplink_receiving_status_poll() -> *mut c_char {
    ffi_json!(api::get_receiving_status_poll())
}

// ─── Discovery ───────────────────────────────────────────────────

/// Avvia annuncio mDNS. Ritorna 0 se ok, -1 se errore.
/// Se gia annunciato, ritorna 0 (idempotente).
#[cfg(feature = "local-network")]
#[no_mangle]
pub unsafe extern "C" fn droplink_start_discovery(display_name: *const c_char) -> i32 {
    let name = match cstr_to_str(display_name) {
        Some(s) => s.to_string(),
        None => return -3,
    };
    ffi_i32!(api::start_discovery(&name))
}

/// Ferma annuncio mDNS e rilascia discovery.
#[cfg(feature = "local-network")]
#[no_mangle]
pub extern "C" fn droplink_stop_discovery() {
    let _ = api::stop_discovery();
}

/// Spawna il browse loop con un monitor che lo riavvia con backoff esponenziale
/// se il receiver mDNS si disconnette inaspettatamente (max 5 retry).
#[cfg(feature = "local-network")]
pub(crate) fn spawn_monitored_browse(
    rt: &tokio::runtime::Runtime,
    state: SharedState,
    receiver: mdns_sd::Receiver<mdns_sd::ServiceEvent>,
    devices: Arc<std::sync::Mutex<std::collections::HashMap<String, types::DeviceInfo>>>,
    own_instance_id: String,
    cancel: Arc<AtomicBool>,
) {
    // Periodic health check: every 10s.
    // Se nessun evento mDNS per 30s+ → daemon probabilmente morto, ricrea.
    // Max 5 ricreazioni consecutive per evitare memory leak su reti problematiche.
    let requery_state = state.clone();
    let requery_cancel = cancel.clone();
    rt.spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(10));
        interval.tick().await; // skip first immediate tick
        let mut recreate_count: u32 = 0;
        const MAX_RECREATES: u32 = 5;
        let mut last_wall = std::time::SystemTime::now();
        loop {
            interval.tick().await;
            if requery_cancel.load(Ordering::SeqCst) {
                break;
            }
            // Risveglio da standby: l'orologio di sistema salta avanti. Senza
            // riannuncio i peer si ritrovano solo dopo 1-2 minuti (K10).
            let now = std::time::SystemTime::now();
            if now.duration_since(last_wall).is_ok_and(|d| d > Duration::from_secs(30)) {
                tracing::info!("[Discovery] Risveglio rilevato: riannuncio");
                // Ripete a +5 e +15 s: subito dopo il risveglio il link di rete
                // spesso non è ancora su e il primo annuncio va perso.
                tokio::spawn(async {
                    for wait in [0, 5, 10] {
                        tokio::time::sleep(Duration::from_secs(wait)).await;
                        crate::droplink_force_rescan();
                    }
                });
            }
            last_wall = now;
            // Il browse loop è ancora vivo? Se sì, non serve ricreare.
            // L'assenza di eventi mDNS è normale quando la rete è stabile (nessun peer cambia).
            if browse_alive_flag().load(Ordering::SeqCst) {
                recreate_count = 0;
                continue;
            }
            // Limite ricreazioni consecutive
            recreate_count += 1;
            if recreate_count > MAX_RECREATES {
                tracing::warn!("[Discovery] Max daemon recreations reached ({}), stopping monitor", MAX_RECREATES);
                break;
            }
            tracing::warn!("[Discovery] No mDNS events — recreating daemon ({}/{})", recreate_count, MAX_RECREATES);

            // Leggi params + instance_id PRIMA del take
            let recreate_params = {
                let s = requery_state.read().await;
                s.discovery.as_ref().map(|d| {
                    let (name, port) = d.announce_params();
                    (d.instance_id.clone(), name, port)
                })
            };
            let Some((old_id, name, port)) = recreate_params else {
                continue;
            };

            // Shutdown vecchio daemon PRIMA di crearne uno nuovo
            let old_discovery = {
                let mut s = requery_state.write().await;
                s.discovery.take()
            };
            if let Some(old_d) = old_discovery {
                tokio::task::spawn_blocking(move || old_d.shutdown()).await.ok();
            }

            match discovery::Discovery::with_instance_id(old_id) {
                Ok(mut new_d) => {
                    let _ = new_d.announce(&name, port);
                    if let Ok(recv) = new_d.browse() {
                        let devs = new_d.devices_handle();
                        let iid = new_d.instance_id.clone();
                        crate::peer_manager::set_own_instance_id(iid.clone());
                        {
                            let mut s = requery_state.write().await;
                            s.discovery = Some(new_d);
                        }
                        let new_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                        let rt_handle = tokio::runtime::Handle::current();
                        let requery_state_clone = requery_state.clone();
                        rt_handle.spawn(async move {
                            let _ = tokio::task::spawn_blocking(move || {
                                discovery::browse_loop(recv, devs, iid, new_cancel, Some(requery_state_clone));
                            }).await;
                        });
                        tracing::info!("[Discovery] Daemon recreated + new browse loop started");
                    } else {
                        let mut s = requery_state.write().await;
                        s.discovery = Some(new_d);
                        tracing::warn!("[Discovery] Daemon recreated but browse() failed");
                    }
                }
                Err(e) => {
                    tracing::error!("[Discovery] Daemon recreation failed: {}", e);
                }
            }
        }
    });

    // Browse loop: esegue il loop bloccante in un task dedicato.
    // Se muore, il health check monitor (sopra) rileverà l'assenza di eventi
    // entro 30s e ricreerà daemon + browse loop automaticamente.
    rt.spawn(async move {
        let devs = devices.clone();
        let id = own_instance_id.clone();
        let c = cancel.clone();

        let browse_state = state.clone();
        let _ = tokio::task::spawn_blocking(move || {
            discovery::browse_loop(receiver, devs, id, c, Some(browse_state));
        })
        .await;

        if cancel.load(Ordering::SeqCst) {
            tracing::info!("[Discovery] Browse loop: intentional stop");
        } else {
            tracing::warn!("[Discovery] Browse loop died — health check will recreate daemon");
        }
    });
}

/// Avvia il browse loop in background. Ritorna 0 se ok, -1 se errore.
#[cfg(feature = "local-network")]
#[no_mangle]
pub extern "C" fn droplink_start_browsing() -> i32 {
    ffi_i32!(api::start_browsing())
}

/// Ferma il browse loop (il loop termina al prossimo timeout, max 1s).
#[cfg(feature = "local-network")]
#[no_mangle]
pub extern "C" fn droplink_stop_browsing() {
    let _ = api::stop_browsing();
}

/// Health check per il browse loop. Ritorna 1 se vivo, 0 se morto.
#[cfg(feature = "local-network")]
#[no_mangle]
pub extern "C" fn droplink_browse_health() -> i32 {
    if browse_alive_flag().load(Ordering::SeqCst) { 1 } else { 0 }
}

/// Lista dispositivi trovati come JSON array.
/// Il chiamante DEVE liberare la memoria con droplink_free_string.
#[cfg(feature = "local-network")]
#[no_mangle]
pub extern "C" fn droplink_get_devices() -> *mut c_char {
    ffi_json!(api::get_discovered_devices())
}

// ─── Alias .local ────────────────────────────────────────────────

/// Registra un alias .local personalizzato per il server.
/// alias_name: nome senza ".local" (es. "droplink" -> droplink.local)
/// Ritorna 0 se ok, -1 se errore, -2 se discovery non avviata.
#[cfg(feature = "local-network")]
#[no_mangle]
pub unsafe extern "C" fn droplink_register_alias(alias_name: *const c_char) -> i32 {
    let name = match cstr_to_str(alias_name) {
        Some(s) => s.to_string(),
        None => return -3,
    };
    match api::register_alias(&name) {
        Ok(()) => 0,
        Err(api::ApiError::DiscoveryNotStarted) => -2,
        Err(e) => {
            tracing::error!("{}", e);
            -1
        }
    }
}

/// Rimuovi alias .local. Ritorna 0 se ok, -1 se errore, -2 se discovery non avviata.
#[cfg(feature = "local-network")]
#[no_mangle]
pub extern "C" fn droplink_unregister_alias() -> i32 {
    match api::unregister_alias() {
        Ok(()) => 0,
        Err(api::ApiError::DiscoveryNotStarted) => -2,
        Err(e) => {
            tracing::error!("{}", e);
            -1
        }
    }
}

// ─── Settings & Network Info ─────────────────────────────────────

/// Ritorna la configurazione corrente come JSON.
/// Il chiamante DEVE liberare la memoria con droplink_free_string.
#[no_mangle]
pub extern "C" fn droplink_get_config() -> *mut c_char {
    ffi_json!(api::get_config())
}

/// Aggiorna la configurazione del core.
/// Confronta con config attuale, riavvia server e/o discovery se necessario.
/// Ritorna: 0 = ok nessun restart, 1 = ok con restart, -1 = errore.
///
/// # Safety
/// `config_json` deve essere null oppure un puntatore valido a una stringa C terminata da NUL.
#[no_mangle]
pub unsafe extern "C" fn droplink_update_config(config_json: *const c_char) -> i32 {
    let json_str = match cstr_to_str(config_json) {
        Some(s) => s,
        None => return -1,
    };
    match api::update_config(json_str) {
        Ok(restarted) => if restarted { 1 } else { 0 },
        Err(e) => {
            tracing::error!("[DropLink Core] Config update error: {}", e);
            -1
        }
    }
}

/// Ritorna info rete come JSON: {"local_ip": "...", "hostname": "...", ...}.
/// Il chiamante DEVE liberare la memoria con droplink_free_string.
#[no_mangle]
pub extern "C" fn droplink_network_info() -> *mut c_char {
    match api::get_network_info() {
        Ok(val) => string_to_c(&val.to_string()),
        Err(_) => string_to_c("{}"),
    }
}

/// Verifica AP isolation via TCP probes. Ritorna JSON con isolated, gateway_reachable, peers_found.
/// Il chiamante DEVE liberare la memoria con droplink_free_string.
#[cfg(feature = "local-network")]
#[no_mangle]
pub extern "C" fn droplink_check_ap_isolation() -> *mut c_char {
    match api::check_ap_isolation() {
        Ok(val) => string_to_c(&val.to_string()),
        Err(e) => string_to_c(&format!(r#"{{"error":"{}","isolated":false}}"#, e)),
    }
}

#[cfg(not(feature = "local-network"))]
#[no_mangle]
pub extern "C" fn droplink_check_ap_isolation() -> *mut c_char {
    string_to_c(r#"{"isolated":false,"error":"not supported on iOS"}"#)
}

// ─── Remote P2P ──────────────────────────────────────────────────

/// Avvia il client remoto iroh, connesso al relay specificato.
/// Ritorna JSON: {"ok": true} se ok, {"error": "..."} se errore. DEVE essere liberata.
///
/// # Safety
/// `relay_url` deve essere null oppure un puntatore valido a una stringa C terminata da NUL.
#[no_mangle]
pub unsafe extern "C" fn droplink_start_remote(relay_url: *const c_char) -> *mut c_char {
    ffi_json!(api::start_remote(cstr_to_str(relay_url).unwrap_or_default()))
}

/// Ferma il client remoto e disconnetti dal relay.
/// Ritorna 0 se ok, -1 se non connesso.
#[no_mangle]
pub extern "C" fn droplink_stop_remote() -> i32 {
    ffi_i32!(api::stop_remote())
}

/// Avvia il link remoto dei file condivisi, con i tentativi decisi dal core.
/// Ritorna subito: l'esito arriva con l'evento `remote_share_state`.
///
/// # Safety
/// `relay_url` deve essere null oppure un puntatore valido a una stringa C terminata da NUL.
#[no_mangle]
pub unsafe extern "C" fn droplink_remote_share_start(relay_url: *const c_char) {
    api::remote_share_start(cstr_to_str(relay_url).unwrap_or_default());
}

/// Ritorna lo stato del client remoto come JSON.
/// Il chiamante DEVE liberare la memoria con droplink_free_string.
#[no_mangle]
pub extern "C" fn droplink_remote_status() -> *mut c_char {
    ffi_json!(api::get_remote_status())
}

/// Ritorna il tipo di trasporto dell'ultimo download remoto ("p2p" o "relay").
/// Il chiamante DEVE liberare la memoria con droplink_free_string.
#[no_mangle]
pub extern "C" fn droplink_last_remote_transport() -> *mut c_char {
    ffi_json!(api::get_last_remote_transport())
}

/// Avvia la ricezione da codice o link; esito con l'evento remote_receive_state.
///
/// # Safety
/// Puntatori null oppure stringhe C valide terminate da NUL.
#[no_mangle]
pub unsafe extern "C" fn droplink_remote_receive_start(
    relay_url: *const c_char,
    code_or_url: *const c_char,
    save_path: *const c_char,
) {
    if let (Some(i), Some(p)) = (cstr_to_str(code_or_url), cstr_to_str(save_path)) {
        api::remote_receive_start(cstr_to_str(relay_url).unwrap_or_default(), i, p);
    }
}

/// Riprova la ricezione con la password (fase `password`).
///
/// # Safety
/// `password` null oppure stringa C valida terminata da NUL.
#[no_mangle]
pub unsafe extern "C" fn droplink_remote_receive_password(password: *const c_char) {
    if let Some(p) = cstr_to_str(password) {
        api::remote_receive_password(p);
    }
}

/// Riscarica i file falliti (fase `done`).
#[no_mangle]
pub extern "C" fn droplink_remote_receive_retry() {
    api::remote_receive_retry();
}

/// Chiude la sessione di ricezione da codice.
#[no_mangle]
pub extern "C" fn droplink_remote_receive_cancel() {
    api::remote_receive_cancel();
}

/// Richiede un tentativo manuale di reconnect. Valido solo se stato=Lost.
/// Ritorna:
///   0  — avviato
///  -1  — non in stato Lost (no-op)
///  -2  — nessun remote client attivo
#[no_mangle]
pub extern "C" fn droplink_remote_reconnect() -> i32 {
    api::remote_manual_reconnect().unwrap_or(-2)
}

// ─── Web Bundle Update ──────────────────────────────────────────

/// One-shot check+apply del web bundle (hot-update della UI link LAN, WIN-04).
/// `install_dir` è la base dir che contiene `web-override/` (la stessa
/// impostata in DROPLINK_DATA_DIR); null o vuota → default del core.
/// Bloccante (fino a ~35s di timeout rete): chiamare da thread background.
/// Ritorna JSON:
///   ok  → {"ok":true, "updated":bool, "version_from":<sha|null>, "version_to":<sha>}
///   err → {"ok":false, "code":"network_error"|"manifest_invalid"|
///          "hash_mismatch"|"bundle_invalid"|"io_error", "message":"..."}
/// Il chiamante DEVE liberare la memoria con droplink_free_string.
///
/// # Safety
/// `install_dir` deve essere null oppure un puntatore valido a una stringa C terminata da NUL.
#[no_mangle]
pub unsafe extern "C" fn droplink_web_update_check_and_apply(
    install_dir: *const c_char,
) -> *mut c_char {
    let dir = cstr_to_str(install_dir)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    string_to_c(&api::web_update_check_and_apply(dir.as_deref()).to_string())
}

// ─── Unified Transfers ──────────────────────────────────────────

/// Cancella un trasferimento attivo per ID.
///
/// # Safety
/// `id` deve essere null oppure un puntatore valido a una stringa C terminata da NUL.
#[no_mangle]
pub unsafe extern "C" fn droplink_cancel_transfer(id: *const c_char) {
    if id.is_null() { return; }
    let id_str = unsafe { CStr::from_ptr(id) }.to_str().unwrap_or("");
    api::cancel_transfer(id_str);
}

/// Restituisce il numero di trasferimenti Sending attivi (download in corso dal nostro lato).
/// Sicuro da chiamare da qualsiasi thread senza async.
#[no_mangle]
pub extern "C" fn droplink_active_sending_count() -> u32 {
    crate::transfer::active_sending_count() as u32
}

/// Cancella TUTTI i trasferimenti attivi.
#[no_mangle]
pub extern "C" fn droplink_cancel_all_transfers() {
    api::cancel_all_transfers();
}

#[no_mangle]
pub extern "C" fn droplink_clear_transfers() {
    api::clear_transfers();
}

/// Pausa i download LAN (esclusione mutua con download remoti).
#[no_mangle]
pub extern "C" fn droplink_pause_lan_downloads() {
    api::pause_lan_downloads();
}

/// Riprende i download LAN.
#[no_mangle]
pub extern "C" fn droplink_resume_lan_downloads() {
    api::resume_lan_downloads();
}

/// Ritorna tutti i trasferimenti (attivi + completati) come JSON array.
/// Il chiamante DEVE liberare la memoria con droplink_free_string.
#[no_mangle]
pub extern "C" fn droplink_get_transfers() -> *mut c_char {
    let transfers = api::get_transfers();
    let json = serde_json::to_string(&transfers).unwrap_or_else(|_| "[]".to_string());
    string_to_c(&json)
}

/// Imposta il display name. Aggiorna anche mDNS senza restart.
///
/// # Safety
/// `name` deve essere null oppure un puntatore valido a una stringa C terminata da NUL.
#[no_mangle]
pub unsafe extern "C" fn droplink_set_display_name(name: *const c_char) {
    if let Some(n) = cstr_to_str(name) {
        let _ = api::set_display_name(n);
    }
}

/// Override del path di download. Su iOS/Android la UI passa il path app-scoped
/// (es. `Context.getExternalFilesDir(DIRECTORY_DOWNLOADS)`); su desktop si può
/// passare null per usare il default `~/Downloads`.
///
/// # Safety
/// `path` deve essere null oppure un puntatore valido a una stringa C terminata da NUL.
#[no_mangle]
pub unsafe extern "C" fn droplink_set_download_dir(path: *const c_char) {
    let p = cstr_to_str(path).map(PathBuf::from);
    paths::set_download_dir(p);
}

// ─── Peer Availability ──────────────────────────────────────────

/// Controlla se questo dispositivo accetta nuove connessioni da peer.
#[no_mangle]
pub extern "C" fn droplink_set_accepting_peers(accepting: i32) {
    let _ = api::set_accepting_peers(accepting != 0);
}

/// Abilita o disabilita la modalità ZIP-only per la web UI.
#[no_mangle]
pub extern "C" fn droplink_set_zip_only_web(enabled: i32) {
    let _ = api::set_zip_only_web(enabled != 0);
}

// ─── Transfer Request FFI ────────────────────────────────────────

/// Restituisce le richieste di trasferimento pendenti come JSON array.
/// Il chiamante DEVE liberare la stringa con droplink_free_string.
#[no_mangle]
pub extern "C" fn droplink_get_pending_requests() -> *mut c_char {
    match api::get_pending_requests() {
        Ok(requests) => {
            let json = serde_json::to_string(&requests).unwrap_or_else(|_| "[]".to_string());
            string_to_c(&json)
        }
        Err(_) => string_to_c("[]"),
    }
}

/// Accetta una richiesta di trasferimento e scarica i file in `save_dir`.
/// Ritorna 0 in caso di successo, -1 in caso di errore (richiesta scaduta o già decisa).
///
/// # Safety
/// I puntatori devono essere C string valide non-null.
#[no_mangle]
pub unsafe extern "C" fn droplink_accept_transfer(request_id: *const c_char, save_dir: *const c_char) -> i32 {
    let (Some(rid), Some(dir)) = (cstr_to_str(request_id), cstr_to_str(save_dir)) else { return -1 };
    match api::accept_transfer(rid, dir) {
        Ok(()) => 0,
        Err(_) => -1,
    }
}

/// Rifiuta una richiesta di trasferimento.
/// Ritorna 0 in caso di successo, -1 in caso di errore.
///
/// # Safety
/// Il puntatore deve essere una C string valida non-null.
#[no_mangle]
pub unsafe extern "C" fn droplink_reject_transfer(request_id: *const c_char) -> i32 {
    let Some(rid) = cstr_to_str(request_id) else { return -1 };
    match api::reject_transfer(rid) {
        Ok(()) => 0,
        Err(_) => -1,
    }
}

/// Invia una richiesta a un vicino; l'esito arriva con l'evento `peer_send_state`.
/// `files_json`: JSON array di FilePreview [{name, size, mime, file_id}, ...].
///
/// # Safety
/// Tutti i puntatori devono essere C string valide non-null.
#[no_mangle]
pub unsafe extern "C" fn droplink_peer_send_start(
    peer_ip: *const c_char,
    peer_port: u16,
    files_json: *const c_char,
    sender_name: *const c_char,
    peer_name: *const c_char,
) {
    let (Some(ip), Some(fj), Some(name), Some(peer)) =
        (cstr_to_str(peer_ip), cstr_to_str(files_json), cstr_to_str(sender_name), cstr_to_str(peer_name))
    else { return };
    let files: Vec<types::FilePreview> = serde_json::from_str(fj).unwrap_or_default();
    api::peer_send_start(ip, peer_port, files, name, peer);
}

/// Annulla l'invio in corso a un vicino.
#[no_mangle]
pub extern "C" fn droplink_peer_send_cancel() {
    api::peer_send_cancel();
}

/// Pull-download a file from a peer using parallel Range requests (pull-based transfer).
/// Spawns N async tasks (up to 4) each fetching a byte range via GET /download/{file_id}.
/// Returns 0 (spawned) or -1 (error). Progress is reported via the event bus.
///
/// # Safety
/// All pointer parameters must be valid non-null C strings.
#[no_mangle]
pub unsafe extern "C" fn droplink_pull_download_from_peer(
    sender_ip: *const c_char,
    sender_port: u16,
    file_id: *const c_char,
    file_name: *const c_char,
    file_size: u64,
    save_path: *const c_char,
    peer_name: *const c_char,
) -> i32 {
    let Some(ip) = cstr_to_str(sender_ip) else { return -1 };
    let Some(fid) = cstr_to_str(file_id) else { return -1 };
    let Some(fname) = cstr_to_str(file_name) else { return -1 };
    let Some(spath) = cstr_to_str(save_path) else { return -1 };
    let Some(pname) = cstr_to_str(peer_name) else { return -1 };

    match api::pull_download_from_peer(ip, sender_port, fid, fname, file_size, spath, pname) {
        Ok(()) => 0,
        Err(e) => {
            tracing::error!("pull_download_from_peer failed: {e}");
            -1
        }
    }
}

// droplink_pull_download_all_from_peer removed — all downloads use single-stream pull.

// ─── Memory management ──────────────────────────────────────────

/// Libera una stringa allocata dal core.
/// Chiamare SOLO su puntatori ritornati da funzioni droplink_* che
/// specificano "caller must free".
///
/// # Safety
/// `ptr` deve essere null oppure un puntatore precedentemente restituito da una
/// funzione `droplink_*` documentata come "caller must free". Ogni puntatore può
/// essere liberato una sola volta e non può essere usato dopo questa chiamata.
#[no_mangle]
pub unsafe extern "C" fn droplink_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr));
    }
}

// ── Event Bus ───────────────────────────────────────────────

/// Registra un callback per ricevere eventi push dal core.
/// Il callback riceve un puntatore a stringa JSON UTF-8 null-terminated.
/// Il puntatore e valido solo per la durata della chiamata — copiare se necessario.
#[no_mangle]
pub extern "C" fn droplink_register_event_callback(
    cb: unsafe extern "C" fn(*const c_char),
) {
    event_bus::register_callback(cb);
}

/// Deregistra il callback eventi. Gli eventi emessi dopo saranno no-op.
#[no_mangle]
pub extern "C" fn droplink_unregister_event_callback() {
    event_bus::unregister_callback();
}

/// Forza il replay dello snapshot dello stato corrente verso il callback
/// attualmente registrato. Utile per consumer che si collegano al bus dopo
/// che il core ha gia emesso eventi (es. UI che registra l'observer tardi
/// rispetto alla chiamata a `droplink_register_event_callback`).
///
/// Re-emette un `peer_added` per ogni peer noto al PeerManager. I duplicati
/// sono gestiti lato UI (la lista e' deduplicata per `id`).
#[no_mangle]
pub extern "C" fn droplink_replay_event_snapshot() {
    peer_manager::replay_snapshot_to_bus();
}

/// Forza un OP-A DISCOVER on-demand. Chiamato dalle piattaforme su:
/// - Network change confermato (NWPathMonitor / ConnectivityManager.NetworkCallback)
/// - Wake from suspend
///
/// Idempotente: chiamate ravvicinate vengono debouncate dal core.
#[no_mangle]
pub extern "C" fn droplink_force_rescan() {
    #[cfg(feature = "local-network")]
    {
        let state = crate::state::get_state().clone();
        let rt = crate::state::get_runtime();
        rt.spawn(async move {
            if let Err(e) = crate::discovery::force_rescan(state).await {
                tracing::warn!("[Discovery] force_rescan failed: {e}");
            }
        });
    }
    #[cfg(not(feature = "local-network"))]
    {
        tracing::debug!("[Discovery] force_rescan called but local-network feature disabled");
    }
}

// ── Peer Manager ────────────────────────────────────────────

/// Notifica il PeerManager che mDNS/NWBrowser ha scoperto un nuovo peer.
/// Il PeerManager fara un ping HTTP per confermare prima di aggiungerlo.
///
/// # Safety
/// Tutti i puntatori `*const c_char` devono essere null oppure puntare a stringhe
/// C terminate da NUL valide per la durata della chiamata.
#[no_mangle]
pub unsafe extern "C" fn droplink_on_peer_discovered(
    id: *const c_char,
    ip: *const c_char,
    port: u16,
    display_name: *const c_char,
    os: *const c_char,
    version: *const c_char,
    instance_id: *const c_char,
    cert_fp: *const c_char,
) {
    let Some(id) = cstr_to_str(id) else { return };
    let Some(ip) = cstr_to_str(ip) else { return };
    let Some(display_name) = cstr_to_str(display_name) else { return };
    let Some(os) = cstr_to_str(os) else { return };
    let Some(version) = cstr_to_str(version) else { return };
    let Some(instance_id) = cstr_to_str(instance_id) else { return };
    let cert_fingerprint = cstr_to_str(cert_fp).unwrap_or("").to_string();

    peer_manager::on_discovered(
        id.to_string(),
        ip.to_string(),
        port,
        display_name.to_string(),
        os.to_string(),
        version.to_string(),
        instance_id.to_string(),
        cert_fingerprint,
        None,
    );
}

/// Variante che accetta anche lo status dichiarato dal peer al discovery time.
/// Se lo `status` è null viene considerato assente (equivalente a
/// `droplink_on_peer_discovered`).
///
/// # Safety
/// Tutti i puntatori `*const c_char` devono essere null oppure puntare a stringhe
/// C terminate da NUL valide per la durata della chiamata.
#[no_mangle]
pub unsafe extern "C" fn droplink_on_peer_discovered_with_status(
    id: *const c_char,
    ip: *const c_char,
    port: u16,
    display_name: *const c_char,
    os: *const c_char,
    version: *const c_char,
    instance_id: *const c_char,
    cert_fp: *const c_char,
    status: *const c_char,
) {
    let Some(id) = cstr_to_str(id) else { return };
    let Some(ip) = cstr_to_str(ip) else { return };
    let Some(display_name) = cstr_to_str(display_name) else { return };
    let Some(os) = cstr_to_str(os) else { return };
    let Some(version) = cstr_to_str(version) else { return };
    let Some(instance_id) = cstr_to_str(instance_id) else { return };
    let cert_fingerprint = cstr_to_str(cert_fp).unwrap_or("").to_string();
    let discovered_status = cstr_to_str(status).map(|s| s.to_string());

    peer_manager::on_discovered(
        id.to_string(),
        ip.to_string(),
        port,
        display_name.to_string(),
        os.to_string(),
        version.to_string(),
        instance_id.to_string(),
        cert_fingerprint,
        discovered_status,
    );
}

/// Restituisce il fingerprint del certificato QUIC locale (SHA-256 hex).
/// Il chiamante deve liberare la stringa con `droplink_free_string()`.
/// Ritorna NULL se il QUIC transport non è ancora inizializzato.
#[no_mangle]
pub extern "C" fn droplink_get_quic_fingerprint() -> *mut c_char {
    match state::get_quic_transport() {
        Some(t) => {
            CString::new(t.fingerprint().to_string())
                .unwrap_or_else(|_| CString::new("").unwrap())
                .into_raw()
        }
        None => std::ptr::null_mut(),
    }
}

/// Restituisce i peer confermati dal PeerManager come JSON array.
/// Usato per il replay iniziale quando la UI si collega dopo il primo discovery.
/// Il chiamante deve liberare la stringa con `droplink_free_string()`.
#[no_mangle]
pub extern "C" fn droplink_get_confirmed_peers() -> *mut c_char {
    string_to_c(&peer_manager::confirmed_peers_json())
}

/// Avvia l'heartbeat del PeerManager senza il browse loop mDNS.
/// Da usare quando il discovery è gestito nativamente (iOS NWBrowser).
/// Chiamate successive cancellano il loop precedente e ne avviano uno nuovo.
///
/// # Safety
/// `own_instance_id` deve essere null oppure un puntatore valido a una stringa C terminata da NUL.
#[no_mangle]
pub unsafe extern "C" fn droplink_start_peer_heartbeat(own_instance_id: *const c_char) {
    let iid = unsafe { cstr_to_str(own_instance_id) }.unwrap_or("").to_string();
    if !iid.is_empty() {
        peer_manager::set_own_instance_id(iid);
    }
    let rt = get_runtime();
    peer_manager::start_heartbeat_loop(rt);
    tracing::info!("[DropLink Core] PeerManager heartbeat avviato (discovery nativa)");
}

/// Cancella il loop di heartbeat del PeerManager. Idempotente.
#[no_mangle]
pub extern "C" fn droplink_cancel_heartbeat() {
    peer_manager::cancel_heartbeat();
}

/// Pausa il loop di heartbeat. I tick futuri vengono saltati finché non
/// viene chiamato `droplink_resume_heartbeat`. Usato da iOS in background.
#[no_mangle]
pub extern "C" fn droplink_pause_heartbeat() {
    peer_manager::pause_heartbeat();
}

/// Riprende il loop di heartbeat dopo una pausa e riapre i socket che iOS ha chiuso
/// mentre l'app era sospesa.
#[no_mangle]
pub extern "C" fn droplink_resume_heartbeat() {
    peer_manager::resume_heartbeat();
    std::thread::spawn(server::reopen_closed_sockets);
}

/// Appunti condivisi: esegue il comando JSON e ritorna lo stato (vedi `clipboard::command`).
/// Il chiamante deve liberare la stringa con `droplink_free_string()`.
///
/// # Safety
/// `json` deve essere null oppure un puntatore valido a una stringa C terminata da NUL.
#[no_mangle]
pub unsafe extern "C" fn droplink_clipboard(json: *const c_char) -> *mut c_char {
    string_to_c(&clipboard::command(unsafe { cstr_to_str(json) }.unwrap_or("")))
}

// ─── Network orchestrator FFI ────────────────────────────────────────────────

/// Notifica il NetworkOrchestrator di un cambiamento di rete.
/// `json_ptr` deve puntare a un JSON serializzato come `NetworkHint`.
/// Il chiamante DEVE liberare la stringa restituita con droplink_free_string.
///
/// # Safety
/// `json_ptr` deve essere null oppure un puntatore valido a una stringa C terminata da NUL.
#[no_mangle]
pub unsafe extern "C" fn droplink_on_network_hint(json_ptr: *const c_char) -> *mut c_char {
    if json_ptr.is_null() {
        return string_to_c("{\"ok\":false,\"error\":\"null\"}");
    }
    let json = match unsafe { CStr::from_ptr(json_ptr) }.to_str() {
        Ok(s) => s,
        Err(_) => return string_to_c("{\"ok\":false,\"error\":\"utf8\"}"),
    };
    let hint: crate::network::hint::NetworkHint = match serde_json::from_str(json) {
        Ok(h) => h,
        Err(e) => {
            let msg = format!("{{\"ok\":false,\"error\":\"parse:{}\"}}", e);
            return string_to_c(&msg);
        }
    };
    let orch = state::network_orchestrator();
    get_runtime().spawn(async move { orch.on_hint(hint).await; });
    string_to_c("{\"ok\":true}")
}

/// Ritorna l'ultimo NetworkSnapshot calcolato come JSON, oppure "null".
/// Il chiamante DEVE liberare la stringa restituita con droplink_free_string.
#[no_mangle]
pub extern "C" fn droplink_get_last_snapshot() -> *mut c_char {
    let orch = state::network_orchestrator();
    match orch.last_snapshot() {
        Some(snap) => {
            let json = serde_json::to_string(&snap).unwrap_or_else(|_| "null".to_string());
            string_to_c(&json)
        }
        None => string_to_c("null"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;
    use std::time::Duration;

    fn read_and_free(ptr: *mut c_char) -> String {
        assert!(!ptr.is_null());
        let s = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_string();
        unsafe { droplink_free_string(ptr) };
        s
    }

    #[test]
    fn test_get_config_returns_valid_json() {
        let ptr = droplink_get_config();
        let json = read_and_free(ptr);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        // Porta potrebbe essere 7878 (default) o alterata da altri test (stato globale condiviso)
        assert!(v["port"].is_number());
        assert!(v["display_name"].is_string());
        assert!(v["max_upload_size_mb"].is_number());
    }

    #[test]
    fn test_network_info_returns_valid_json() {
        let ptr = droplink_network_info();
        let json = read_and_free(ptr);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(v["local_ip"].is_string());
        assert!(v["hostname"].is_string());
        let hostname = v["hostname"].as_str().unwrap();
        assert_ne!(hostname, "unknown");
    }

    #[test]
    fn test_update_config_invalid_json() {
        let bad = CString::new("not json").unwrap();
        let result = unsafe { droplink_update_config(bad.as_ptr()) };
        assert_eq!(result, -1);
    }

    #[test]
    fn test_update_config_null_ptr() {
        let result = unsafe { droplink_update_config(std::ptr::null()) };
        assert_eq!(result, -1);
    }

    #[test]
    fn test_update_config_no_change() {
        // Prima avvia il server
        droplink_start(17878);
        std::thread::sleep(Duration::from_millis(300));

        let config = CString::new(r#"{"port":17878,"display_name":"DropLink","max_upload_size_mb":10240,"enable_https":false,"web_ui_path":null}"#).unwrap();
        let result = unsafe { droplink_update_config(config.as_ptr()) };
        // Potrebbe essere 0 (no change) — la porta è la stessa
        // Ma dato che il test_get_config potrebbe aver creato lo state con porta 7878,
        // e qui settiamo 17878, potrebbe restituire 1 (restart)
        assert!(result >= 0, "Expected >= 0, got {}", result);

        droplink_stop();
        std::thread::sleep(Duration::from_millis(300));
    }
}
