//! Service lifecycle durante un transfer.
//!
//! Policy: quando un transfer comincia su uno dei 3 canali (lan/p2p/relay),
//! il core spegne i servizi collaterali non usati per eliminare contesa
//! CPU/scheduler/rete. Al termine li riattiva.
//!
//! `enter_transfer_mode` è idempotente via CAS: la prima chiamata che trova
//! il flag a 0 applica la shutdown policy; le successive sono no-op finché
//! `exit_transfer_mode` non riporta il flag a 0.

// In test build `try_enter/exit_transfer_mode` non invocano `apply_*` (gate
// `#[cfg(not(test))]`), quindi policy + helper individuali risultano unused.
// Silenzia i dead_code warning solo nel profilo test.
#![cfg_attr(test, allow(dead_code))]

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TransferChannel {
    Lan = 1,
    P2p = 2,
    Relay = 3,
}

impl TransferChannel {
    pub fn from_network(n: crate::transfer::TransferNetwork) -> Option<Self> {
        use crate::transfer::TransferNetwork::*;
        match n {
            Lan => Some(Self::Lan),
            P2p => Some(Self::P2p),
            Relay => Some(Self::Relay),
            Unknown => None,
        }
    }

    fn as_str(&self) -> &'static str {
        match self {
            Self::Lan => "lan",
            Self::P2p => "p2p",
            Self::Relay => "relay",
        }
    }
}

// 0 = idle, 1 = Lan, 2 = P2p, 3 = Relay
static TRANSFER_MODE: AtomicU8 = AtomicU8::new(0);

/// Serializza l'esecuzione degli OS thread di `apply_shutdown_policy` e
/// `apply_resume_policy`. Il CAS su `TRANSFER_MODE` serializza *logicamente*
/// enter vs exit, ma senza questo mutex un transfer molto breve potrebbe
/// vedere il thread di resume partire mentre quello di shutdown non ha
/// ancora finito, risultando in (es.) `restart_mdns_rust` chiamato prima
/// che `shutdown_mdns_rust` abbia rilasciato il daemon.
///
/// Il mutex viene acquisito all'inizio di ogni thread spawnato e rilasciato
/// al drop del guard (fine scope). Una volta dentro lo scope, gli helper
/// vedono uno stato "stabile" senza poter interferire con un'altra policy.
#[cfg(not(test))]
static POLICY_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Prova ad entrare in transfer mode. Ritorna `true` se questa chiamata
/// ha effettivamente fatto la transizione (quindi sono stati applicati
/// gli shutdown); `false` se il mode era già attivo.
///
/// Se il mode è già attivo su un canale diverso, questa chiamata
/// ritorna `false` e il canale attivo NON viene sostituito.
pub fn try_enter_transfer_mode(channel: TransferChannel) -> bool {
    let entered = TRANSFER_MODE
        .compare_exchange(0, channel as u8, Ordering::AcqRel, Ordering::Acquire)
        .is_ok();
    if entered {
        tracing::info!("[ServiceLifecycle] Entered transfer mode: {:?}", channel);
        #[cfg(not(test))]
        apply_shutdown_policy(channel);
    }
    entered
}

/// Ritorna `true` se il mode era attivo e ora è stato resettato;
/// `false` se era già idle.
pub fn try_exit_transfer_mode() -> bool {
    let prev = TRANSFER_MODE.swap(0, Ordering::AcqRel);
    if prev != 0 {
        let ch = match prev {
            1 => TransferChannel::Lan,
            2 => TransferChannel::P2p,
            _ => TransferChannel::Relay,
        };
        tracing::info!("[ServiceLifecycle] Exited transfer mode (was {:?})", ch);
        #[cfg(not(test))]
        apply_resume_policy(ch);
        #[cfg(test)]
        let _ = ch;
        true
    } else {
        false
    }
}

pub fn current_channel() -> Option<TransferChannel> {
    match TRANSFER_MODE.load(Ordering::Acquire) {
        1 => Some(TransferChannel::Lan),
        2 => Some(TransferChannel::P2p),
        3 => Some(TransferChannel::Relay),
        _ => None,
    }
}

/// Accept loop (HTTP, QUIC) da spegnere all'ingresso e riaccendere all'uscita.
/// Su LAN la ricezione QUIC resta accesa: il pull del vicino che riprende dopo un
/// taglio di rete apre una connessione nuova verso chi invia (BUG-21). Un loop fermo
/// su `accept()` non costa nulla: gli handshake li gestisce comunque l'Endpoint.
fn accept_policy(channel: TransferChannel) -> (bool, bool) {
    let relay = matches!(channel, TransferChannel::Relay);
    (relay, relay)
}

