use std::path::PathBuf;
use std::sync::Arc;

use droplink_proto::ShareRef;

use super::ApiError;
use crate::event_bus::RemoteReceiveFile;
use crate::remote::{self, DownloadResult, RemoteClient, Ticket, DOWNLOAD_CANCELLED, SHARE_INVALIDATED};
use crate::state::{block_on_with_qos, get_state, SharedState};
use crate::transfer;

/// Relay configurato dall'app: vuoto vuol dire quello predefinito.
pub(crate) fn relay_base(configured: &str) -> String {
    match configured.trim().trim_end_matches('/') {
        "" => droplink_proto::DEFAULT_RELAY.to_string(),
        url => url.to_string(),
    }
}

/// Connette il client remoto, sostituendo quello che c'è.
pub fn start_remote(relay_url: &str) -> Result<serde_json::Value, ApiError> {
    block_on_with_qos(connect_remote(get_state(), &relay_base(relay_url))).map_err(ApiError::Code)?;
    Ok(serde_json::json!({"ok": true}))
}

/// Connette un client nuovo a `relay` e lo mette in stato. Lo stato non resta bloccato
/// durante la rete. L'errore è un codice per le app.
pub(crate) async fn connect_remote(state: &SharedState, relay: &str) -> Result<(), &'static str> {
    let old = {
        let mut s = state.write().await;
        // Se un recupero tiene ancora il client vecchio, lo stop resta valido per lui (REM-05).
        if !s.remote_recovering {
            s.remote_stop_requested = false;
        }
        s.remote.take()
    };
    if let Some(mut client) = old {
        let _ = client.stop_sharing().await;
    }
    let key = remote::load_or_generate_secret_key(&remote::default_secret_key_path()).map_err(|e| {
        tracing::error!("[Remote] secret key: {:#}", e);
        crate::error_code::CONNECTION
    })?;
    let mut client = RemoteClient::new(relay, key, remote::relay_token_path(&remote::droplink_data_dir(), relay)).await?;
    let mut s = state.write().await;
    if s.remote_stop_requested && !s.remote_recovering {
        s.remote_stop_requested = false;
        drop(s);
        let _ = client.stop_sharing().await;
        return Err(crate::error_code::CONNECTION);
    }
    s.remote = Some(client);
    Ok(())
}

/// Chiude il client remoto e il suo share.
pub(crate) async fn close_client(state: &SharedState) {
    let mut s = state.write().await;
    match s.remote.take() {
        Some(mut client) => {
            let _ = client.stop_sharing().await;
            tracing::info!("[Remote] Disconnected");
        }
        // REM-05: il client può essere fuori dallo stato (connessione o recupero in corso):
        // chi lo tiene lo chiude al rientro.
        None => s.remote_stop_requested = true,
    }
}

pub fn stop_remote() -> Result<(), ApiError> {
    super::remote_share::end_remote_share(None);
    // Link chiuso: nessuna ripresa in arrivo, chi invia non resta in attesa.
    crate::transfer::release_resume_holds();
    block_on_with_qos(close_client(get_state()));
    Ok(())
}

