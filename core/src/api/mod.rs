// core/src/api/mod.rs
// Rust-native API for Tauri (coexists with C FFI in lib.rs)

mod receiving;
pub use receiving::*;

mod discovery;
pub use discovery::*;

mod remote;
pub use remote::*;

mod remote_share;
pub use remote_share::*;

mod remote_receive;
pub use remote_receive::*;

mod peer_send;
pub use peer_send::*;

mod config;
pub use config::*;

pub(crate) mod sharing;
pub use sharing::*;

pub(crate) mod transfer;
pub use transfer::*;

mod web_update;
pub use web_update::*;

use crate::server;
use crate::state::{block_on_with_qos, get_runtime, get_state};
use crate::types::CoreStatus;
use serde::Serialize;
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio_util::sync::CancellationToken;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::time::FormatTime;

/// Formatta il timestamp come [HH:mm:ss.SSS] per allinearlo al formato AppLogger di Swift.
struct HmsTime;

impl FormatTime for HmsTime {
    fn format_time(&self, w: &mut Writer<'_>) -> fmt::Result {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let secs_in_day = now.as_secs() % 86400;
        let h = secs_in_day / 3600;
        let m = (secs_in_day % 3600) / 60;
        let s = secs_in_day % 60;
        let ms = now.subsec_millis();
        write!(w, "{:02}:{:02}:{:02}.{:03}", h, m, s, ms)
    }
}

#[derive(Debug, Serialize)]
pub enum ApiError {
    NotRunning,
    DiscoveryNotStarted,
    Internal(String),
    /// Codice stabile per le UI (vedi error_code.rs).
    Code(&'static str),
}

impl ApiError {
    /// Codice stabile per le UI (vedi error_code.rs). Il dettaglio resta nei log.
    pub fn code(&self) -> &'static str {
        match self {
            ApiError::NotRunning | ApiError::DiscoveryNotStarted => crate::error_code::NOT_RUNNING,
            ApiError::Internal(_) => crate::error_code::ERROR,
            ApiError::Code(c) => c,
        }
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApiError::NotRunning => write!(f, "core not running"),
            ApiError::DiscoveryNotStarted => write!(f, "discovery not started"),
            ApiError::Internal(msg) => write!(f, "{}", msg),
            ApiError::Code(c) => write!(f, "{}", c),
        }
    }
}

impl std::error::Error for ApiError {}

pub fn version() -> &'static str {
    crate::build_version::BUILD_VERSION
}

pub fn get_status() -> Result<CoreStatus, ApiError> {
    let state = get_state().clone();

    block_on_with_qos(async {
        let s = state.read().await;
        Ok(CoreStatus {
            running: s.started_at.is_some(),
            port: s.config.port,
            uptime_secs: s.uptime_secs(),
            local_ip: s.local_ip.clone(),
            https_url: crate::lan_cert::https_base(&s.local_ip, s.config.port),
        })
    })
}

pub fn start(port: u16) -> Result<(), ApiError> {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        // Installa ring come CryptoProvider globale per rustls (come in lib.rs FFI).
        let _ = rustls::crypto::ring::default_provider().install_default();

        #[cfg(target_os = "android")]
        {
            // Su Android stderr di un .so non finisce in logcat: routiamo
            // i log di tracing al __android_log_print via tracing-android.
            // Tag "DroplinkCore" così filtri con `adb logcat DroplinkCore:I *:S`.
            use tracing_subscriber::layer::SubscriberExt;
            use tracing_subscriber::util::SubscriberInitExt;
            let android_layer = tracing_android::layer("DroplinkCore")
                .expect("tracing-android layer init");
            tracing_subscriber::registry()
                .with(tracing_subscriber::filter::LevelFilter::INFO)
                .with(android_layer)
                .init();
        }

        #[cfg(not(target_os = "android"))]
        {
            use tracing_subscriber::layer::SubscriberExt;
            use tracing_subscriber::util::SubscriberInitExt;
            tracing_subscriber::fmt()
                .with_timer(HmsTime)
                .with_max_level(tracing::Level::INFO)
                .with_target(false)
                .with_ansi(false)
                .finish()
                // quinn-udp avvisa (una volta al minuto) quando un datagramma di prova dell'MTU
                // è troppo grande, per esempio WSAEMSGSIZE su IPv6 in Windows: è previsto.
                .with(
                    tracing_subscriber::filter::Targets::new()
                        .with_default(tracing::Level::TRACE)
                        .with_target("quinn_udp", tracing::Level::ERROR),
                )
                .init();
        }

        // Una sola volta per processo, al primo avvio: nessuna condivisione
        // può essere già attiva.
        purge_stale_files();
    });

    let rt = get_runtime();
    let state = get_state().clone();

    block_on_with_qos(async {
        let mut s = state.write().await;
        s.config.port = port;
        s.started_at = Some(std::time::Instant::now());
        s.cancel_token = CancellationToken::new();
        s.http_accept_cancel = CancellationToken::new();
        s.quic_accept_cancel = CancellationToken::new();
    });

    let state_clone = state.clone();
    rt.spawn(async move {
        if let Err(e) = server::start(state_clone).await {
            tracing::error!("[DropLink Core] Server error: {}", e);
        }
    });

    tracing::info!(
        "[DropLink Core] Started on port {} — version {} ({} @ {})",
        port,
        crate::build_version::BUILD_VERSION,
        crate::build_version::BUILD_BRANCH_NAME,
        crate::build_version::BUILD_COMMIT_SHA
    );
    Ok(())
}

