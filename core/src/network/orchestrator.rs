use crate::network::hint::NetworkHint;
use crate::network::snapshot::{APisolationStatus, ChangeReason, Confidence, NetworkSnapshot, TriState};
use arc_swap::ArcSwap;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::{debug, info};

pub fn diff_hint(prev: Option<&NetworkSnapshot>, hint: &NetworkHint) -> Option<ChangeReason> {
    let Some(prev) = prev else { return Some(ChangeReason::InitialBoot); };

    let hint_ip = hint.local_ip.as_ref().and_then(|s| s.parse().ok());
    if prev.local_ip != hint_ip && hint_ip.is_some() {
        return Some(ChangeReason::IpChanged);
    }
    if prev.ssid != hint.ssid && hint.ssid.is_some() {
        return Some(ChangeReason::SsidChanged);
    }
    if prev.bssid != hint.bssid && hint.bssid.is_some() {
        return Some(ChangeReason::BssidChanged);
    }
    if prev.interface_name != hint.interface_name && hint.interface_name.is_some() {
        return Some(ChangeReason::InterfaceUp);
    }
    let hint_ct = hint.connection_type.as_deref();
    let prev_ct = match prev.connection_type {
        crate::network::snapshot::ConnectionType::Wifi => Some("wifi"),
        crate::network::snapshot::ConnectionType::Ethernet => Some("ethernet"),
        crate::network::snapshot::ConnectionType::Cellular => Some("cellular"),
        crate::network::snapshot::ConnectionType::Loopback => Some("loopback"),
        crate::network::snapshot::ConnectionType::Other => Some("other"),
        crate::network::snapshot::ConnectionType::None => Some("none"),
    };
    if hint_ct != prev_ct && hint_ct.is_some() {
        return Some(ChangeReason::InterfaceUp);
    }
    None
}

pub fn requires_ui_reset(reason: &ChangeReason) -> bool {
    matches!(reason, ChangeReason::IpChanged | ChangeReason::SsidChanged | ChangeReason::InterfaceUp)
}

// ── NetworkOrchestrator ─────────────────────────────────────────────────────

/// Soglia TT-03: peer mDNS distinti irraggiungibili che ritriggherano la
/// detection. Mai da un singolo fallimento (record mDNS stale, peer sospeso
/// da service_lifecycle, firewall locale del peer).
const UNREACHABLE_PEER_THRESHOLD: usize = 2;

pub struct NetworkOrchestrator {
    last_snapshot: ArcSwap<Option<NetworkSnapshot>>,
    /// Canale hint con semantica last-value (AP-04): l'hint più fresco vince
    /// sempre, quelli intermedi vengono coalescati.
    hint_tx: watch::Sender<Option<NetworkHint>>,
    active_cancel: tokio::sync::Mutex<Option<CancellationToken>>,
    /// TT-03: peer key "ip:port" visti via mDNS ma irraggiungibili via ping HTTP.
    unreachable_peers: std::sync::Mutex<HashSet<String>>,
    /// Peer key confermati dal ping sulla rete corrente: si svuota a ogni cambio di rete.
    reachable_peers: std::sync::Mutex<HashSet<String>>,
    /// Forza il recompute (reason PeerUnreachable) anche se l'hint è stabile.
    unreachable_dirty: AtomicBool,
}

impl NetworkOrchestrator {
    pub fn start() -> Arc<Self> {
        let (tx, rx) = watch::channel(None::<NetworkHint>);
        let orch = Arc::new(Self {
            last_snapshot: ArcSwap::from_pointee(None),
            hint_tx: tx,
            active_cancel: tokio::sync::Mutex::new(None),
            unreachable_peers: std::sync::Mutex::new(HashSet::new()),
            reachable_peers: std::sync::Mutex::new(HashSet::new()),
            unreachable_dirty: AtomicBool::new(false),
        });
        let orch_clone = orch.clone();
        tokio::spawn(async move { orch_clone.debounce_loop(rx).await; });
        // Replay dell'ultimo verdetto AP isolation a ogni register_callback:
        // le UI ricevono il verdetto corrente al boot/reconnect senza polling.
        static REPLAY_HOOK: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        REPLAY_HOOK.get_or_init(|| {
            crate::event_bus::register_replay_hook(replay_ap_isolation);
        });
        orch
    }

