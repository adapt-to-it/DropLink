use crate::compression::{CompressionState, CompressionStatus};
use std::sync::Arc;
use crate::state::{block_on_with_qos, get_runtime, get_state, try_acquire_compression_slot};
use crate::types::{FileEntry, ShareResult};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use super::ApiError;

// ─── Password Protection ─────────────────────────────────────────

pub fn set_share_password(password: Option<String>) -> Result<(), ApiError> {

    let state = get_state().clone();

    let (required, locked, ack) = block_on_with_qos(async {
        let mut s = state.write().await;
        s.share_password = password.filter(|p| !p.is_empty());
        s.auth_tokens.clear();
        // Il relay tiene una copia della password della condivisione remota attiva.
        let password = s.share_password.clone();
        let ack = match s.remote.as_mut() {
            Some(client) => client.publish_password(password).await,
            None => None,
        };
        (s.require_password, s.password_locked(), ack)
    });

    after_password_change(required, locked);
    if let Some(ack) = ack {
        super::remote_share::close_unless_protected(ack);
    }
    Ok(())
}

/// "Password obbligatoria": con `required` e password vuota la condivisione resta chiusa
/// (vedi `CoreState::password_locked`). Emette `share_password_state`.
pub fn set_require_password(required: bool) -> Result<(), ApiError> {

    let state = get_state().clone();

    let locked = block_on_with_qos(async {
        let mut s = state.write().await;
        s.require_password = required;
        s.password_locked()
    });

    after_password_change(required, locked);
    Ok(())
}

/// Dopo un cambio di password, a lock rilasciato: emette `share_password_state`
/// e lascia al link remoto la sua reazione.
fn after_password_change(required: bool, locked: bool) {
    crate::event_bus::emit(crate::event_bus::DropLinkEvent::SharePasswordState { required, locked });
    super::remote_share::password_changed(locked);
}

pub fn share_file(path: &Path) -> Result<ShareResult, ApiError> {
    if !path.exists() {
        return Err(ApiError::Code(crate::error_code::FILE_NOT_FOUND));
    }
    // Una cartella non ha byte da servire: passa da `share_files`.
    if path.is_dir() {
        return Err(ApiError::Code(crate::error_code::IS_DIRECTORY));
    }

    // Clear rejection flags from previous cancel so new share works
    crate::transfer::clear_rejections();
    let state = get_state().clone();

    block_on_with_qos(async {
        let mut s = state.write().await;

        // Il file scratch di un archivio virtuale è già condiviso: riusa quell'id.
        if let Some((id, sf)) = s.shared_files.iter().find(|(_, f)| f.vzip.is_some() && f.path == path) {
            return Ok(ShareResult { url: sf.entry.url.clone(), file_id: id.clone() });
        }

        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "file".to_string());

        let file_size = tokio::fs::metadata(path)
            .await
            .map(|m| m.len())
            .unwrap_or(0);

        let mime = mime_guess::from_path(path)
            .first_or_octet_stream()
            .to_string();

        let (file_id, url) = s.register_shared_file(path.to_path_buf(), file_name, file_size, mime);

        s.notify_discovery_status();

        Ok(ShareResult { url, file_id })
    })
}

pub fn stop_all_sharing() -> Result<(), ApiError> {
    crate::transfer::release_resume_holds();

    let state = get_state().clone();

    block_on_with_qos(async {
        let mut s = state.write().await;
        s.remove_temp_shares();
        s.shared_files.clear();
        s.notify_discovery_status();
    });

    Ok(())
}

pub fn list_shared() -> Result<Vec<FileEntry>, ApiError> {

    let state = get_state().clone();

    block_on_with_qos(async {
        let s = state.read().await;
        Ok(s.shared_files.values().map(|f| f.entry.clone()).collect())
    })
}

// ─── Multi-File Compression + Sharing ────────────────────────────