/// Pubblica i file condivisi. Ritorna codice e link, o un codice d'errore per le app.
pub(crate) fn share_remote() -> Result<(String, String), &'static str> {
    let state = get_state().clone();

    block_on_with_qos(async {
        // Fase 1: snapshot con read lock (breve, rilasciato prima della compressione).
        let (raw_files, password) = {
            let s = state.read().await;
            type Vzip = Option<Arc<crate::vzip::VirtualZip>>;
            let raw: Vec<(PathBuf, String, u64, Vzip)> = s
                .shared_files
                .values()
                .filter(|f| !f.peer_only)
                .map(|f| (f.path.clone(), f.entry.name.clone(), f.entry.size, f.vzip.clone()))
                .collect();
            (raw, s.share_password.clone())
        };

        if raw_files.is_empty() {
            return Err("no_files");
        }

        // Fase 2, fuori dal lock. Un archivio virtuale di soli file si condivide
        // file per file (referenziati in place); uno con cartelle viene servito
        // come archivio virtuale (nessuno zip su disco).
        let mut files_to_share = Vec::with_capacity(raw_files.len());
        for (path, name, size, vzip) in raw_files {
            if let Some(vz) = vzip {
                if vz.sources().iter().all(|src| src.is_file()) {
                    for src in vz.sources() {
                        let src_name = src
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| "file".to_string());
                        let src_size = std::fs::metadata(src).map(|m| m.len()).unwrap_or(0);
                        files_to_share.push((src.clone(), src_name, src_size, None));
                    }
                } else {
                    files_to_share.push((path, name, size, Some(vz)));
                }
            } else {
                let file_size = tokio::fs::metadata(&path)
                    .await
                    .map(|m| m.len())
                    .unwrap_or(size);
                files_to_share.push((path, name, file_size, None));
            }
        }

        // Fase 3: un solo write lock per avviare la condivisione e registrare.
        let mut s = state.write().await;
        let client = s.remote.as_mut().ok_or(crate::error_code::CONNECTION)?;
        client.start_sharing(&files_to_share, password);
        client.register(state.clone()).await.map_err(|e| {
            tracing::error!("[Remote] Failed to register at relay: {:?}", e);
            e.code()
        })
    })
}

pub fn get_remote_status() -> Result<serde_json::Value, ApiError> {

    let state = get_state().clone();

    block_on_with_qos(async {
        let s = state.read().await;
        match s.remote.as_ref() {
            Some(client) => Ok(client.enriched_status_json()),
            None if s.remote_recovering => Ok(serde_json::json!({"status": "reconnecting"})),
            None => Ok(serde_json::json!({"status": "disconnected"})),
        }
    })
}

/// Richiede un tentativo manuale di reconnect. Valido solo se stato = Lost.
/// Ritorna:
///   Ok(0)  — avviato
///   Ok(-1) — non in stato Lost
///   Ok(-2) — nessun remote client attivo
pub fn remote_manual_reconnect() -> Result<i32, ApiError> {
    let state = get_state().clone();
    block_on_with_qos(async {
        let s = state.read().await;
        let client = match s.remote.as_ref() {
            Some(c) => c,
            None => return Ok(-2),
        };
        let conn_state = client.connection_state().clone();
        if *conn_state.lock().unwrap_or_else(|e| e.into_inner()) != remote::RemoteConnectionState::Lost {
            return Ok(-1);
        }
        remote::start_recovery(state.clone(), conn_state, &[0]);
        Ok(0)
    })
}

/// Risolve `share` su `relay` e prepara un ticket per file. L'errore è un codice per le app.
pub(crate) fn resolve_share(relay: &str, share: &ShareRef, password: Option<&str>) -> Result<Vec<Ticket>, &'static str> {
    let state = get_state().clone();
    block_on_with_qos(async {
        let (ws, key) = {
            let mut s = state.write().await;
            let client = s.remote.as_mut().ok_or("relay_unreachable")?;
            (client.take_ws(relay), client.endpoint.secret_key().clone())
        };
        let session = crate::signaling::resolve(ws, relay, &key, &remote::relay_token_path(&remote::droplink_data_dir(), relay), &share.code, share.node_id.as_deref(), password)
            .await
            .map_err(|e| {
                tracing::warn!("[Remote] resolve {} on {}: {:?}", share.code, relay, e);
                e.code()
            })?;
        if session.files.is_empty() {
            return Err("invalid_response");
        }
        Ok(session
            .files
            .into_iter()
            .map(|file| Ticket {
                relay: relay.to_string(),
                share_id: session.share_id.clone(),
                node_id: session.node_id.clone(),
                addresses: session.addresses.clone(),
                password: password.map(str::to_string),
                file,
            })
            .collect())
    })
}

/// File scaricati in parallelo e tentativi massimi per file nel batch.
const BATCH_PARALLEL: usize = 3;
const BATCH_MAX_ATTEMPTS: u32 = 2;