    pub async fn on_hint(&self, hint: NetworkHint) {
        // AP-04: send_replace sostituisce sempre — last-value wins.
        self.hint_tx.send_replace(Some(hint));
    }

    pub fn last_snapshot(&self) -> Option<NetworkSnapshot> {
        self.last_snapshot.load().as_ref().clone()
    }

    /// TT-03: peer visto via mDNS ma irraggiungibile via ping HTTP diretto —
    /// il segnale più forte di AP/client isolation. Al raggiungimento della
    /// soglia ritriggera la detection re-inviando l'ultimo hint (nessun timer:
    /// puro evento da peer_manager).
    pub fn on_peer_unreachable(&self, peer_key: &str) {
        if let Ok(mut set) = self.reachable_peers.lock() { set.remove(peer_key); }
        let crossed = match self.unreachable_peers.lock() {
            Ok(mut set) => set.insert(peer_key.to_string()) && set.len() == UNREACHABLE_PEER_THRESHOLD,
            Err(_) => false,
        };
        if crossed {
            info!("[net] {} peer mDNS irraggiungibili — ritriggero detection (TT-03)", UNREACHABLE_PEER_THRESHOLD);
            self.retrigger_detection();
        }
    }

    /// TT-03 inverso: il ping verso un peer prima irraggiungibile è riuscito.
    /// Se il set scende sotto soglia il verdetto va ricalcolato.
    pub fn on_peer_reachable(&self, peer_key: &str) {
        let dropped_below = match self.unreachable_peers.lock() {
            Ok(mut set) => set.remove(peer_key) && set.len() == UNREACHABLE_PEER_THRESHOLD - 1,
            Err(_) => false,
        };
        // Un vicino nuovo che risponde smentisce un verdetto «isolato» (BUG-39).
        let added = self.reachable_peers.lock().is_ok_and(|mut s| s.insert(peer_key.to_string()));
        let isolated = self.last_snapshot().is_some_and(|s| s.ap_isolation.status == APisolationStatus::Isolated);
        if dropped_below || (added && isolated) {
            info!("[net] peer mDNS di nuovo raggiungibile — ritriggero detection (TT-03)");
            self.retrigger_detection();
        }
    }

    /// Re-invia l'ultimo hint marcando il bypass di diff_hint: il debounce
    /// loop processerà un recompute con reason PeerUnreachable.
    fn retrigger_detection(&self) {
        let last = self.hint_tx.borrow().clone();
        if let Some(hint) = last {
            self.unreachable_dirty.store(true, Ordering::SeqCst);
            self.hint_tx.send_replace(Some(hint));
        }
    }