pub fn share_files(paths: &[PathBuf], archive_name: &str) -> Result<(), ApiError> {
    let t_entry = std::time::Instant::now();
    for p in paths {
        if !p.exists() {
            return Err(ApiError::Internal(format!(
                "file not found: {}",
                p.display()
            )));
        }
    }

    if !try_acquire_compression_slot() {
        return Err(ApiError::Internal("compression already in progress".into()));
    }

    // Lo scratch (intestazioni e dati compressi) sta accanto ai file, sullo
    // stesso disco; `beside` ripiega sul temp dir dove la cartella non è scrivibile.
    let zip_name = format!("{}.zip", archive_name);
    let mut output_path = crate::paths::beside(&paths[0], &format!("{}.droplink.part", archive_name));
    // Stessa cartella già condivisa: lo scratch della prima resta intatto.
    if block_on_with_qos(async { get_state().read().await.shared_files.values().any(|f| f.path == output_path) }) {
        output_path = crate::paths::beside(&paths[0], &format!("{}.{}.droplink.part", archive_name, uuid::Uuid::new_v4()));
    }
    let rt = get_runtime();
    let state = get_state().clone();

    let cancelled_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancelled_for_task = cancelled_flag.clone();
    let file_paths = paths.to_vec();
    let file_paths_len = file_paths.len();

    block_on_with_qos(async {
        let mut s = state.write().await;
        s.compression_cancelled = Some(cancelled_flag);
        s.compression_result = None;
        s.compression_status = CompressionStatus {
            state: CompressionState::Compressing,
            progress: 0.0,
            current_file: String::new(),
            processed: 0,
            total: file_paths_len,
            error_message: None,
            file_path: None,
        };
    });

    tracing::info!(
        "[ShareFiles] setup done in {:.3}s (paths={})",
        t_entry.elapsed().as_secs_f64(),
        file_paths_len
    );

    let state_for_task = state.clone();
    let output_for_task = output_path.clone();

    rt.spawn(async move {
        let t_task_start = std::time::Instant::now();
        // Canale async per drenare i progress senza block_on annidato in spawn_blocking.
        let (tx_prog, mut rx_prog) =
            tokio::sync::mpsc::unbounded_channel::<CompressionStatus>();

        // Drain task: riceve progress, emette evento e aggiorna stato.
        // Conta emissioni per diagnostica overhead evento.
        let state_drain = state_for_task.clone();
        let drain_task = tokio::spawn(async move {
            let mut emitted: u64 = 0;
            let t_drain_start = std::time::Instant::now();
            while let Some(status) = rx_prog.recv().await {
                crate::event_bus::emit(crate::event_bus::DropLinkEvent::CompressionProgress {
                    progress: status.progress,
                    current_file: status.current_file.clone(),
                    processed: status.processed,
                    total: status.total,
                });
                let mut s = state_drain.write().await;
                s.compression_status = status;
                emitted += 1;
            }
            tracing::info!(
                "[ShareFiles] drain: {} progress events in {:.3}s",
                emitted,
                t_drain_start.elapsed().as_secs_f64()
            );
        });

        let t_compress_start = std::time::Instant::now();
        let tx_prog_clone = tx_prog.clone();
        let result = tokio::task::spawn_blocking(move || {
            let built = crate::vzip::VirtualZip::build(
                &file_paths,
                &output_for_task,
                &cancelled_for_task,
                |status| {
                    let _ = tx_prog_clone.send(status);
                },
            );
            crate::state::release_compression_slot();
            built
        })
        .await;
        tracing::info!(
            "[ShareFiles] compress() returned in {:.3}s",
            t_compress_start.elapsed().as_secs_f64()
        );

        drop(tx_prog);
        let t_drain_wait = std::time::Instant::now();
        let _ = drain_task.await;
        tracing::info!(
            "[ShareFiles] drain_task joined in {:.3}s",
            t_drain_wait.elapsed().as_secs_f64()
        );

        let t_finalize = std::time::Instant::now();
        let mut s = state_for_task.write().await;
        s.compression_cancelled = None;

        match result {
            Ok(Ok(vz)) => {
                let zip_path = vz.scratch_path().to_path_buf();
                let zip_path_str = zip_path.to_string_lossy().to_string();
                let file_name = zip_name;

                let file_size = vz.size();

                let (file_id, url) = s.register_shared_file(
                    zip_path,
                    file_name,
                    file_size,
                    "application/zip".to_string(),
                );
                if let Some(sf) = s.shared_files.get_mut(&file_id) {
                    sf.vzip = Some(Arc::new(vz));
                }

                s.compression_result = Some(ShareResult { url, file_id });
                s.compression_status.state = CompressionState::Completed;
                s.compression_status.progress = 1.0;
                s.compression_status.file_path = Some(zip_path_str);

                crate::event_bus::emit(crate::event_bus::DropLinkEvent::CompressionCompleted {
                    file_id: s
                        .compression_result
                        .as_ref()
                        .map(|r| r.file_id.clone())
                        .unwrap_or_default(),
                    url: s
                        .compression_result
                        .as_ref()
                        .map(|r| r.url.clone())
                        .unwrap_or_default(),
                    file_path: s.compression_status.file_path.clone().unwrap_or_default(),
                    size: file_size,
                });

                s.notify_discovery_status();

                tracing::info!(
                    "[ShareFiles] finalize (register + emit + notify) in {:.3}s, total task {:.3}s",
                    t_finalize.elapsed().as_secs_f64(),
                    t_task_start.elapsed().as_secs_f64()
                );
            }
            Ok(Err(e)) => {
                let err_msg = e.to_string();
                if err_msg.contains("cancellata") {
                    s.compression_status.state = CompressionState::Cancelled;
                    s.compression_status.file_path = None;
                    crate::event_bus::emit(crate::event_bus::DropLinkEvent::CompressionFailed {
                        error: "cancelled".into(),
                    });
                } else {
                    tracing::error!("[Compression] Failed: {}", err_msg);
                    s.compression_status.state = CompressionState::Failed;
                    s.compression_status.error_message = Some(err_msg.clone());
                    s.compression_status.file_path = None;
                    crate::event_bus::emit(crate::event_bus::DropLinkEvent::CompressionFailed {
                        error: err_msg,
                    });
                }
            }
            Err(e) => {
                let err_msg = format!("task panicked: {}", e);
                tracing::error!("[Compression] Task failed: {}", err_msg);
                s.compression_status.state = CompressionState::Failed;
                s.compression_status.error_message = Some(err_msg.clone());
                s.compression_status.file_path = None;
                crate::event_bus::emit(crate::event_bus::DropLinkEvent::CompressionFailed {
                    error: err_msg,
                });
            }
        }
        // Nota: lo slot è già stato rilasciato dal CompressionGuard::Drop dentro compress().
    });

    Ok(())
}