/// Scarica i ticket con BATCH_PARALLEL file alla volta. Un file ha al massimo BATCH_MAX_ATTEMPTS
/// tentativi, e nessun secondo tentativo su DOWNLOAD_CANCELLED o SHARE_INVALIDATED. Se `epoch`
/// cambia dall'avvio, i file non ancora partiti vanno in failed senza tentare.
async fn download_batch<F, Fut>(
    items: Vec<Ticket>,
    epoch: impl Fn() -> u64,
    download: F,
) -> (Vec<(Ticket, DownloadResult)>, Vec<Ticket>)
where
    F: Fn(Ticket, bool) -> Fut,
    Fut: std::future::Future<Output = Result<DownloadResult, String>>,
{
    use futures::StreamExt;

    let start = epoch();
    // Un file annullato per id (desktop, Android) ferma anche quelli non ancora partiti.
    let stopped = std::sync::atomic::AtomicBool::new(false);
    let stopped = &stopped;
    let epoch = &epoch;
    let download = &download;
    let outcomes: Vec<(Ticket, Option<DownloadResult>)> = futures::stream::iter(items)
        .map(|ticket| async move {
            for attempt in 1..=BATCH_MAX_ATTEMPTS {
                if epoch() != start || stopped.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                match download(ticket.clone(), attempt == BATCH_MAX_ATTEMPTS).await {
                    Ok(result) => return (ticket, Some(result)),
                    Err(e) => {
                        tracing::warn!("[Remote] tentativo {} fallito: {}", attempt, e);
                        if e == DOWNLOAD_CANCELLED || e == SHARE_INVALIDATED {
                            stopped.store(true, std::sync::atomic::Ordering::Relaxed);
                            break;
                        }
                        if e == crate::remote::DOWNLOAD_STALE {
                            break;
                        }
                    }
                }
            }
            (ticket, None)
        })
        .buffer_unordered(BATCH_PARALLEL)
        .collect()
        .await;

    let mut received = Vec::new();
    let mut failed = Vec::new();
    for (ticket, result) in outcomes {
        match result {
            Some(r) => received.push((ticket, r)),
            None => failed.push(ticket),
        }
    }
    (received, failed)
}

/// Scarica i ticket in un giro. Ritorna i file ricevuti e i ticket falliti.
pub(crate) fn download_tickets(
    tickets: Vec<Ticket>,
    save_path: &str,
) -> Result<(Vec<RemoteReceiveFile>, Vec<Ticket>), ApiError> {
    let save_dir = PathBuf::from(save_path);
    let state = get_state().clone();

    // I file partono BATCH_PARALLEL alla volta: il totale della sessione si fissa qui.
    crate::transfer_session::expect(tickets.len() as u64, tickets.iter().map(|t| t.file.size).sum());
    let batch = block_on_with_qos(async {
        let endpoint = match state.read().await.remote.as_ref() {
            Some(c) => c.endpoint.clone(),
            None => return Err(ApiError::Internal("remote not connected".into())),
        };
        let batch = download_batch(tickets, transfer::cancel_epoch, |ticket: Ticket, last: bool| {
            let endpoint = endpoint.clone();
            let save_dir = save_dir.clone();
            let state = state.clone();
            async move {
                let result = RemoteClient::download_file(&endpoint, &ticket, &save_dir, last)
                    .await
                    .map_err(|e| e.to_string())?;
                tracing::info!("[Remote] Downloaded {} bytes (transport: {})", result.bytes, result.transport);
                state.write().await.last_remote_transport = Some(result.transport.clone());
                Ok(result)
            }
        })
        .await;
        Ok(batch)
    });
    // Nessun file partito (client non connesso, ticket tutti falliti): l'attesa non resta
    // alla prossima sessione.
    crate::transfer_session::expect(0, 0);
    let (received, failed) = batch?;

    let received = received
        .into_iter()
        .map(|(ticket, r)| RemoteReceiveFile {
            id: ticket.file.id,
            name: r.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            size: r.bytes,
            path: Some(r.path.to_string_lossy().into_owned()),
        })
        .collect();
    Ok((received, failed))
}