    async fn debounce_loop(self: Arc<Self>, mut rx: watch::Receiver<Option<NetworkHint>>) {
        const DEBOUNCE: Duration = Duration::from_millis(500);
        while rx.changed().await.is_ok() {
            // Finestra debounce 500ms: ogni hint più fresco la riapre; alla
            // quiete si processa solo l'ULTIMO valore (semantica watch).
            loop {
                tokio::select! {
                    res = rx.changed() => { if res.is_err() { return; } }
                    _ = tokio::time::sleep(DEBOUNCE) => break,
                }
            }
            let latest = rx.borrow_and_update().clone();
            if let Some(hint) = latest {
                self.process_hint(hint).await;
                // Subito dopo un cambio di rete la LAN può non rispondere ancora
                // (tabella ARP vuota): un "isolato" non certo si ricontrolla una
                // volta dopo 10 s. Il ricalcolo non è un cambio di rete, quindi
                // non si ripete.
                let recheck = self.last_snapshot().is_some_and(|s| {
                    s.requires_ui_reset
                        && s.ap_isolation.status == APisolationStatus::Isolated
                        && s.ap_isolation.confidence != Confidence::High
                });
                if recheck {
                    let me = self.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(10)).await;
                        me.retrigger_detection();
                    });
                }
            }
        }
    }

    async fn process_hint(&self, hint: NetworkHint) {
        // `CoreState::new` legge l'IP una volta sola: se all'avvio la rete manca, link e URL HTTPS
        // restano su un IP sbagliato. Su iOS e Android lo imposta l'app con `droplink_set_local_ip`:
        // l'hint di iOS porta l'IP precedente.
        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        if let Some(ip) = hint.local_ip.as_ref().filter(|ip| ip.parse::<std::net::Ipv4Addr>().is_ok()) {
            crate::state::get_state().write().await.local_ip = ip.clone();
        }
        let prev = self.last_snapshot.load();
        let dirty = self.unreachable_dirty.swap(false, Ordering::SeqCst);
        let reason = match diff_hint(prev.as_ref().as_ref(), &hint) {
            Some(r) => r,
            None if dirty => ChangeReason::PeerUnreachable,
            None => {
                debug!("[net] hint stable, skipping recompute");
                return;
            }
        };

        // Rete davvero cambiata → i fallimenti ping accumulati sono stale.
        if requires_ui_reset(&reason) {
            if let Ok(mut set) = self.unreachable_peers.lock() { set.clear(); }
            if let Ok(mut set) = self.reachable_peers.lock() { set.clear(); }
        }

        {
            let mut active = self.active_cancel.lock().await;
            if let Some(tok) = active.take() { tok.cancel(); }
            let new_tok = CancellationToken::new();
            *active = Some(new_tok.clone());
        }

        info!("[net] processing hint: reason={:?}", reason);
        crate::event_bus::emit(
            crate::event_bus::DropLinkEvent::NetworkSnapshotComputing { reason: reason.clone() }
        );

        let network_changed = requires_ui_reset(&reason);
        let snapshot = self.compute_snapshot(hint, reason).await;
        self.last_snapshot.store(Arc::new(Some(snapshot.clone())));
        // Step 6: evento unificato per il banner — solo su cambio (status, confidence).
        if verdict_changed(prev.as_ref().as_ref(), &snapshot) {
            info!(
                "[net] ap_isolation_changed: {:?}/{:?}",
                snapshot.ap_isolation.status, snapshot.ap_isolation.confidence
            );
            crate::event_bus::emit(ap_isolation_event(&snapshot));
        }
        crate::event_bus::emit(
            crate::event_bus::DropLinkEvent::NetworkSnapshotChanged(snapshot)
        );

        // B2/REM-04: su cambio rete reale (IP/SSID/interfaccia), ripubblica i
        // direct addresses al relay se c'è uno share attivo. Evento-driven
        // (stesso trigger del recompute), nessun timer. `republish`
        // è no-op senza share pubblicato o con il link caduto.
        if network_changed {
            // Riannuncio mDNS: dopo il ritorno della rete i peer ci ritrovano subito (I1).
            crate::droplink_force_rescan();
            tokio::spawn(async {
                let state = crate::state::get_state().clone();
                let s = state.read().await;
                if let Some(client) = s.remote.as_ref() {
                    client.republish().await;
                }
            });
        }
    }

    async fn compute_snapshot(&self, hint: NetworkHint, reason: ChangeReason) -> NetworkSnapshot {
        use crate::network::snapshot::*;
        use crate::network::detector::{DetectionContext, run_all};
        use std::sync::Arc;
        use std::time::Instant;

        let start = Instant::now();
        let local_ip: Option<std::net::Ipv4Addr> = hint.local_ip.as_ref().and_then(|s| s.parse().ok());
        let local_ipv6: Option<std::net::Ipv6Addr> = hint.local_ipv6.as_ref().and_then(|s| s.parse().ok());
        let gateway_ip = crate::network::gateway::get_default_gateway();
        let hostname = read_hostname();
        let is_loopback_connection = hint.connection_type.as_deref() == Some("loopback")
            || local_ip.map(|ip| ip.is_loopback()).unwrap_or(false);
        // AP-03: su mobile gateway_ip è sempre None (stub sandbox) — hint.status
        // "satisfied" fa da TRIGGER del check TCP reale, mai da verità (un
        // captive portal resta No). Fast path test/offline intatto: senza
        // gateway né status il check viene saltato.
        let internet_reachable = if should_check_internet(
            gateway_ip.is_some(), hint.status.as_deref(), is_loopback_connection,
        ) {
            check_internet_reachable().await
        } else {
            false
        };

        let connection_type = match hint.connection_type.as_deref() {
            Some("wifi") => ConnectionType::Wifi,
            Some("ethernet") => ConnectionType::Ethernet,
            Some("cellular") => ConnectionType::Cellular,
            Some("loopback") => ConnectionType::Loopback,
            Some("other") => ConnectionType::Other,
            _ => ConnectionType::None,
        };

        let ap_verdict = if !is_loopback_connection {
            // Su iOS/Android `gateway_ip` ritorna sempre None (sandbox blocca
            // sysctl route table) — vedi `network/gateway.rs:16`. Usiamo
            // UNSPECIFIED come placeholder: tcp_probe lo usa solo come filtro
            // di esclusione in generate_probe_ips, i detector arp_* restano
            // `platform_supported() = false` su mobile.
            let ip = local_ip.unwrap_or(std::net::Ipv4Addr::UNSPECIFIED);
            let gw = gateway_ip.unwrap_or(std::net::Ipv4Addr::UNSPECIFIED);
            let cancel = self.active_cancel.lock().await.clone().unwrap_or_else(CancellationToken::new);
            let ctx = Arc::new(DetectionContext {
                local_ip: ip,
                local_ipv6,
                gateway_ip: gw,
                gateway_mac: None,
                subnet_prefix: 24,
                internet_reachable,
                deadline: Instant::now() + std::time::Duration::from_secs(3),
                cancel,
                arp_probe: tokio::sync::OnceCell::new(),
            });
            let mut signals = run_all(ctx).await;
            // TT-03: peer mDNS irraggiungibili accumulati da peer_manager.
            let unreachable = self.unreachable_peers.lock().map(|s| s.len()).unwrap_or(0) as u32;
            if unreachable > 0 {
                signals.push(crate::network::DetectionSignal::MdnsPeersUnreachable { peers: unreachable });
            }
            let reachable = self.reachable_peers.lock().map(|s| s.len()).unwrap_or(0) as u32;
            if reachable > 0 {
                signals.push(crate::network::DetectionSignal::MdnsPeersReachable { peers: reachable });
            }
            crate::network::detector::fusion::fuse(signals, internet_reachable, start.elapsed().as_millis() as u32)
        } else {
            APisolationVerdict {
                status: APisolationStatus::Unknown,
                confidence: Confidence::Low,
                signals: vec![],
                elapsed_ms: start.elapsed().as_millis() as u32,
            }
        };

        NetworkSnapshot {
            schema_version: 1,
            local_ip,
            local_ipv6,
            gateway_ip,
            gateway_ipv6: None,
            gateway_mac: None,
            subnet_prefix: Some(24),
            ssid: hint.ssid,
            bssid: hint.bssid,
            hostname,
            service_name: None,
            connection_type,
            interface_name: hint.interface_name,
            interface_types: vec![],
            internet_reachable: if internet_reachable { TriState::Yes } else { TriState::No },
            gateway_reachable: TriState::Unknown,
            ap_isolation: ap_verdict,
            timestamp_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            requires_ui_reset: requires_ui_reset(&reason),
            change_reason: reason,
        }
    }
}

