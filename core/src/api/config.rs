#[cfg(feature = "local-network")]
use crate::discovery::Discovery;
use crate::server;
use crate::state::{block_on_with_qos, get_state};
#[cfg(feature = "local-network")]
use crate::state::get_runtime;
use crate::types::CoreConfig;
#[cfg(feature = "local-network")]
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use super::ApiError;

/// Cancella lo stato residuo del PeerManager durante il restart di Discovery.
///
/// Quando la porta o il display_name cambiano in `update_config`, il vecchio
/// `Discovery` viene spento e ne viene creato uno nuovo. I peer già confermati
/// restano però in `peer_manager::peers` con IP/porta obsoleti e il
/// `heartbeat_loop` continua a girare con il token di cancellazione vecchio.
///
/// Questa funzione ripristina lo stato a "pulito":
/// 1. rimuove peer e pinging in corso;
/// 2. cancella il loop heartbeat corrente.
///
/// Il nuovo heartbeat verrà avviato dopo `spawn_monitored_browse`.
#[cfg(feature = "local-network")]
fn reset_discovery_state() {
    crate::peer_manager::clear();
    crate::peer_manager::cancel_heartbeat();
}

pub fn get_display_name() -> String {
    let state = get_state().clone();
    block_on_with_qos(async {
        state.read().await.config.display_name.clone()
    })
}

pub fn set_display_name(name: &str) -> Result<(), ApiError> {
    if name.is_empty() {
        return Err(ApiError::Code(crate::error_code::INVALID_SETTING));
    }

    // Update CoreState.config.display_name + re-announce mDNS
    let state = get_state().clone();

    block_on_with_qos(async {
        let mut s = state.write().await;
        s.config.display_name = name.to_string();

        // Re-announce mDNS with new name (without full restart)
        #[cfg(feature = "local-network")]
        {
            let port = s.config.port;
            if let Some(ref mut d) = s.discovery {
                let _ = d.announce(name, port);
            }
        }
    });

    Ok(())
}

/// Imposta se il dispositivo accetta nuove connessioni dai peer.
/// Quando false, /health risponde 503 e /api/ping riporta status "busy".
pub fn set_accepting_peers(accepting: bool) -> Result<(), ApiError> {
    crate::state::set_accepting_peers(accepting);
    Ok(())
}

/// Abilita/disabilita la modalità ZIP-only per la web UI.
pub fn set_zip_only_web(enabled: bool) -> Result<(), ApiError> {
    crate::state::set_zip_only_web(enabled);
    Ok(())
}

pub fn get_config() -> Result<serde_json::Value, ApiError> {

    let state = get_state().clone();

    block_on_with_qos(async {
        let s = state.read().await;
        serde_json::to_value(&s.config).map_err(|e| ApiError::Internal(e.to_string()))
    })
}

/// La porta TCP si può prendere. Come il server vero si usa SO_REUSEADDR, così le connessioni
/// in TIME-WAIT non contano (BUG-34). Con SO_REUSEADDR macOS lascerebbe legare `[::]` accanto
/// a un'app in ascolto su `0.0.0.0`: si prova anche IPv4. Su Windows SO_REUSEADDR prenderebbe
/// una porta in ascolto, e i TIME-WAIT non bloccano il bind: lì resta il solo bind semplice.
fn port_free(port: u16) -> bool {
    let bind = |s: socket2::Socket, a: std::net::SocketAddr| {
        // Non su Windows: lì SO_REUSEADDR lascerebbe prendere una porta già in ascolto.
        #[cfg(not(windows))]
        let _ = s.set_reuse_address(true);
        s.bind(&a.into()).is_ok()
    };
    let v4 = || socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None);
    crate::server::wildcard_socket(socket2::Type::STREAM, port).is_ok_and(|(s, a)| bind(s, a))
        && (cfg!(windows) || v4().is_ok_and(|s| bind(s, std::net::SocketAddr::from(([0, 0, 0, 0], port)))))
}