#[cfg(test)]
mod download_batch_tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    fn item(i: usize) -> Ticket {
        serde_json::from_value(serde_json::json!({
            "relay": "https://relay.example",
            "share_id": "AB12CD",
            "node_id": "node",
            "addresses": [],
            "id": format!("{i:x}"),
            "name": format!("file{i}.bin"),
            "size": 1,
        }))
        .unwrap()
    }

    fn ok_result() -> DownloadResult {
        DownloadResult {
            bytes: 1,
            path: PathBuf::from("file.bin"),
            transport: "p2p".into(),
            predicted_transport: "p2p".into(),
        }
    }

    #[tokio::test]
    async fn runs_at_most_three_in_parallel() {
        let in_flight = Arc::new(AtomicUsize::new(0));
        let max_seen = Arc::new(AtomicUsize::new(0));
        let items = (0..6).map(item).collect();
        let (received, failed) = download_batch(items, || 0, {
            let in_flight = in_flight.clone();
            let max_seen = max_seen.clone();
            move |_req, _last| {
                let in_flight = in_flight.clone();
                let max_seen = max_seen.clone();
                async move {
                    let now = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                    max_seen.fetch_max(now, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    in_flight.fetch_sub(1, Ordering::SeqCst);
                    Ok(ok_result())
                }
            }
        })
        .await;
        assert_eq!(received.len(), 6);
        assert!(failed.is_empty());
        assert_eq!(max_seen.load(Ordering::SeqCst), BATCH_PARALLEL);
    }

    #[tokio::test]
    async fn retries_once_then_fails() {
        // Solo l'ultimo tentativo è `last`: quelli prima non emettono `transfer_failed` (BUG-33).
        let lasts = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (received, failed) = download_batch(vec![item(0)], || 0, {
            let lasts = lasts.clone();
            move |_req, last| {
                lasts.lock().unwrap().push(last);
                async move { Err::<DownloadResult, String>("boom".into()) }
            }
        })
        .await;
        assert!(received.is_empty());
        assert_eq!(failed.len(), 1);
        let mut expected = vec![false; BATCH_MAX_ATTEMPTS as usize - 1];
        expected.push(true);
        assert_eq!(*lasts.lock().unwrap(), expected);
    }

    #[tokio::test]
    async fn no_retry_on_cancelled() {
        let calls = Arc::new(AtomicUsize::new(0));
        let items = (0..1 + BATCH_PARALLEL).map(item).collect();
        let (received, failed) = download_batch(items, || 0, {
            let calls = calls.clone();
            move |_req, _last| {
                let calls = calls.clone();
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Err::<DownloadResult, String>(DOWNLOAD_CANCELLED.into())
                }
            }
        })
        .await;
        // Niente secondo tentativo, e il file in coda non parte più.
        assert!(received.is_empty());
        assert_eq!(failed.len(), 1 + BATCH_PARALLEL);
        assert!(calls.load(Ordering::SeqCst) <= BATCH_PARALLEL);
    }

    #[tokio::test]
    async fn stops_when_epoch_changes() {
        let epoch = Arc::new(AtomicU64::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let items = (0..5).map(item).collect();
        let (received, failed) = download_batch(
            items,
            {
                let epoch = epoch.clone();
                move || epoch.load(Ordering::SeqCst)
            },
            {
                let epoch = epoch.clone();
                let calls = calls.clone();
                move |_req, _last| {
                    let epoch = epoch.clone();
                    let calls = calls.clone();
                    async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        epoch.fetch_add(1, Ordering::SeqCst);
                        Err::<DownloadResult, String>("boom".into())
                    }
                }
            },
        )
        .await;
        assert!(received.is_empty());
        assert_eq!(failed.len(), 5);
        assert!(calls.load(Ordering::SeqCst) <= BATCH_PARALLEL);
    }
}

/// Scarica un solo file: `ticket_json` è un `Ticket`.
pub fn download_remote(ticket_json: &str, save_path: &str) -> Result<(), ApiError> {
    let ticket = serde_json::from_str(ticket_json).map_err(|e| ApiError::Internal(format!("invalid ticket: {}", e)))?;
    let (_, failed) = download_tickets(vec![ticket], save_path)?;
    if failed.is_empty() { Ok(()) } else { Err(ApiError::Internal("download failed".into())) }
}

pub fn get_last_remote_transport() -> Result<serde_json::Value, ApiError> {

    let state = get_state().clone();

    block_on_with_qos(async {
        let s = state.read().await;
        let transport = s.last_remote_transport.as_deref().unwrap_or("unknown");
        Ok(serde_json::json!({ "transport": transport }))
    })
}