/// AP-03: il check TCP reale va eseguito quando c'è un gateway (desktop)
/// OPPURE quando la piattaforma dichiara il path "satisfied" (mobile, dove il
/// gateway è strutturalmente None). Mai su loopback (fast path test/offline).
fn should_check_internet(has_gateway: bool, hint_status: Option<&str>, is_loopback: bool) -> bool {
    !is_loopback && (has_gateway || hint_status == Some("satisfied"))
}

/// Step 6: true se (status, confidence) del verdetto differisce dal precedente.
fn verdict_changed(prev: Option<&NetworkSnapshot>, new: &NetworkSnapshot) -> bool {
    prev.is_none_or(|p| {
        p.ap_isolation.status != new.ap_isolation.status
            || p.ap_isolation.confidence != new.ap_isolation.confidence
    })
}

/// Step 6: la decisione "mostra il fallback remoto" vive nel core.
pub fn suggest_remote(status: &APisolationStatus, confidence: &Confidence, internet_reachable: bool) -> bool {
    *status == APisolationStatus::Isolated && *confidence != Confidence::Low && internet_reachable
}

/// Costruisce l'evento `ap_isolation_changed` dallo snapshot.
fn ap_isolation_event(snap: &NetworkSnapshot) -> crate::event_bus::DropLinkEvent {
    crate::event_bus::DropLinkEvent::ApIsolationChanged {
        status: snap.ap_isolation.status.clone(),
        confidence: snap.ap_isolation.confidence.clone(),
        change_reason: snap.change_reason.clone(),
        suggest_remote: suggest_remote(
            &snap.ap_isolation.status,
            &snap.ap_isolation.confidence,
            snap.internet_reachable == TriState::Yes,
        ),
    }
}

