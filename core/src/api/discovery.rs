#[cfg(feature = "local-network")]
use crate::discovery::Discovery;
#[cfg(feature = "local-network")]
use crate::state::{block_on_with_qos, get_runtime, get_state};
use std::sync::atomic::Ordering;
#[cfg(feature = "local-network")]
use super::ApiError;

#[cfg(feature = "local-network")]
pub fn start_discovery(display_name: &str) -> Result<(), ApiError> {

    let state = get_state().clone();
    let name = display_name.to_string();

    block_on_with_qos(async {
        let mut s = state.write().await;

        // Persist display_name so service_lifecycle::restart_mdns_rust()
        // può ri-annunciare senza che la UI ripassi il nome.
        // Skip se vuoto per non azzerare un nome già valido; scritto sotto
        // il check idempotente così un start_discovery redundant non
        // riscrive la config in modo silenzioso quando il daemon è già vivo.
        if s.discovery.is_some() {
            if !name.is_empty() {
                s.config.display_name = name.clone();
            }
            return Ok(());
        }
        if !name.is_empty() {
            s.config.display_name = name.clone();
        }

        let port = s.config.port;

        match Discovery::new() {
            Ok(mut d) => {
                d.announce(&name, port)
                    .map_err(|e| ApiError::Internal(e.to_string()))?;
                s.discovery = Some(d);
                Ok(())
            }
            Err(e) => Err(ApiError::Internal(e.to_string())),
        }
    })
}

#[cfg(feature = "local-network")]
pub fn stop_discovery() -> Result<(), ApiError> {
    #[cfg(feature = "dev-tuning")]
    let _timer = crate::dev_api::StopDiscoveryTimer::start();
    // Stop browsing first to avoid browse loop using a shutting-down daemon
    let _ = stop_browsing();

    let state = get_state().clone();

    block_on_with_qos(async {
        let mut s = state.write().await;
        s.browse_cancel.store(true, Ordering::SeqCst);
        // Graceful shutdown: goodbye packets + stop daemon
        if let Some(d) = s.discovery.take() {
            d.shutdown();
        }
        tracing::info!("[DropLink Core] Discovery stopped");
    });

    Ok(())
}

#[cfg(feature = "local-network")]
pub fn start_browsing() -> Result<(), ApiError> {
    let rt = get_runtime();
    let state = get_state().clone();

    let browse_data = block_on_with_qos(async {
        let mut s = state.write().await;

        let d = match s.discovery.as_ref() {
            Some(d) => d,
            None => return None,
        };

        let receiver = match d.browse() {
            Ok(r) => r,
            Err(_) => return None,
        };

        let devices = d.devices_handle();
        let own_instance_id = d.instance_id().to_string();

        // Signal cancellation to old loop/monitor (if any)
        s.browse_cancel.store(true, Ordering::SeqCst);
        // Create a new Arc for the new loop — the old monitor sees
        // only its Arc (now with cancel=true) and terminates autonomously.
        let new_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        s.browse_cancel = new_cancel.clone();

        Some((receiver, devices, own_instance_id, new_cancel))
    });

    let (receiver, devices, own_instance_id, cancel) = match browse_data {
        Some(data) => data,
        None => return Err(ApiError::DiscoveryNotStarted),
    };

    crate::peer_manager::set_own_instance_id(own_instance_id.clone());
    crate::spawn_monitored_browse(rt, state, receiver, devices, own_instance_id, cancel);

    // start_heartbeat_loop gestisce internamente il token di cancellazione
    // e cancella eventuali loop precedenti (previene i leak di task).
    crate::peer_manager::start_heartbeat_loop(rt);

    tracing::info!("[DropLink Core] Browse loop + heartbeat started (monitored)");
    Ok(())
}

#[cfg(feature = "local-network")]
pub fn stop_browsing() -> Result<(), ApiError> {
    crate::state::browse_alive_flag().store(false, Ordering::SeqCst);
    let state = get_state().clone();

    block_on_with_qos(async {
        let s = state.read().await;
        s.browse_cancel.store(true, Ordering::SeqCst);
        // Clear device cache to avoid stale entries
        if let Some(ref d) = s.discovery {
            d.devices_handle().lock().unwrap().clear();
        }
    });

    tracing::info!("[DropLink Core] Browse stop requested");
    Ok(())
}

pub fn browse_health() -> bool {
    crate::state::browse_alive_flag().load(Ordering::SeqCst)
}

#[cfg(feature = "local-network")]
pub fn get_discovered_devices() -> Result<serde_json::Value, ApiError> {

    let state = get_state().clone();

    block_on_with_qos(async {
        let s = state.read().await;
        match s.discovery.as_ref() {
            Some(d) => {
                let devices = d.get_devices();
                Ok(serde_json::to_value(&devices).unwrap_or(serde_json::json!([])))
            }
            None => Ok(serde_json::json!([])),
        }
    })
}

#[cfg(feature = "local-network")]
pub fn register_alias(alias_name: &str) -> Result<(), ApiError> {

    let state = get_state().clone();
    let name = alias_name.to_string();

    block_on_with_qos(async {
        let mut s = state.write().await;
        let port = s.config.port;
        match s.discovery.as_mut() {
            Some(d) => d
                .register_alias(&name, port)
                .map_err(|e| ApiError::Internal(e.to_string())),
            None => Err(ApiError::DiscoveryNotStarted),
        }
    })
}

/// Rende il dispositivo visibile o invisibile ai vicini senza fermare la ricerca:
/// toglie o ripubblica solo l'annuncio mDNS. Il flag vale anche per i ri-annunci automatici.
#[cfg(feature = "local-network")]
pub fn set_discoverable(discoverable: bool) -> Result<(), ApiError> {
    crate::state::set_discoverable(discoverable);
    let state = get_state().clone();
    block_on_with_qos(async {
        let mut s = state.write().await;
        let Some(d) = s.discovery.as_mut() else { return Ok(()) }; // applicato al prossimo start_discovery
        let res = if discoverable {
            let (name, port) = d.announce_params();
            d.announce(&name, port)
        } else {
            d.unannounce()
        };
        res.map_err(|e| ApiError::Internal(e.to_string()))
    })
}

#[cfg(feature = "local-network")]
pub fn unregister_alias() -> Result<(), ApiError> {

    let state = get_state().clone();

    block_on_with_qos(async {
        let mut s = state.write().await;
        match s.discovery.as_mut() {
            Some(d) => d
                .unregister_alias()
                .map_err(|e| ApiError::Internal(e.to_string())),
            None => Err(ApiError::DiscoveryNotStarted),
        }
    })
}