pub fn get_compression_status() -> Result<serde_json::Value, ApiError> {

    let state = get_state().clone();

    block_on_with_qos(async {
        let s = state.read().await;
        let mut obj = serde_json::json!({
            "state": s.compression_status.state,
            "progress": s.compression_status.progress,
            "current_file": s.compression_status.current_file,
            "processed": s.compression_status.processed,
            "total": s.compression_status.total,
        });

        if matches!(s.compression_status.state, CompressionState::Completed) {
            if let Some(ref result) = s.compression_result {
                obj["url"] = serde_json::json!(result.url);
                obj["file_id"] = serde_json::json!(result.file_id);
                if let Some(sf) = s.shared_files.get(&result.file_id) {
                    obj["size"] = serde_json::json!(sf.entry.size);
                }
            }
            if let Some(ref fp) = s.compression_status.file_path {
                obj["file_path"] = serde_json::json!(fp);
            }
        }

        if let Some(ref err) = s.compression_status.error_message {
            obj["error"] = serde_json::json!(err);
        }

        Ok(obj)
    })
}

pub fn cancel_compression() -> Result<(), ApiError> {

    let state = get_state().clone();

    block_on_with_qos(async {
        let s = state.read().await;
        if let Some(ref flag) = s.compression_cancelled {
            flag.store(true, Ordering::SeqCst);
        }
    });

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::state::CoreState;
    use crate::types::CoreConfig;

    #[test]
    fn password_locked_four_combinations() {
        let mut s = CoreState::new(CoreConfig::default());
        // (obbligatoria, password): (no, none) (sì, none) (sì, sì) (no, sì)
        assert!(!s.password_locked());
        s.require_password = true;
        assert!(s.password_locked());
        s.share_password = Some("segreta".into());
        assert!(!s.password_locked());
        s.require_password = false;
        assert!(!s.password_locked());
    }
}