/// Applica gli shutdown per il canale, in ordine: mDNS, heartbeat, poi
/// accept loop e iroh secondo la matrice.
/// Chiamato una sola volta per enter (garantito dal CAS in try_enter).
///
/// **Fire-and-forget**: il lavoro gira su un OS thread dedicato e la
/// funzione ritorna immediatamente. Significa che `try_enter_transfer_mode`
/// ritorna **prima** che lo shutdown dei servizi sia stato applicato.
/// Durante la finestra tra enter e completamento del thread, i servizi
/// collaterali sono ancora attivi (tipicamente <100ms).
///
/// Il thread OS (non tokio) è necessario perché gli helper chiamano API
/// con `block_on_with_qos` internamente (`stop_discovery`, `stop_remote`):
/// invocarle da dentro una task tokio produrrebbe un re-entrant panic.
///
/// Il `POLICY_LOCK` serializza con `apply_resume_policy`: un transfer
/// molto breve (complete prima che lo shutdown abbia finito) altrimenti
/// produrrebbe sovrapposizione enter/exit.
#[cfg(not(test))]
fn apply_shutdown_policy(channel: TransferChannel) {
    let _ = std::thread::Builder::new()
        .name("droplink-svc-shutdown".into())
        .spawn(move || {
            let _guard = POLICY_LOCK.lock().unwrap_or_else(|e| e.into_inner());

            shutdown_mdns_rust();
            pause_heartbeat_loop();

            // Cancel dei token HTTP/QUIC in un singolo read-lock scope
            // invece di 2 separati (un solo block_on + una sola
            // state.read().await).
            let (cancel_http, cancel_quic) = accept_policy(channel);
            if cancel_http || cancel_quic {
                cancel_accept_tokens(cancel_http, cancel_quic);
            }

            // iroh shutdown (chiama API con block_on_with_qos interno:
            // NON wrappare in un block_on esterno o panica re-entrant).
            // SOLO per i transfer LAN: i canali P2p e Relay VIAGGIANO
            // sull'endpoint iroh — spegnerlo ucciderebbe il transfer stesso
            // (A3/REM-03: i transfer remoti ora entrano in transfer mode).
            if matches!(channel, TransferChannel::Lan) {
                shutdown_iroh();
            }

            emit_suspend_event(channel);
        });
}

/// Simmetrica a `apply_shutdown_policy`: gira su thread OS dedicato per
/// evitare re-entrant panic e acquisisce `POLICY_LOCK` per serializzare
/// con un eventuale shutdown thread ancora in corso (finestra <100ms
/// per transfer brevissimi).
#[cfg(not(test))]
fn apply_resume_policy(channel: TransferChannel) {
    let _ = std::thread::Builder::new()
        .name("droplink-svc-resume".into())
        .spawn(move || {
            let _guard = POLICY_LOCK.lock().unwrap_or_else(|e| e.into_inner());

            // Riporta su i servizi "base" sempre riaccesi.
            restart_mdns_rust();
            resume_heartbeat_loop();

            // Riaccende solo i loop spenti all'ingresso: un secondo loop sullo stesso
            // Endpoint si contenderebbe le connessioni. iroh resta fermo: la UI lo riavvia.
            let (http, quic) = accept_policy(channel);
            if http {
                restart_http_accept();
            }
            if quic {
                restart_quic_accept();
            }

            emit_resume_event();
        });
}

// ── Individual service ops ────────────────────────────────────

// Su iOS la discovery (advertise + browse mDNS) è gestita interamente
// da Swift via Bonjour/NWBrowser; il core Rust non avvia mai `Discovery`.
// Suspend/resume del Bonjour Swift durante un transfer avvengono via
// event_bus (`service_suspend_requested` / `service_resume_requested`)
// inoltrati al `DiscoveryManager`. Quindi `shutdown_mdns_rust` /
// `restart_mdns_rust` qui devono essere no-op: chiamare `start_discovery`
// dopo un transfer creerebbe un advertise Rust con un instance_id
// diverso da quello Swift, e il browse loop Rust scoprirebbe l'advertise
// Swift come peer remoto (self-loop visibile in UI come "iPhone Di Marco").
#[cfg(all(feature = "local-network", not(target_os = "ios")))]
fn shutdown_mdns_rust() {
    // Best-effort: ignoriamo errori (daemon potrebbe essere già fermo).
    if let Err(e) = crate::api::stop_discovery() {
        tracing::warn!("[ServiceLifecycle] stop_discovery failed: {e}");
    }
}

#[cfg(any(not(feature = "local-network"), target_os = "ios"))]
fn shutdown_mdns_rust() {}

#[cfg(all(feature = "local-network", not(target_os = "ios")))]
fn restart_mdns_rust() {
    #[cfg(feature = "dev-tuning")]
    crate::dev_api::note_mdns_restart();
    let rt = crate::state::get_runtime();
    let state = crate::state::get_state().clone();
    let name: String = rt.block_on(async {
        let s = state.read().await;
        s.config.display_name.clone()
    });
    if name.is_empty() {
        tracing::info!("[ServiceLifecycle] No display_name stored; skip mDNS restart");
        return;
    }
    if let Err(e) = crate::api::start_discovery(&name) {
        tracing::warn!("[ServiceLifecycle] start_discovery failed: {e}");
        return;
    }
    if let Err(e) = crate::api::start_browsing() {
        tracing::warn!("[ServiceLifecycle] start_browsing failed: {e}");
    }
}

