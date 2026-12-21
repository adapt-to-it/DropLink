use crate::server;
use crate::state::{block_on_with_qos, get_state};
use super::ApiError;

pub fn enable_receiving(save_path: &std::path::Path) -> Result<(), ApiError> {
    if !save_path.is_dir() {
        return Err(ApiError::Code(crate::error_code::INVALID_SETTING));
    }

    // Clear rejection flags from previous cancel so new receiving works
    crate::transfer::clear_rejections();
    let state = get_state().clone();
    let path = save_path.to_path_buf();

    block_on_with_qos(async {
        let mut s = state.write().await;
        s.receiving_enabled = true;
        s.receive_save_path = Some(path.clone());
        s.notify_discovery_status();
        drop(s);
        // Cleanup stale partial uploads from previous sessions
        server::cleanup_stale_partials(&path).await;
    });

    Ok(())
}

pub fn disable_receiving() -> Result<(), ApiError> {

    let state = get_state().clone();

    block_on_with_qos(async {
        let mut s = state.write().await;
        s.receiving_enabled = false;
        s.received_files.clear();
        s.active_transfers.clear();
        s.notify_discovery_status();
    });

    Ok(())
}

/// JSON degli upload in ricezione attivi. I bytes vivono nel registry
/// unificato (`transfer::get_entry`): `ActiveTransfer` tiene solo i
/// metadati statici, zero stato duplicato da aggiornare sul hot path.
fn active_transfers_json(s: &crate::state::CoreState) -> Vec<serde_json::Value> {
    use std::sync::atomic::Ordering;
    s.active_transfers
        .values()
        .map(|t| {
            let bytes_received = crate::transfer::get_entry(&t.id)
                .map(|e| e.tracker.bytes_transferred.load(Ordering::Relaxed))
                .unwrap_or(0);
            let progress = match t.total_bytes {
                Some(total) if total > 0 => (bytes_received as f64 / total as f64).min(1.0),
                _ => -1.0,
            };
            serde_json::json!({
                "id": t.id,
                "name": t.name,
                "bytes_received": bytes_received,
                "total_bytes": t.total_bytes,
                "progress": progress,
                "elapsed_secs": t.started_at.elapsed().as_secs(),
            })
        })
        .collect()
}

pub fn get_receiving_status() -> Result<serde_json::Value, ApiError> {

    let state = get_state().clone();

    block_on_with_qos(async {
        let s = state.read().await;

        let files: Vec<serde_json::Value> = s
            .received_files
            .iter()
            .map(|f| {
                serde_json::json!({
                    "name": f.name,
                    "size": f.size,
                    "elapsed_secs": f.received_at.elapsed().as_secs(),
                })
            })
            .collect();

        let active = active_transfers_json(&s);

        Ok(serde_json::json!({
            "enabled": s.receiving_enabled,
            "save_path": s.receive_save_path.as_ref().map(|p| p.to_string_lossy().to_string()),
            "received_count": s.received_total_count,
            "files": files,
            "active_transfers": active,
            "local_ip": s.local_ip,
            "https_url": crate::lan_cert::https_base(&s.local_ip, s.config.port),
        }))
    })
}

/// Versione leggera chiamata on-demand (es. riconciliazione post-background).
/// Omette `received_files` per ridurre il lock contention durante ricezione attiva.
pub fn get_receiving_status_poll() -> Result<serde_json::Value, ApiError> {
    let state = get_state().clone();

    block_on_with_qos(async {
        let s = state.read().await;

        let active = active_transfers_json(&s);

        Ok(serde_json::json!({
            "received_count": s.received_total_count,
            "active_transfers": active,
            "local_ip": s.local_ip,
            "https_url": crate::lan_cert::https_base(&s.local_ip, s.config.port),
        }))
    })
}