pub fn update_config(config_json: &str) -> Result<bool, ApiError> {
    let state = get_state().clone();
    let current = block_on_with_qos(async { state.read().await.config.clone() });
    let new_config = merge_config(&current, config_json)?;
    // Porta occupata da un'altra app: errore subito, prima di spegnere il server (BUG-26).
    if new_config.port != current.port && !port_free(new_config.port) {
        return Err(ApiError::Code(crate::error_code::PORT_IN_USE));
    }

    block_on_with_qos(async {
        let needs_restart;
        #[cfg(feature = "local-network")]
        let needs_discovery_restart;
        #[cfg(feature = "local-network")]
        let had_discovery;

        // Read lock: compare config
        {
            let s = state.read().await;
            let old = &s.config;
            needs_restart = new_config.port != old.port
                || new_config.max_upload_size_mb != old.max_upload_size_mb
                || new_config.enable_https != old.enable_https;
            #[cfg(feature = "local-network")]
            {
                needs_discovery_restart =
                    new_config.port != old.port || new_config.display_name != old.display_name;
                had_discovery = s.discovery.is_some();
            }
        }

        // Write lock: apply new config
        {
            let mut s = state.write().await;
            s.config = new_config.clone();
        }

        if needs_restart {
            // Cancel current server
            {
                let s = state.read().await;
                s.cancel_token.cancel();
                // Gli accept loop HTTP e QUIC ascoltano token propri (service_lifecycle):
                // senza questi il server vecchio resta in ascolto sulla porta vecchia (BUG-27).
                s.http_accept_cancel.cancel();
                s.quic_accept_cancel.cancel();
            }

            // Wait for shutdown
            tokio::time::sleep(Duration::from_millis(200)).await;

            // Create new cancel token and re-spawn server
            let state_clone = state.clone();
            {
                let mut s = state.write().await;
                s.cancel_token = CancellationToken::new();
                s.http_accept_cancel = CancellationToken::new();
                s.quic_accept_cancel = CancellationToken::new();
            }

            let handle = tokio::runtime::Handle::current();
            handle.spawn(async move {
                if let Err(e) = server::start(state_clone).await {
                    tracing::error!("[DropLink Core] Server restart error: {}", e);
                }
            });

            tracing::info!(
                "[DropLink Core] Server restarted on port {}",
                new_config.port
            );
        }

        #[cfg(feature = "local-network")]
        if had_discovery && needs_discovery_restart {
            let mut s = state.write().await;

            // Stop browse loop
            s.browse_cancel.store(true, Ordering::SeqCst);

            // Salva instance_id prima dello shutdown per evitare istanze fantasma mDNS
            let old_instance_id = s
                .discovery
                .as_ref()
                .map(|d| d.instance_id().to_string());

            // Graceful shutdown: goodbye packets + stop daemon
            if let Some(d) = s.discovery.take() {
                d.shutdown();
            }

            // Pulisci PeerManager: i peer con vecchio port/IP non sono più validi.
            // Cancella anche l'heartbeat loop corrente: verrà riavviato dopo che
            // `spawn_monitored_browse` avrà istanziato il nuovo browse loop.
            reset_discovery_state();

            // Create new discovery reusing same instance_id
            let port = s.config.port;
            let name = s.config.display_name.clone();

            let discovery_result = if let Some(id) = old_instance_id {
                Discovery::with_instance_id(id)
            } else {
                Discovery::new()
            };
            match discovery_result {
                Ok(mut d) => {
                    if d.announce(&name, port).is_ok() {
                        // Restart browse loop with new discovery
                        if let Ok(receiver) = d.browse() {
                            let devices = d.devices_handle();
                            let own_instance_id = d.instance_id().to_string();
                            s.browse_cancel.store(false, Ordering::SeqCst);
                            let cancel = s.browse_cancel.clone();

                            crate::spawn_monitored_browse(
                                get_runtime(), state.clone(), receiver, devices, own_instance_id, cancel,
                            );
                            // `spawn_monitored_browse` non avvia l'heartbeat (vedi
                            // `api::discovery::start_browsing`): riavviamolo qui
                            // con un nuovo cancel token globale. `start_heartbeat_loop`
                            // cancella internamente eventuali loop residui.
                            crate::peer_manager::start_heartbeat_loop(get_runtime());
                            tracing::info!("[DropLink Core] Browse loop restarted (monitored) + heartbeat");
                        }

                        s.discovery = Some(d);
                        tracing::info!(
                            "[DropLink Core] Discovery re-announced as '{}' on port {}",
                            name,
                            port
                        );
                    }
                }
                Err(e) => {
                    tracing::error!("[DropLink Core] Discovery re-creation error: {}", e);
                }
            }
        }

        #[cfg(feature = "local-network")]
        return Ok(needs_restart || needs_discovery_restart);
        #[cfg(not(feature = "local-network"))]
        Ok(needs_restart)
    })
}