#[cfg(any(not(feature = "local-network"), target_os = "ios"))]
fn restart_mdns_rust() {}

fn pause_heartbeat_loop() {
    crate::peer_manager::pause_heartbeat();
}

fn resume_heartbeat_loop() {
    crate::peer_manager::resume_heartbeat();
}

/// Cancella i cancel token di HTTP e/o QUIC accept loop in un singolo
/// read-lock scope. `CancellationToken::cancel` è sync (Arc internamente),
/// quindi entrambi i cancel avvengono mentre teniamo la read guard.
fn cancel_accept_tokens(cancel_http: bool, cancel_quic: bool) {
    let rt = crate::state::get_runtime();
    let state = crate::state::get_state().clone();
    rt.block_on(async {
        let s = state.read().await;
        if cancel_http {
            s.http_accept_cancel.cancel();
        }
        if cancel_quic {
            s.quic_accept_cancel.cancel();
        }
    });
}

fn restart_http_accept() {
    crate::server::respawn_http_accept();
}

fn restart_quic_accept() {
    crate::server::respawn_quic_accept();
}

fn shutdown_iroh() {
    // Il link remoto si chiude prima del client: l'app vede la motivazione.
    crate::api::end_remote_share(Some("closed_by_local_transfer"));
    // stop_remote ritorna errore se il remote non è connesso: best-effort.
    let _ = crate::api::stop_remote();
}

fn emit_suspend_event(channel: TransferChannel) {
    crate::event_bus::emit(crate::event_bus::DropLinkEvent::ServiceSuspendRequested {
        channel: channel.as_str().to_string(),
    });
}

fn emit_resume_event() {
    crate::event_bus::emit(crate::event_bus::DropLinkEvent::ServiceResumeRequested);
}

/// Lock di serializzazione per test che mutano il flag globale
/// `TRANSFER_MODE`. Esposto `pub(crate)` così i test di altri moduli
/// (es. `transfer`) che innescano enter/exit possono condividere la
/// stessa mutex ed evitare race cross-modulo con i test qui dentro.
#[cfg(test)]
pub(crate) static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    fn reset() {
        TRANSFER_MODE.store(0, Ordering::SeqCst);
    }

    #[test]
    fn from_network_maps_all_variants() {
        use crate::transfer::TransferNetwork::*;
        assert_eq!(
            TransferChannel::from_network(Lan),
            Some(TransferChannel::Lan)
        );
        assert_eq!(
            TransferChannel::from_network(P2p),
            Some(TransferChannel::P2p)
        );
        assert_eq!(
            TransferChannel::from_network(Relay),
            Some(TransferChannel::Relay)
        );
        assert_eq!(TransferChannel::from_network(Unknown), None);
    }

    #[test]
    fn lan_keeps_quic_accept_for_resumed_pulls() {
        assert_eq!(accept_policy(TransferChannel::Lan), (false, false));
        assert_eq!(accept_policy(TransferChannel::P2p), (false, false));
        assert_eq!(accept_policy(TransferChannel::Relay), (true, true));
    }

    #[test]
    fn enter_is_idempotent_same_channel() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        assert!(try_enter_transfer_mode(TransferChannel::Lan));
        assert!(!try_enter_transfer_mode(TransferChannel::Lan));
        assert_eq!(current_channel(), Some(TransferChannel::Lan));
        reset();
    }

    #[test]
    fn enter_is_idempotent_different_channel() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        assert!(try_enter_transfer_mode(TransferChannel::P2p));
        // Un secondo enter con canale diverso non deve cambiare il mode.
        assert!(!try_enter_transfer_mode(TransferChannel::Relay));
        assert_eq!(current_channel(), Some(TransferChannel::P2p));
        reset();
    }

    #[test]
    fn exit_resets_flag() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        assert!(!try_exit_transfer_mode()); // era già idle
        try_enter_transfer_mode(TransferChannel::Relay);
        assert!(try_exit_transfer_mode());
        assert!(!try_exit_transfer_mode());
        assert_eq!(current_channel(), None);
    }

    #[test]
    fn enter_exit_enter_cycle_allows_channel_switch() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        assert!(try_enter_transfer_mode(TransferChannel::Lan));
        assert!(try_exit_transfer_mode());
        // Dopo un exit il flag è libero: un enter con canale diverso passa.
        assert!(try_enter_transfer_mode(TransferChannel::Relay));
        assert_eq!(current_channel(), Some(TransferChannel::Relay));
        reset();
    }
}