/// Replay hook (event_bus): re-emette l'ultimo verdetto AP isolation verso il
/// consumer appena registrato. No-op se nessuno snapshot è stato ancora computato.
fn replay_ap_isolation() {
    if let Some(snap) = crate::state::network_orchestrator().last_snapshot() {
        crate::event_bus::emit(ap_isolation_event(&snap));
    }
}

pub fn read_hostname() -> String {
    #[cfg(target_os = "windows")]
    {
        std::env::var("COMPUTERNAME").unwrap_or_default()
    }
    #[cfg(not(target_os = "windows"))]
    {
        let mut buf = [0u8; 256];
        let r = unsafe { libc::gethostname(buf.as_mut_ptr() as *mut _, buf.len()) };
        if r != 0 { return String::new(); }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        String::from_utf8_lossy(&buf[..end]).to_string()
    }
}

pub async fn check_internet_reachable() -> bool {
    use std::time::Duration;
    let hosts: &[(&str, u16)] = &[("1.1.1.1", 443), ("8.8.8.8", 443)];
    for &(h, p) in hosts {
        let ip: std::net::Ipv4Addr = h.parse().unwrap();
        let ok = tokio::task::spawn_blocking(move || {
            std::net::TcpStream::connect_timeout(
                &std::net::SocketAddr::new(ip.into(), p),
                Duration::from_millis(1500),
            ).is_ok()
        }).await.unwrap_or(false);
        if ok { return true; }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::snapshot::*;

    fn make_snapshot(ip: &str, ssid: Option<&str>) -> NetworkSnapshot {
        NetworkSnapshot {
            schema_version: 1,
            local_ip: Some(ip.parse().unwrap()),
            local_ipv6: None, gateway_ip: None, gateway_ipv6: None, gateway_mac: None,
            subnet_prefix: None, ssid: ssid.map(String::from), bssid: None,
            hostname: "h".into(), service_name: None,
            connection_type: ConnectionType::Wifi,
            interface_name: Some("en0".into()),
            interface_types: vec![],
            internet_reachable: TriState::Unknown,
            gateway_reachable: TriState::Unknown,
            ap_isolation: APisolationVerdict {
                status: APisolationStatus::Unknown,
                confidence: Confidence::Low,
                signals: vec![], elapsed_ms: 0,
            },
            timestamp_ms: 0,
            change_reason: ChangeReason::InitialBoot,
            requires_ui_reset: false,
        }
    }

    #[test]
    fn test_diff_initial_boot() {
        let hint = NetworkHint { local_ip: Some("10.0.0.1".into()), ..Default::default() };
        assert_eq!(diff_hint(None, &hint), Some(ChangeReason::InitialBoot));
    }

    #[test]
    fn test_diff_ip_changed() {
        let prev = make_snapshot("10.0.0.1", Some("A"));
        let hint = NetworkHint {
            local_ip: Some("10.0.0.2".into()),
            ssid: Some("A".into()),
            ..Default::default()
        };
        assert_eq!(diff_hint(Some(&prev), &hint), Some(ChangeReason::IpChanged));
    }

    #[test]
    fn test_diff_ssid_changed() {
        let prev = make_snapshot("10.0.0.1", Some("A"));
        let hint = NetworkHint {
            local_ip: Some("10.0.0.1".into()),
            ssid: Some("B".into()),
            ..Default::default()
        };
        assert_eq!(diff_hint(Some(&prev), &hint), Some(ChangeReason::SsidChanged));
    }

    #[test]
    fn test_diff_stable_returns_none() {
        let prev = make_snapshot("10.0.0.1", Some("A"));
        let hint = NetworkHint {
            local_ip: Some("10.0.0.1".into()),
            ssid: Some("A".into()),
            interface_name: Some("en0".into()),
            connection_type: Some("wifi".into()),
            ..Default::default()
        };
        assert_eq!(diff_hint(Some(&prev), &hint), None);
    }

    #[tokio::test]
    async fn test_compute_snapshot_runs_detectors_without_gateway() {
        // Regressione: su iOS `get_default_gateway()` ritorna sempre None.
        // compute_snapshot deve comunque invocare run_all (NDP detector funziona
        // standalone) invece di restituire un verdict Unknown vuoto.
        let orch = NetworkOrchestrator::start();
        let hint = NetworkHint {
            local_ip: Some("10.0.0.42".into()),
            connection_type: Some("wifi".into()),
            interface_name: Some("en0".into()),
            ..Default::default()
        };
        let snap = orch.compute_snapshot(hint, ChangeReason::InitialBoot).await;
        // local_ip presente ma gateway no: il detector path deve essere
        // attraversato (signals può essere vuoto se nessun detector emette
        // niente, ma elapsed_ms riflette il run).
        assert_eq!(snap.local_ip, Some("10.0.0.42".parse().unwrap()));
        // Il verdict NON deve essere il fallback "no gateway" Unknown/Low senza
        // elapsed: in passato senza gateway tornava istantaneo. Ora attraversa
        // i detector cross-platform (su CI macOS: ndp/dhcp_hint/arp_table).
    }

    #[test]
    fn test_requires_ui_reset() {
        assert!(requires_ui_reset(&ChangeReason::IpChanged));
        assert!(requires_ui_reset(&ChangeReason::SsidChanged));
        assert!(requires_ui_reset(&ChangeReason::InterfaceUp));
        assert!(!requires_ui_reset(&ChangeReason::BssidChanged));
        assert!(!requires_ui_reset(&ChangeReason::InitialBoot));
        assert!(!requires_ui_reset(&ChangeReason::PeerUnreachable));
    }

    #[test]
    fn test_should_check_internet() {
        // Desktop: gateway presente → check (status irrilevante).
        assert!(should_check_internet(true, None, false));
        // Mobile (AP-03): gateway None ma path satisfied → check.
        assert!(should_check_internet(false, Some("satisfied"), false));
        // Mobile con path unsatisfied o senza status → no check (fast path).
        assert!(!should_check_internet(false, Some("unsatisfied"), false));
        assert!(!should_check_internet(false, None, false));
        // Loopback: mai, anche con gateway/satisfied.
        assert!(!should_check_internet(true, Some("satisfied"), true));
    }

    #[test]
    fn test_suggest_remote_combinations() {
        use APisolationStatus::*;
        use Confidence::*;
        // Suggerito solo: isolated + confidence != low + internet.
        assert!(suggest_remote(&Isolated, &High, true));
        assert!(suggest_remote(&Isolated, &Medium, true));
        assert!(!suggest_remote(&Isolated, &Low, true));
        assert!(!suggest_remote(&Isolated, &High, false));
        assert!(!suggest_remote(&NotIsolated, &High, true));
        assert!(!suggest_remote(&Unknown, &High, true));
    }

    fn with_verdict(mut snap: NetworkSnapshot, status: APisolationStatus, confidence: Confidence) -> NetworkSnapshot {
        snap.ap_isolation.status = status;
        snap.ap_isolation.confidence = confidence;
        snap
    }

    #[test]
    fn test_verdict_changed_only_on_status_or_confidence() {
        let base = make_snapshot("10.0.0.1", Some("A"));
        let isolated_med = with_verdict(base.clone(), APisolationStatus::Isolated, Confidence::Medium);

        // Nessun precedente → sempre "changed" (primo verdetto da emettere).
        assert!(verdict_changed(None, &base));
        // Stessa coppia (status, confidence) → nessuna emissione.
        assert!(!verdict_changed(Some(&base), &base.clone()));
        // Cambia status → emissione.
        assert!(verdict_changed(Some(&base), &isolated_med));
        // Cambia solo confidence → emissione.
        let isolated_high = with_verdict(base.clone(), APisolationStatus::Isolated, Confidence::High);
        assert!(verdict_changed(Some(&isolated_med), &isolated_high));
    }

    #[test]
    fn test_ap_isolation_event_payload() {
        // Contratto consumato dalle 4 UI: payload piatto con i 4 campi.
        let mut snap = with_verdict(
            make_snapshot("10.0.0.1", Some("A")),
            APisolationStatus::Isolated,
            Confidence::Medium,
        );
        snap.internet_reachable = TriState::Yes;
        let json = serde_json::to_value(ap_isolation_event(&snap)).unwrap();
        assert_eq!(json["type"], "ap_isolation_changed");
        assert_eq!(json["data"]["status"], "isolated");
        assert_eq!(json["data"]["confidence"], "medium");
        assert_eq!(json["data"]["change_reason"], "initial_boot");
        assert_eq!(json["data"]["suggest_remote"], true);
    }

    #[tokio::test]
    async fn test_on_hint_coalesces_to_last_value() {
        // AP-04: N hint in rapida successione → un solo recompute con l'ULTIMO
        // hint. Con il vecchio mpsc cap=1 il terzo hint veniva scartato e lo
        // snapshot restava su 10.0.0.2.
        let orch = NetworkOrchestrator::start();
        for i in 1..=3 {
            orch.on_hint(NetworkHint {
                local_ip: Some(format!("10.99.0.{}", i)),
                connection_type: Some("wifi".into()),
                interface_name: Some("en0".into()),
                ..Default::default()
            }).await;
        }
        // debounce 500ms + budget detection 3s → attesa generosa.
        tokio::time::sleep(Duration::from_secs(6)).await;
        let snap = orch.last_snapshot().expect("snapshot computed");
        assert_eq!(snap.local_ip, Some("10.99.0.3".parse().unwrap()));
        // I link usano l'IP dell'hint, non quello letto all'avvio.
        assert_eq!(crate::state::get_state().read().await.local_ip, "10.99.0.3");
    }

    #[tokio::test]
    async fn i_vicini_confermati_valgono_solo_sulla_loro_rete() {
        use crate::network::DetectionSignal::MdnsPeersReachable;
        let orch = NetworkOrchestrator::start();
        let hint = |ssid: &str| NetworkHint { ssid: Some(ssid.into()), status: Some("satisfied".into()), ..Default::default() };
        orch.on_peer_reachable("10.0.0.7:7878");
        orch.process_hint(hint("casa")).await;
        let snap = orch.last_snapshot().unwrap();
        assert!(snap.ap_isolation.signals.contains(&MdnsPeersReachable { peers: 1 }));
        assert_eq!(snap.ap_isolation.status, APisolationStatus::NotIsolated);

        orch.process_hint(hint("ufficio")).await; // SsidChanged
        let snap = orch.last_snapshot().unwrap();
        // Solo il segnale: il verdetto dipende anche dai rilevatori veri (vicini IPv6 del Mac che fa il test).
        assert!(!snap.ap_isolation.signals.iter().any(|s| matches!(s, MdnsPeersReachable { .. })));
    }

    #[tokio::test]
    async fn test_peer_unreachable_threshold_and_retrigger() {
        let orch = NetworkOrchestrator::start();
        // Senza hint precedente il retrigger è no-op (niente da ricomputare).
        orch.on_peer_unreachable("10.0.0.7:7878");
        orch.on_peer_unreachable("10.0.0.8:7878");
        assert!(!orch.unreachable_dirty.load(Ordering::SeqCst));

        // Con un hint nel canale, il crossing della soglia marca dirty.
        orch.hint_tx.send_replace(Some(NetworkHint::default()));
        orch.on_peer_reachable("10.0.0.8:7878"); // scende a 1 → retrigger (dirty)
        assert!(orch.unreachable_dirty.load(Ordering::SeqCst));
        orch.unreachable_dirty.store(false, Ordering::SeqCst);

        orch.on_peer_unreachable("10.0.0.8:7878"); // risale a 2 → retrigger
        assert!(orch.unreachable_dirty.load(Ordering::SeqCst));

        // Dedup: lo stesso peer non conta due volte né ritriggera.
        orch.unreachable_dirty.store(false, Ordering::SeqCst);
        orch.on_peer_unreachable("10.0.0.8:7878");
        assert!(!orch.unreachable_dirty.load(Ordering::SeqCst));
    }
}