/// Returns `(connection_type, ssid, service_name)` using platform-specific commands.
/// On macOS these are handled by the Swift layer, so we return `None` for all fields.
fn get_platform_network_details() -> (Option<String>, Option<String>, Option<String>) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;

        // Try to get WiFi SSID from netsh
        if let Ok(output) = std::process::Command::new("netsh")
            .args(["wlan", "show", "interfaces"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            let stdout = String::from_utf8_lossy(&output.stdout);
            for line in stdout.lines() {
                let trimmed = line.trim();
                // Match "SSID" but not "BSSID"
                if trimmed.starts_with("SSID") && !trimmed.starts_with("BSSID") {
                    if let Some(val) = trimmed.split(':').nth(1) {
                        let ssid = val.trim().to_string();
                        if !ssid.is_empty() {
                            return (Some("wifi".into()), Some(ssid), None);
                        }
                    }
                }
            }
        }
        // No WiFi — assume ethernet
        (Some("ethernet".into()), None, None)
    }

    #[cfg(target_os = "linux")]
    {
        // Try iwgetid for WiFi SSID
        if let Ok(output) = std::process::Command::new("iwgetid").arg("-r").output() {
            let ssid = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !ssid.is_empty() {
                return (Some("wifi".into()), Some(ssid), None);
            }
        }
        // Fallback: nmcli
        if let Ok(output) = std::process::Command::new("nmcli")
            .args(["-t", "-f", "NAME,TYPE", "connection", "show", "--active"])
            .output()
        {
            let stdout = String::from_utf8_lossy(&output.stdout);
            for line in stdout.lines() {
                let parts: Vec<&str> = line.split(':').collect();
                if parts.len() >= 2 {
                    let name = parts[0];
                    let conn_type = parts[1];
                    if conn_type.contains("wireless") || conn_type.contains("wifi") {
                        return (Some("wifi".into()), Some(name.to_string()), None);
                    } else if conn_type.contains("ethernet") {
                        return (Some("ethernet".into()), None, Some(name.to_string()));
                    }
                }
            }
        }
        (None, None, None)
    }

    #[cfg(target_os = "macos")]
    {
        // Handled by Swift layer
        (None, None, None)
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        (None, None, None)
    }
}

pub fn get_network_info() -> Result<serde_json::Value, ApiError> {
    use crate::network::snapshot::ConnectionType;

    // Fast path: if the network orchestrator already has a snapshot, build the
    // response from it without acquiring the state lock or running shell commands.
    if let Some(snap) = crate::state::network_orchestrator().last_snapshot() {
        let mut info = serde_json::json!({
            "local_ip": snap.local_ip.map(|ip| ip.to_string()).unwrap_or_default(),
            "hostname": snap.hostname,
        });
        let ct_str = match snap.connection_type {
            ConnectionType::Wifi     => Some("wifi"),
            ConnectionType::Ethernet => Some("ethernet"),
            ConnectionType::Cellular => Some("cellular"),
            ConnectionType::Loopback => Some("loopback"),
            ConnectionType::Other    => Some("other"),
            ConnectionType::None     => None,
        };
        if let Some(ct) = ct_str {
            info["connection_type"] = serde_json::json!(ct);
        }
        if let Some(ssid_val) = snap.ssid {
            info["ssid"] = serde_json::json!(ssid_val);
        }
        if let Some(sn) = snap.service_name {
            info["service_name"] = serde_json::json!(sn);
        }
        return Ok(info);
    }

    let state = get_state().clone();

    // Collect platform network details outside the state lock (may run shell commands on Windows/Linux)
    let (connection_type, ssid, service_name) = get_platform_network_details();

    block_on_with_qos(async {
        let s = state.read().await;

        #[cfg(target_os = "windows")]
        let hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "unknown".to_string());

        #[cfg(not(target_os = "windows"))]
        let hostname = {
            let mut buf = [0u8; 256];
            if unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) } == 0
            {
                let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                String::from_utf8_lossy(&buf[..len]).to_string()
            } else {
                "unknown".to_string()
            }
        };

        let mut info = serde_json::json!({
            "local_ip": s.local_ip,
            "https_url": crate::lan_cert::https_base(&s.local_ip, s.config.port),
            "hostname": hostname,
        });

        if let Some(ct) = connection_type {
            info["connection_type"] = serde_json::json!(ct);
        }
        if let Some(ssid_val) = ssid {
            info["ssid"] = serde_json::json!(ssid_val);
        }
        if let Some(sn) = service_name {
            info["service_name"] = serde_json::json!(sn);
        }

        Ok(info)
    })
}

#[cfg(feature = "local-network")]
pub fn check_ap_isolation() -> Result<serde_json::Value, ApiError> {
    use crate::network::snapshot::{APisolationStatus, APisolationVerdict, Confidence};
    let orch = crate::state::network_orchestrator();
    let verdict = orch
        .last_snapshot()
        .map(|s| s.ap_isolation)
        .unwrap_or_else(|| APisolationVerdict {
            status: APisolationStatus::Unknown,
            confidence: Confidence::Low,
            signals: vec![],
            elapsed_ms: 0,
        });
    serde_json::to_value(&verdict).map_err(|e| ApiError::Internal(e.to_string()))
}