/// Rimuove i file lasciati da un'esecuzione precedente terminata (uscita o
/// crash) con una condivisione attiva: temp dir del core e la cartella `blobs`
/// lasciata dalle versioni con iroh-blobs.
pub(crate) fn purge_stale_files() {
    if crate::paths::purge_temp_dir() {
        let _ = std::fs::remove_dir_all(crate::remote::droplink_data_dir().join("blobs"));
    }
}

pub fn stop() -> Result<(), ApiError> {

    let state = get_state().clone();

    block_on_with_qos(async {
        {
            let mut s = state.write().await;
            // L'app esce senza chiamare stop_all_sharing: gli zip temporanei
            // delle condivisioni attive vanno rimossi qui.
            s.remove_temp_shares();
            s.browse_cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            s.cancel_token.cancel();
            s.http_accept_cancel.cancel();
            s.quic_accept_cancel.cancel();
        }
        #[cfg(feature = "local-network")]
        {
            let mut s = state.write().await;
            if let Some(d) = s.discovery.take() {
                d.shutdown();
            }
        }
    });

    tracing::info!("[DropLink Core] Shutdown requested");
    Ok(())
}

#[cfg(test)]
mod code_tests {
    use super::ApiError;
    use crate::error_code::*;

    #[test]
    fn api_error_code_per_variant() {
        assert_eq!(ApiError::NotRunning.code(), NOT_RUNNING);
        assert_eq!(ApiError::DiscoveryNotStarted.code(), NOT_RUNNING);
        assert_eq!(ApiError::Internal("dettaglio".into()).code(), ERROR);
        assert_eq!(ApiError::Code(REQUEST_EXPIRED).code(), REQUEST_EXPIRED);
        assert_eq!(ApiError::Code(REQUEST_EXPIRED).to_string(), REQUEST_EXPIRED);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    // I test cambiano override e variabili globali: serializziamoli.
    static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn scratch_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("droplink_cleanup_{}_{}", tag, uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_purge_stale_files_removes_only_core_files() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = scratch_dir("tmp");
        let data = scratch_dir("data");
        crate::paths::set_temp_dir(Some(base.clone()));
        std::env::set_var("DROPLINK_DATA_DIR", &data);

        let core_zip = crate::paths::temp_dir().join("DropLink_1.zip");
        let legacy_zip = base.join("DropLink_20260101.zip");
        let legacy_part = base.join("droplink_zip_part_1_abc.zip");
        let app_file = base.join("app_cache.bin");
        let app_dir_file = base.join("other").join("keep.zip");
        let blob = data.join("blobs").join("data").join("blob.bin");
        let data_file = data.join("settings.json");
        std::fs::create_dir_all(app_dir_file.parent().unwrap()).unwrap();
        std::fs::create_dir_all(blob.parent().unwrap()).unwrap();
        for f in [&core_zip, &legacy_zip, &legacy_part, &app_file, &app_dir_file, &blob, &data_file] {
            std::fs::write(f, b"x").unwrap();
        }

        purge_stale_files();

        assert!(!core_zip.exists(), "zip nella cartella del core rimosso");
        assert!(!legacy_zip.exists(), "zip legacy rimosso");
        assert!(!legacy_part.exists(), "part legacy rimosso");
        assert!(!data.join("blobs").exists(), "blobs rimossi");
        assert!(app_file.exists(), "file dell'app intatto");
        assert!(app_dir_file.exists(), "sottocartella dell'app intatta");
        assert!(data_file.exists(), "resto del data dir intatto");

        std::env::remove_var("DROPLINK_DATA_DIR");
        crate::paths::set_temp_dir(None);
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn test_purge_skipped_while_another_instance_holds_lock() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = scratch_dir("lock");
        crate::paths::set_temp_dir(Some(base.clone()));

        let other = std::fs::File::create(base.join("droplink-core.lock")).unwrap();
        other.lock().unwrap();
        let zip = crate::paths::temp_dir().join("DropLink_active.zip");
        std::fs::write(&zip, b"x").unwrap();

        assert!(!crate::paths::purge_temp_dir(), "pulizia saltata");
        assert!(zip.exists(), "zip dell'altra istanza intatto");

        drop(other);
        crate::paths::set_temp_dir(None);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_stop_removes_temp_shares_and_keeps_user_files() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = scratch_dir("stop");
        crate::paths::set_temp_dir(Some(base.clone()));

        let temp_zip = crate::paths::temp_dir().join("DropLink_stop.zip");
        let user_file = base.join("user.txt");
        std::fs::write(&temp_zip, b"zip").unwrap();
        std::fs::write(&user_file, b"user").unwrap();

        let state = get_state().clone();
        let (temp_id, user_id) = block_on_with_qos(async {
            let mut s = state.write().await;
            let (t, _) = s.register_shared_file(temp_zip.clone(), "DropLink_stop.zip".into(), 3, "application/zip".into());
            let (u, _) = s.register_shared_file(user_file.clone(), "user.txt".into(), 4, "text/plain".into());
            (t, u)
        });

        stop().unwrap();

        let (has_temp, has_user) = block_on_with_qos(async {
            let mut s = state.write().await;
            let found = (s.shared_files.contains_key(&temp_id), s.shared_files.contains_key(&user_id));
            s.shared_files.remove(&user_id);
            found
        });
        assert!(!temp_zip.exists(), "zip temporaneo rimosso dal disco");
        assert!(!has_temp, "zip temporaneo tolto dallo share");
        assert!(user_file.exists(), "file dell'utente intatto");
        assert!(has_user, "file dell'utente ancora condiviso");

        crate::paths::set_temp_dir(None);
        let _ = std::fs::remove_dir_all(&base);
    }
}