// ── Tests ───────────────────────────────────────────────────
//
// Questi test coprono `reset_discovery_state`, la sequenza di pulizia
// usata da `update_config` quando il ramo `needs_discovery_restart` è
// attivo (vedi TASK-D del piano 2026-04-09-discovery-heartbeat-fixes).
//
/// Applica alla config corrente solo i campi presenti nel JSON; quelli sconosciuti si ignorano.
/// Android manda una config parziale (senza `max_upload_size_mb` né `enable_https`).
fn merge_config(current: &CoreConfig, config_json: &str) -> Result<CoreConfig, ApiError> {
    let err = |e: serde_json::Error| {
        tracing::warn!("[Config] config parse error: {}", e);
        ApiError::Code(crate::error_code::INVALID_SETTING)
    };
    let mut merged = serde_json::to_value(current).map_err(err)?;
    let patch: serde_json::Map<String, serde_json::Value> = serde_json::from_str(config_json).map_err(err)?;
    for (k, v) in patch {
        merged[k] = v;
    }
    serde_json::from_value(merged).map_err(err)
}

#[cfg(test)]
mod merge_tests {
    use super::*;

    /// Il JSON che Android costruisce in `serializeConfig` (JniCoreBridge.kt).
    #[test]
    fn config_parziale_di_android() {
        let current = CoreConfig {
            port: 8080, display_name: "vecchio".into(), max_upload_size_mb: 4096,
            enable_https: true, web_ui_path: Some("/web".into()),
            max_concurrent_downloads: 5, max_concurrent_uploads: 3,
        };
        let android = r#"{"display_name":"Pixel","port":8081,"accepting_peers":true,"require_password":false,"discoverable":true,"auto_accept":false,"save_directory":"/x"}"#;
        let c = merge_config(&current, android).unwrap();
        assert_eq!((c.display_name.as_str(), c.port), ("Pixel", 8081));
        assert_eq!((c.max_upload_size_mb, c.enable_https), (4096, true));
        assert_eq!(c.web_ui_path.as_deref(), Some("/web"));
    }
}

// Testare direttamente `update_config` con un cambio porta è
// proibitivo: richiederebbe bootstrap di Discovery + server HTTP,
// quindi isoliamo la sequenza pericolosa in un helper e copriamo
// quella.

#[cfg(all(test, feature = "local-network"))]
mod tests {
    use std::sync::{Mutex, OnceLock};

    // I test condividono il PeerManager globale: serializziamoli su
    // un mutex dedicato per evitare race con i test di
    // `peer_manager::tests`.
    static TEST_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    fn test_guard() -> std::sync::MutexGuard<'static, ()> {
        TEST_LOCK
            .get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|p| p.into_inner())
    }

    #[test]
    fn test_update_config_port_change_clears_peers() {
        let _g = test_guard();
        // Il nome del test riflette il comportamento verificato da
        // `update_config` (port change → peers vuoti). Il contratto
        // testato è la sequenza di pulizia estratta in
        // `reset_discovery_state`, che `update_config` chiama nel
        // ramo `needs_discovery_restart`.
        super::reset_discovery_state();
        assert_eq!(crate::peer_manager::confirmed_peers_json(), "[]");
    }

    #[test]
    fn test_reset_discovery_state_is_idempotent() {
        let _g = test_guard();
        // Chiamate ripetute non devono panicare né lasciare stato
        // anomalo: utile perché `update_config` può essere invocata
        // più volte in rapida sequenza dalla UI.
        super::reset_discovery_state();
        super::reset_discovery_state();
        super::reset_discovery_state();
        assert_eq!(crate::peer_manager::confirmed_peers_json(), "[]");
    }

    #[test]
    fn test_reset_discovery_state_allows_fresh_heartbeat_start() {
        let _g = test_guard();
        // Avvia un heartbeat loop, poi reset_discovery_state deve
        // chiamare cancel_heartbeat: un successivo
        // start_heartbeat_loop deve poter istanziare un loop pulito
        // senza errori né duplicati (start_heartbeat_loop è
        // self-cleaning ma la cancellazione esplicita nel reset è
        // richiesta per rispettare l'ordine del restart Discovery).
        crate::peer_manager::start_heartbeat_loop(crate::state::get_runtime());
        super::reset_discovery_state();
        crate::peer_manager::start_heartbeat_loop(crate::state::get_runtime());
        // Cleanup finale per non lasciare task pendenti ai test
        // successivi.
        crate::peer_manager::cancel_heartbeat();
        assert_eq!(crate::peer_manager::confirmed_peers_json(), "[]");
    }
}

#[cfg(test)]
mod port_tests {
    use super::port_free;

    /// BUG-34: una porta con solo connessioni in TIME-WAIT è libera; una in ascolto no.
    #[test]
    fn porta_in_time_wait_libera() {
        use std::io::Read;
        let l = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
        let port = l.local_addr().unwrap().port();
        assert!(!port_free(port), "in ascolto");
        let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        drop(l.accept().unwrap()); // chiude per primo il lato della porta: TIME-WAIT lì
        let _ = c.read(&mut [0u8; 1]);
        drop((c, l));
        assert!(port_free(port), "solo TIME-WAIT");
    }
}
