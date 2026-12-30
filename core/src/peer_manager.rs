// core/src/peer_manager.rs
// PeerManager — gestione centralizzata del lifecycle dei peer.
// mDNS/NWBrowser sono solo "radar" per il first-contact.
// QUIC PING decide la vita/morte dei peer.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;

use crate::event_bus::{self, DropLinkEvent};

// ── Configuration ───────────────────────────────────────────

/// Tick di heartbeat ogni 5 s.
const HEARTBEAT_INTERVAL_SECS: u64 = 5;
/// Ping falliti di seguito prima di rimuovere il peer. Con 1 un solo ping
/// lento (test reale: ritardo di 6 s) faceva sparire il peer dalla UI.
const MAX_FAILURES: u32 = 2;
const PING_TIMEOUT_MS: u64 = 5000;
/// TTL massimo per entry in `pinging`. Se un task ping panica o viene
/// cancellato senza pulire la sua entry, GC opportunistico lo rimuove dopo
/// 30s in modo che il peer possa essere ri-pingato.
const PINGING_TTL_SECS: u64 = 30;
/// Per quanto il heartbeat continua a pingare un peer rimosso per ping falliti.
/// mdns-sd non riemette `ServiceResolved` per un servizio già in cache, quindi
/// senza questi ping il peer torna solo quando si riannuncia.
const LOST_RETRY_SECS: u64 = 300;

// ── Types ───────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct Peer {
    pub id: String,
    pub name: String,
    pub display_name: String,
    pub ip: String,
    pub port: u16,
    pub os: String,
    pub status: String,
    pub version: String,
    #[serde(skip)]
    pub cert_fingerprint: String,
    #[serde(skip)]
    pub fail_count: u32,
    #[serde(skip)]
    pub last_heartbeat: Instant,
}

#[derive(Debug, Deserialize)]
struct PingResponse {
    status: Option<String>,
    display_name: Option<String>,
    version: Option<String>,
    os: Option<String>,
    #[allow(dead_code)]
    port: Option<u16>,
    #[allow(dead_code)]
    pending_requests: Option<usize>,
}

/// Outcome of parsing a PING response — pure function, testable without QUIC.
#[derive(Debug, PartialEq, Eq)]
pub enum PeerFate {
    /// Peer alive with the same status (no event needed).
    Alive,
    /// Peer alive but status changed — UI must be updated.
    StatusChanged { new_status: String },
    /// Peer requested removal (remote side told us to drop it).
    Remove,
}

/// Parse a PING response JSON and decide the peer's fate relative to `current_status`.
/// Pure function: no I/O, no locks. Used by heartbeat_tick and directly by unit tests.
pub fn decide_peer_fate(resp: &serde_json::Value, current_status: &str) -> PeerFate {
    if resp.get("remove_me").and_then(|v| v.as_bool()).unwrap_or(false) {
        return PeerFate::Remove;
    }
    let new_status = resp
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("available")
        .to_string();
    if new_status != current_status {
        PeerFate::StatusChanged { new_status }
    } else {
        PeerFate::Alive
    }
}

// ── Global State ────────────────────────────────────────────

struct PeerManagerInner {
    peers: HashMap<String, Peer>,
    own_instance_id: Option<String>,
    /// Ping in corso: IP:port → Instant di start. TTL via `pinging_gc` per
    /// proteggere da leak se un task ping panica senza pulire la propria entry.
    pinging: HashMap<String, Instant>,
    /// Peer rimossi per ping falliti, con l'istante della rimozione.
    lost: HashMap<String, (Peer, Instant)>,
}

static MANAGER: OnceLock<Mutex<PeerManagerInner>> = OnceLock::new();

/// Token di cancellazione del loop heartbeat. Sostituito ad ogni restart.
static HEARTBEAT_CANCEL: OnceLock<Mutex<Option<CancellationToken>>> = OnceLock::new();

/// Flag globale: se true, heartbeat_tick salta l'esecuzione (background mode).
static HEARTBEAT_PAUSED: AtomicBool = AtomicBool::new(false);

/// Garantisce che il replay hook sia registrato una sola volta.
static REPLAY_HOOK_REGISTERED: OnceLock<()> = OnceLock::new();

fn mgr() -> &'static Mutex<PeerManagerInner> {
    let m = MANAGER.get_or_init(|| {
        Mutex::new(PeerManagerInner {
            peers: HashMap::new(),
            own_instance_id: None,
            pinging: HashMap::new(),
            lost: HashMap::new(),
        })
    });
    REPLAY_HOOK_REGISTERED.get_or_init(|| {
        event_bus::register_replay_hook(replay_snapshot_to_bus);
    });
    m
}

/// GC opportunistico: droppa entry in `pinging` più vecchie di `PINGING_TTL_SECS`.
/// Protegge da leak se un task ping panica o viene cancellato senza pulire la
/// propria entry. Chiamato all'inizio di ogni `on_discovered` e `heartbeat_tick`.
fn pinging_gc(m: &mut PeerManagerInner) {
    let cutoff = Duration::from_secs(PINGING_TTL_SECS);
    m.pinging.retain(|_, started| started.elapsed() < cutoff);
}

/// Replay hook chiamato da `event_bus::register_callback`: re-emette un
/// `PeerAdded` per ogni peer attualmente noto al PeerManager, così che una
/// UI che si collega al bus in ritardo (es. splash su macOS) riceva lo stato
/// corrente invece di perdere gli eventi emessi prima della registrazione.
pub fn replay_snapshot_to_bus() {
    let snapshot: Vec<DropLinkEvent> = mgr()
        .lock()
        .map(|m| {
            m.peers
                .iter()
                .map(|(key, peer)| DropLinkEvent::PeerAdded {
                    id: key.clone(),
                    name: peer.name.clone(),
                    display_name: peer.display_name.clone(),
                    ip: peer.ip.clone(),
                    port: peer.port,
                    os: peer.os.clone(),
                    status: peer.status.clone(),
                    version: peer.version.clone(),
                })
                .collect()
        })
        .unwrap_or_default();

    if !snapshot.is_empty() {
        tracing::info!(
            "[PeerManager] Replaying {} peer(s) to newly registered callback",
            snapshot.len()
        );
    }

    for event in snapshot {
        event_bus::emit(event);
    }
}

fn heartbeat_cancel_slot() -> &'static Mutex<Option<CancellationToken>> {
    HEARTBEAT_CANCEL.get_or_init(|| Mutex::new(None))
}

// ── Public API ──────────────────────────────────────────────

/// Get the QUIC certificate fingerprint for a peer identified by ip:port.
pub fn get_peer_fingerprint(ip: &str, port: u16) -> Option<String> {
    let key = format!("{}:{}", ip, port);
    let m = mgr().lock().ok()?;
    m.peers.get(&key).map(|p| p.cert_fingerprint.clone())
}

/// Returns true if a peer with ip:port is currently in the PeerManager.
pub fn has_peer(ip: &str, port: u16) -> bool {
    let key = format!("{}:{}", ip, port);
    mgr().lock().map(|m| m.peers.contains_key(&key)).unwrap_or(false)
}

/// Learn the QUIC certificate fingerprint for a peer, typically piggybacked
/// on an application-level message (e.g. OP_TRANSFER_REQ) when mDNS failed
/// to propagate the TXT record in one direction.
pub fn learn_fingerprint(ip: &str, port: u16, fp: &str, display_name: Option<&str>) {
    if fp.is_empty() {
        return;
    }
    let key = format!("{}:{}", ip, port);

    enum Outcome {
        Filled,
        Mismatch { have: String },
        NoChange,
        NotFound,
    }

    let outcome = {
        let Ok(mut m) = mgr().lock() else { return };
        match m.peers.get_mut(&key) {
            Some(peer) => {
                if peer.cert_fingerprint.is_empty() {
                    peer.cert_fingerprint = fp.to_string();
                    Outcome::Filled
                } else if peer.cert_fingerprint != fp {
                    Outcome::Mismatch {
                        have: peer.cert_fingerprint.clone(),
                    }
                } else {
                    Outcome::NoChange
                }
            }
            None => Outcome::NotFound,
        }
    };

    match outcome {
        Outcome::Filled => {
            tracing::info!(
                "[PeerManager] Learned fingerprint for {} via piggyback: {}",
                key,
                fp
            );
        }
        Outcome::Mismatch { have } => {
            tracing::warn!(
                "[PeerManager] Fingerprint mismatch for {}: have={}, received={} — keeping existing",
                key,
                have,
                fp
            );
        }
        Outcome::NoChange => {}
        Outcome::NotFound => {
            let name = display_name
                .filter(|s| !s.is_empty())
                .unwrap_or("Unknown")
                .to_string();
            tracing::info!(
                "[PeerManager] Materialized peer {} from piggyback (asymmetric discovery): name={} fp={}",
                key,
                name,
                fp
            );
            add_peer(Peer {
                id: key.clone(),
                name: name.clone(),
                display_name: name,
                ip: ip.to_string(),
                port,
                os: String::new(),
                status: "available".into(),
                version: String::new(),
                cert_fingerprint: fp.to_string(),
                fail_count: 0,
                last_heartbeat: Instant::now(),
            });
        }
    }
}

/// Peer confermati.
pub fn peers() -> Vec<Peer> {
    mgr().lock().map(|m| m.peers.values().cloned().collect()).unwrap_or_default()
}

/// Restituisce i peer confermati come JSON array.
pub fn confirmed_peers_json() -> String {
    let m = mgr().lock().unwrap();
    let list: Vec<serde_json::Value> = m
        .peers
        .iter()
        .map(|(key, p)| {
            serde_json::json!({
                "id": key,
                "name": p.name,
                "display_name": p.display_name,
                "ip": p.ip,
                "port": p.port,
                "os": p.os,
                "status": p.status,
                "version": p.version,
            })
        })
        .collect();
    serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_string())
}

/// Setta l'instance_id locale per self-filtering.
pub fn set_own_instance_id(id: String) {
    if let Ok(mut m) = mgr().lock() {
        m.own_instance_id = Some(id);
    }
}

/// Pausa l'heartbeat loop (usato da iOS quando l'app entra in background).
pub fn pause_heartbeat() {
    HEARTBEAT_PAUSED.store(true, Ordering::SeqCst);
    tracing::info!("[PeerManager] Heartbeat paused");
}

/// Riprende l'heartbeat loop dopo pause_heartbeat().
pub fn resume_heartbeat() {
    HEARTBEAT_PAUSED.store(false, Ordering::SeqCst);
    tracing::info!("[PeerManager] Heartbeat resumed");
}

/// Restituisce true se l'heartbeat è in pausa.
pub fn is_heartbeat_paused() -> bool {
    HEARTBEAT_PAUSED.load(Ordering::SeqCst)
}

/// Cancella il loop heartbeat corrente (se in esecuzione). Idempotente.
pub fn cancel_heartbeat() {
    if let Ok(mut guard) = heartbeat_cancel_slot().lock() {
        if let Some(token) = guard.take() {
            token.cancel();
            tracing::info!("[PeerManager] Heartbeat loop cancellation requested");
        }
    }
}

/// Chiamata quando mDNS/NWBrowser scopre un (possibile) peer.
/// Se il peer è già conosciuto aggiorna display_name/status in-place ed emette PeerUpdated.
/// Altrimenti fa un ping di conferma in background e, se risponde, lo aggiunge.
///
/// `discovered_status` è lo status letto dal TXT record (se disponibile).
#[allow(clippy::too_many_arguments)]
pub fn on_discovered(
    id: String,
    ip: String,
    port: u16,
    display_name: String,
    os: String,
    version: String,
    instance_id: String,
    cert_fingerprint: String,
    discovered_status: Option<String>,
) {
    // L'indirizzo arriva da un annuncio non autenticato: il core non contatta se stesso
    // né indirizzi che non sono di un host.
    let not_a_host = ip
        .parse::<std::net::IpAddr>()
        .is_ok_and(|a| a.is_loopback() || a.is_unspecified() || a.is_multicast());
    if is_link_local(&ip) || (not_a_host && !cfg!(test)) {
        tracing::debug!("[PeerManager] Skipping non-routable address: {}", ip);
        return;
    }

    let key = format!("{}:{}", ip, port);

    if let Ok(mut m) = mgr().lock() {
        // Self-filter
        if let Some(ref own) = m.own_instance_id {
            if &instance_id == own {
                return;
            }
        }

        // Già noto: aggiorna display_name/status/cert_fp se cambiano ed emetti PeerUpdated.
        if let Some(peer) = m.peers.get_mut(&key) {
            let mut changed = false;
            if peer.cert_fingerprint.is_empty() {
                peer.cert_fingerprint = cert_fingerprint.clone();
            } else if !cert_fingerprint.is_empty() && peer.cert_fingerprint != cert_fingerprint {
                // Un annuncio non basta a cambiare l'impronta di un peer noto:
                // la conferma il dispositivo che risponde a quell'indirizzo.
                let (ip, key, announced) = (ip.clone(), key.clone(), cert_fingerprint.clone());
                crate::state::get_runtime().spawn(async move {
                    if !fetch_cert_fp_http(&ip, port).await.is_ok_and(|fp| fp == announced) {
                        tracing::warn!("[PeerManager] cert_fp annunciato per {} non confermato: resta quello noto", key);
                        return;
                    }
                    if let Ok(mut m) = mgr().lock() {
                        if let Some(p) = m.peers.get_mut(&key) {
                            p.cert_fingerprint = announced;
                            tracing::info!("[PeerManager] Updated cert_fp for {}", key);
                        }
                    }
                });
            }
            if !display_name.is_empty() && peer.display_name != display_name {
                peer.display_name = display_name.clone();
                peer.name = display_name.clone();
                changed = true;
            }
            if let Some(ref s) = discovered_status {
                if peer.status != *s {
                    peer.status = s.clone();
                    changed = true;
                }
            }
            if changed {
                let event = DropLinkEvent::PeerUpdated {
                    id: key.clone(),
                    status: peer.status.clone(),
                    display_name: peer.display_name.clone(),
                };
                drop(m);
                event_bus::emit(event);
            }
            return;
        }

        // GC delle pinging zombie prima di consultare la map.
        pinging_gc(&mut m);

        // Ping già in corso per questo IP:port → ignora.
        if m.pinging.contains_key(&key) {
            return;
        }

        // Marca pinging in corso (TTL gestito dal GC).
        m.pinging.insert(key.clone(), Instant::now());
    }

    tracing::info!(
        "[PeerManager] on_discovered: {} ({}:{}) os={} cert_fp_len={}",
        display_name,
        ip,
        port,
        os,
        cert_fingerprint.len()
    );

    let quic_ready = crate::state::get_quic_transport().is_some();

    let id_clone = id;
    let ip_clone = ip;
    let display_clone = display_name;
    let os_clone = os;
    let version_clone = version;
    let key_clone = key;
    let cert_fp_clone = cert_fingerprint;

    let handle = tokio::runtime::Handle::try_current()
        .unwrap_or_else(|_| crate::state::get_runtime().handle().clone());
    handle.spawn(async move {
        if !quic_ready {
            for _ in 0..15 {
                tokio::time::sleep(Duration::from_millis(200)).await;
                if crate::state::get_quic_transport().is_some() {
                    break;
                }
            }
            if crate::state::get_quic_transport().is_none() {
                tracing::warn!(
                    "[PeerManager] QUIC still not ready after 3s — skipping {}:{}",
                    ip_clone,
                    port
                );
                if let Ok(mut m) = mgr().lock() {
                    m.pinging.remove(&key_clone);
                }
                return;
            }
        }

        // Se cert_fp è vuoto, prova a recuperarlo via HTTP GET /api/ping.
        let cert_fp_final = if cert_fp_clone.is_empty() {
            tracing::info!(
                "[PeerManager] cert_fp empty for {}:{}, fetching via HTTP /api/ping",
                ip_clone,
                port
            );
            match fetch_cert_fp_http(&ip_clone, port).await {
                Ok(fp) if !fp.is_empty() => {
                    tracing::info!(
                        "[PeerManager] Recovered cert_fp={}... for {}:{} via HTTP",
                        &fp[..8.min(fp.len())],
                        ip_clone,
                        port
                    );
                    fp
                }
                Ok(_) => {
                    tracing::warn!(
                        "[PeerManager] HTTP /api/ping returned empty cert_fp for {}:{}",
                        ip_clone,
                        port
                    );
                    if let Ok(mut m) = mgr().lock() {
                        m.pinging.remove(&key_clone);
                    }
                    return;
                }
                Err(e) => {
                    tracing::warn!(
                        "[PeerManager] HTTP /api/ping failed for {}:{}: {}",
                        ip_clone,
                        port,
                        e
                    );
                    if let Ok(mut m) = mgr().lock() {
                        m.pinging.remove(&key_clone);
                    }
                    return;
                }
            }
        } else {
            cert_fp_clone
        };

        tracing::info!(
            "[PeerManager] Pinging {}:{} (QUIC port {}, fp={}...)",
            ip_clone,
            port,
            port + 1,
            &cert_fp_final[..8.min(cert_fp_final.len())]
        );
        match ping_peer_full(&ip_clone, port, &cert_fp_final).await {
            Ok(resp) => {
                tracing::info!(
                    "[PeerManager] Peer confirmed: {}:{} ({})",
                    ip_clone,
                    port,
                    display_clone
                );
                let peer = Peer {
                    id: id_clone,
                    name: display_clone.clone(),
                    display_name: resp.display_name.unwrap_or(display_clone),
                    ip: ip_clone.clone(),
                    port,
                    os: resp.os.unwrap_or(os_clone),
                    status: resp.status.unwrap_or_else(|| "available".into()),
                    version: resp.version.unwrap_or(version_clone),
                    cert_fingerprint: cert_fp_final,
                    fail_count: 0,
                    last_heartbeat: Instant::now(),
                };
                if let Ok(mut m) = mgr().lock() {
                    m.pinging.remove(&key_clone);
                }
                // TT-03: il peer risponde — rimuovilo dagli irraggiungibili.
                crate::state::network_orchestrator().on_peer_reachable(&key_clone);
                add_peer(peer);
            }
            Err(e) => {
                tracing::warn!(
                    "[PeerManager] Ping failed for {}:{} — not adding: {}",
                    ip_clone,
                    port,
                    e
                );
                // Niente cooldown: il prossimo on_discovered (es. nuovo
                // ServiceResolved o reflex) ritenta immediatamente.
                if let Ok(mut m) = mgr().lock() {
                    m.pinging.remove(&key_clone);
                }
                // TT-03: peer visibile via mDNS ma irraggiungibile via HTTP —
                // il segnale più forte di AP isolation. Alimenta la detection
                // (dedup e soglia >=2 gestiti dall'orchestrator, nessun timer).
                crate::state::network_orchestrator().on_peer_unreachable(&key_clone);
            }
        }
    });
}

/// Restituisce true se l'IP è link-local (IPv4 169.254/16 o IPv6 fe80::/10).
fn is_link_local(ip: &str) -> bool {
    match ip.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(v4)) => v4.is_link_local(),
        Ok(std::net::IpAddr::V6(v6)) => {
            let seg0 = v6.segments()[0];
            (seg0 & 0xffc0) == 0xfe80
        }
        Err(_) => ip.starts_with("169.254.") || ip.to_lowercase().starts_with("fe80:"),
    }
}

/// Avvia il heartbeat loop. Chiamate multiple cancellano il loop precedente.
pub fn start_heartbeat_loop(rt: &tokio::runtime::Runtime) {
    cancel_heartbeat();

    let cancel = CancellationToken::new();
    if let Ok(mut guard) = heartbeat_cancel_slot().lock() {
        *guard = Some(cancel.clone());
    }

    rt.spawn(async move {
        let mut interval =
            tokio::time::interval(Duration::from_secs(HEARTBEAT_INTERVAL_SECS));
        // Dopo un tick lento non recupera i tick persi a raffica.
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        interval.tick().await; // skip first immediate tick

        loop {
            tokio::select! {
                _ = cancel.cancelled() => {
                    tracing::info!("[PeerManager] Heartbeat loop cancelled");
                    break;
                }
                _ = interval.tick() => {
                    if is_heartbeat_paused() {
                        tracing::trace!("[PeerManager] Heartbeat paused — skipping tick");
                        continue;
                    }
                    heartbeat_tick().await;
                }
            }
        }
    });
}

/// Rimuove tutti i peer (cleanup).
pub fn clear() {
    if let Ok(mut m) = mgr().lock() {
        m.peers.clear();
        m.pinging.clear();
        m.lost.clear();
    }
}

// ── Internal ────────────────────────────────────────────────

fn add_peer(peer: Peer) {
    let key = format!("{}:{}", peer.ip, peer.port);
    let event = DropLinkEvent::PeerAdded {
        id: key.clone(),
        name: peer.name.clone(),
        display_name: peer.display_name.clone(),
        ip: peer.ip.clone(),
        port: peer.port,
        os: peer.os.clone(),
        status: peer.status.clone(),
        version: peer.version.clone(),
    };

    // Già in lista (mDNS e heartbeat lo ritrovano insieme): niente secondo PeerAdded.
    let existed = mgr().lock().map(|mut m| {
        m.lost.remove(&key);
        m.peers.insert(key, peer).is_some()
    }).unwrap_or(false);
    if !existed {
        event_bus::emit(event);
    }
}

/// `keep` tiene il peer tra i persi, che il heartbeat continua a pingare.
fn remove_peer(key: &str, keep: bool) {
    let removed = if let Ok(mut m) = mgr().lock() {
        let p = m.peers.remove(key);
        if let (true, Some(p)) = (keep, &p) {
            m.lost.insert(key.to_string(), (p.clone(), Instant::now()));
        }
        p
    } else {
        None
    };

    if removed.is_some() {
        event_bus::emit(DropLinkEvent::PeerRemoved {
            id: key.to_string(),
        });
        tracing::info!("[PeerManager] Peer removed (heartbeat fail): {}", key);
    }
}

async fn heartbeat_tick() {
    // GC dei pinging zombie prima di tutto.
    if let Ok(mut m) = mgr().lock() {
        pinging_gc(&mut m);
    }

    // Peer in lista più peer persi da meno di LOST_RETRY_SECS (flag true).
    let peers_snapshot: Vec<(String, Peer, bool)> = mgr()
        .lock()
        .map(|mut m| {
            m.lost.retain(|_, (_, at)| at.elapsed() < Duration::from_secs(LOST_RETRY_SECS));
            let live = m.peers.iter().map(|(k, p)| (k.clone(), p.clone(), false));
            let lost = m.lost.iter().map(|(k, (p, _))| (k.clone(), p.clone(), true));
            live.chain(lost).collect()
        })
        .unwrap_or_default();

    // 1 ping per peer per tick.
    let mut set = tokio::task::JoinSet::new();
    for (key, p, lost) in peers_snapshot {
        set.spawn(async move {
            let outcome = ping_alive(&p.ip, p.port, &p.cert_fingerprint, &p.status, lost).await;
            (key, outcome, lost)
        });
    }

    while let Some(result) = set.join_next().await {
        let Ok((key, outcome, lost)) = result else { continue };
        if lost {
            match outcome {
                Ok(PeerFate::Alive) | Ok(PeerFate::StatusChanged { .. }) => {
                    let found = mgr().lock().ok().and_then(|mut m| {
                        let (mut p, _) = m.lost.remove(&key)?;
                        if m.peers.contains_key(&key) {
                            return None; // già riscoperto da mDNS
                        }
                        if let Ok(PeerFate::StatusChanged { new_status }) = &outcome {
                            p.status = new_status.clone();
                        }
                        p.fail_count = 0;
                        p.last_heartbeat = Instant::now();
                        Some(p)
                    });
                    if let Some(p) = found {
                        tracing::info!("[PeerManager] Peer ritrovato dal heartbeat: {}", key);
                        add_peer(p);
                    }
                }
                Ok(PeerFate::Remove) => {
                    if let Ok(mut m) = mgr().lock() {
                        m.lost.remove(&key);
                    }
                }
                Err(_) => {}
            }
            continue;
        }
        match outcome {
            Ok(PeerFate::Alive) => {
                if let Ok(mut m) = mgr().lock() {
                    if let Some(peer) = m.peers.get_mut(&key) {
                        peer.fail_count = 0;
                        peer.last_heartbeat = Instant::now();
                    }
                }
            }
            Ok(PeerFate::StatusChanged { new_status }) => {
                let event = if let Ok(mut m) = mgr().lock() {
                    if let Some(peer) = m.peers.get_mut(&key) {
                        peer.fail_count = 0;
                        peer.last_heartbeat = Instant::now();
                        peer.status = new_status.clone();
                        Some(DropLinkEvent::PeerUpdated {
                            id: key.clone(),
                            status: peer.status.clone(),
                            display_name: peer.display_name.clone(),
                        })
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(ev) = event {
                    event_bus::emit(ev);
                }
            }
            Ok(PeerFate::Remove) => {
                tracing::info!("[PeerManager] ping returned Remove for {}", key);
                remove_peer(&key, false);
            }
            Err(e) => {
                let fails = mgr().lock().ok()
                    .and_then(|mut m| m.peers.get_mut(&key).map(|p| { p.fail_count += 1; p.fail_count }))
                    .unwrap_or(MAX_FAILURES);
                tracing::warn!("[PeerManager] ping fail {}/{} for {}: {}", fails, MAX_FAILURES, key, e);
                if fails >= MAX_FAILURES {
                    remove_peer(&key, true);
                }
            }
        }
    }
}

/// HTTP PING — heartbeat su TCP/HTTP (`/api/ping`) invece di QUIC.
///
/// Background del cambio: il flow QUIC è UDP, e il kernel Linux Android
/// (Xiaomi/AOSP verificato) ha `nf_conntrack_udp_timeout = 30s`. Una conn
/// QUIC idle perde l'entry conntrack dopo 30s e tutti i pacchetti successivi
/// vengono droppati nel chain INPUT prima di raggiungere il socket. Quinn
/// `keep_alive_interval` può mitigare ma non eliminare il problema (un keep
/// perso = drop). HTTP/TCP sfrutta `nf_conntrack_tcp_timeout_established =
/// 5 giorni` su Linux, oltre allo stato esplicito FIN/RST: niente "silent
/// close" come UDP, niente perdita di sessione transitoria. Le riconferme
/// del trasferimento file restano su QUIC (gli unici flow che durano
/// abbastanza da beneficiare di keepalive interno e che muovono dati a
/// velocità reale).
async fn ping_alive(
    ip: &str,
    port: u16,
    _cert_fp: &str,
    current_status: &str,
    lost: bool,
) -> Result<PeerFate, String> {
    // Peer perso: un solo tentativo da 1 s. Un host sparito non deve
    // allungare il tick, che aspetta i ping di tutti i peer.
    let resp = if lost {
        tokio::time::timeout(Duration::from_secs(1), http_ping_request(ip, port))
            .await
            .map_err(|_| "lost ping timeout".to_string())??
    } else {
        // Retry intra-tick su read/write timeout: iOS sospende l'event loop axum
        // quando l'app va in background, ma il TCP socket continua ad accettare.
        // Quindi connect riesce, write riesce, ma la GET resta in pending finché
        // l'app non torna in foreground. Senza retry, un singolo tick durante una
        // pausa transitoria (iOS swap di app) rimuoverebbe il peer.
        // `Connection refused` (peer offline) NON è retriable — fail-fast.
        match http_ping_request(ip, port).await {
            Ok(r) => r,
            Err(e) if is_http_transient(&e) => {
                tracing::info!("[PeerManager] http-ping retry for {}:{} ({})", ip, port, e);
                http_ping_request(ip, port).await?
            }
            Err(e) => return Err(e),
        }
    };
    // `decide_peer_fate` lavora su un JSON Value (storico). Ricostruiamo il
    // subset rilevante.
    let json = serde_json::json!({
        "status": resp.status.as_deref().unwrap_or("available"),
    });
    match decide_peer_fate(&json, current_status) {
        PeerFate::Remove => Err("remove_me".to_string()),
        fate => Ok(fate),
    }
}

fn is_http_transient(e: &str) -> bool {
    // Errori transitori che meritano un retry intra-tick.
    // - timeouts: latenza WiFi
    // - connect refused / reset: peer ha appena pubblicato il TXT ma il suo
    //   socket TCP non è ancora ready (caso comune all'apertura della Share
    //   Extension iOS: l'iPhone advertise prima che l'HTTP server sia pronto).
    e == "read timeout"
        || e == "write timeout"
        || e == "connect timeout"
        || e.starts_with("connect: Connection refused")
        || e.starts_with("connect: Connection reset")
}

/// Recupera il `cert_fp` del peer via HTTP GET `/api/ping`.
async fn fetch_cert_fp_http(ip: &str, port: u16) -> Result<String, String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    let addr = format!("{}:{}", ip, port);
    let request = format!(
        "GET /api/ping HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nAccept: application/json\r\n\r\n",
        addr
    );

    let mut stream = tokio::time::timeout(
        Duration::from_millis(PING_TIMEOUT_MS),
        TcpStream::connect(&addr),
    )
    .await
    .map_err(|_| "http connect timeout".to_string())?
    .map_err(|e| format!("http connect: {e}"))?;

    tokio::time::timeout(
        Duration::from_millis(PING_TIMEOUT_MS),
        stream.write_all(request.as_bytes()),
    )
    .await
    .map_err(|_| "http write timeout".to_string())?
    .map_err(|e| format!("http write: {e}"))?;

    let mut buf = Vec::with_capacity(1024);
    tokio::time::timeout(
        Duration::from_millis(PING_TIMEOUT_MS),
        (&mut stream).take(64 * 1024).read_to_end(&mut buf), // la risposta vera è un JSON piccolo
    )
    .await
    .map_err(|_| "http read timeout".to_string())?
    .map_err(|e| format!("http read: {e}"))?;

    let text = std::str::from_utf8(&buf).map_err(|e| format!("http utf8: {e}"))?;

    let body_start = text
        .find("\r\n\r\n")
        .ok_or_else(|| "malformed http response (no body)".to_string())?
        + 4;
    let body = &text[body_start..];

    let json_str = if body.starts_with('{') {
        body
    } else if let Some(nl) = body.find("\r\n") {
        &body[nl + 2..]
    } else {
        body
    };

    let v: serde_json::Value =
        serde_json::from_str(json_str.trim()).map_err(|e| format!("http json: {e}"))?;

    Ok(v["cert_fp"].as_str().unwrap_or("").to_string())
}

/// Initial confirm ping (post-discovery) — anch'esso su HTTP per coerenza
/// con `ping_alive` e per ereditare la stessa robustezza conntrack. Stesso
/// pattern di retry intra-tick per resistere a pause transitorie del peer.
async fn ping_peer_full(ip: &str, port: u16, _cert_fp: &str) -> Result<PingResponse, String> {
    match http_ping_request(ip, port).await {
        Ok(r) => Ok(r),
        Err(e) if is_http_transient(&e) => {
            tracing::info!("[PeerManager] initial-ping retry for {}:{} ({})", ip, port, e);
            // Pausa breve prima del retry: copre il caso "peer ha appena
            // advertised ma il suo TCP listener non è ancora pronto" (tipico
            // all'apertura via Share Extension iOS, dove discovery e HTTP
            // bring-up sono race-y).
            tokio::time::sleep(Duration::from_millis(300)).await;
            http_ping_request(ip, port).await
        }
        Err(e) => Err(e),
    }
}

/// Esegue GET /api/ping HTTP/1.1 verso il peer e ritorna il `PingResponse`
/// parsato. Il body include `cert_fp` ma noi qui restituiamo solo i campi
/// `PingResponse` standard (cert_fp viene già recuperato altrove via
/// `fetch_cert_fp_http`). Single-shot, niente keepalive: HTTP è già
/// abbastanza leggero a 5s di intervallo (≈ 1 KB on-wire).
async fn http_ping_request(ip: &str, port: u16) -> Result<PingResponse, String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    let addr = format!("{}:{}", ip, port);
    let request = format!(
        "GET /api/ping HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nAccept: application/json\r\n\r\n",
        addr
    );

    let mut stream = tokio::time::timeout(
        Duration::from_millis(PING_TIMEOUT_MS),
        TcpStream::connect(&addr),
    )
    .await
    .map_err(|_| "connect timeout".to_string())?
    .map_err(|e| format!("connect: {e}"))?;

    tokio::time::timeout(
        Duration::from_millis(PING_TIMEOUT_MS),
        stream.write_all(request.as_bytes()),
    )
    .await
    .map_err(|_| "write timeout".to_string())?
    .map_err(|e| format!("write: {e}"))?;

    let mut buf = Vec::with_capacity(1024);
    tokio::time::timeout(
        Duration::from_millis(PING_TIMEOUT_MS),
        (&mut stream).take(64 * 1024).read_to_end(&mut buf), // la risposta vera è un JSON piccolo
    )
    .await
    .map_err(|_| "read timeout".to_string())?
    .map_err(|e| format!("read: {e}"))?;

    let text = std::str::from_utf8(&buf).map_err(|e| format!("utf8: {e}"))?;

    let body_start = text
        .find("\r\n\r\n")
        .ok_or_else(|| "malformed http response (no body)".to_string())?
        + 4;
    let body = &text[body_start..];

    // Chunked transfer-encoding: il primo line del body è la dimensione hex
    // del primo chunk. Salta una riga se il body non parte direttamente
    // con `{`.
    let json_str = if body.starts_with('{') {
        body
    } else if let Some(nl) = body.find("\r\n") {
        &body[nl + 2..]
    } else {
        body
    };

    let v: serde_json::Value =
        serde_json::from_str(json_str.trim()).map_err(|e| format!("json: {e}"))?;

    Ok(PingResponse {
        status: v["status"].as_str().map(|s| s.to_string()),
        display_name: v["display_name"].as_str().map(|s| s.to_string()),
        version: v["version"].as_str().map(|s| s.to_string()),
        os: v["os"].as_str().map(|s| s.to_string()),
        port: v["port"].as_u64().map(|p| p as u16),
        pending_requests: v["pending_requests"].as_u64().map(|p| p as usize),
    })
}

// ── Test hooks ──────────────────────────────────────────────

#[cfg(test)]
fn insert_peer_for_test(peer: Peer) {
    if let Ok(mut m) = mgr().lock() {
        let key = format!("{}:{}", peer.ip, peer.port);
        m.peers.insert(key, peer);
    }
}

#[cfg(test)]
fn peer_count_for_test() -> usize {
    mgr().lock().map(|m| m.peers.len()).unwrap_or(0)
}

#[cfg(test)]
fn pinging_len_for_test() -> usize {
    mgr().lock().map(|m| m.pinging.len()).unwrap_or(0)
}

#[cfg(test)]
fn has_peer_for_test(key: &str) -> bool {
    mgr().lock().map(|m| m.peers.contains_key(key)).unwrap_or(false)
}

// ── Tests ───────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU32, Ordering as AtomicOrdering};
    use std::sync::Mutex as StdMutex;

    static TEST_LOCK: OnceLock<StdMutex<()>> = OnceLock::new();
    fn test_guard() -> std::sync::MutexGuard<'static, ()> {
        TEST_LOCK
            .get_or_init(|| StdMutex::new(()))
            .lock()
            .unwrap_or_else(|p| p.into_inner())
    }

    fn reset_state() {
        if let Ok(mut m) = mgr().lock() {
            m.peers.clear();
            m.pinging.clear();
            m.lost.clear();
            m.own_instance_id = None;
        }
        HEARTBEAT_PAUSED.store(false, Ordering::SeqCst);
        if let Ok(mut guard) = heartbeat_cancel_slot().lock() {
            if let Some(t) = guard.take() {
                t.cancel();
            }
        }
    }

    fn make_peer(key_ip: &str, port: u16, status: &str) -> Peer {
        Peer {
            id: format!("id-{}", key_ip),
            name: "name".into(),
            display_name: "Display".into(),
            ip: key_ip.into(),
            port,
            os: "mac".into(),
            status: status.into(),
            version: "2.0".into(),
            cert_fingerprint: "deadbeef".into(),
            fail_count: 0,
            last_heartbeat: Instant::now(),
        }
    }

    static EVENT_CALL_COUNT: AtomicU32 = AtomicU32::new(0);
    static LAST_EVENT_JSON: OnceLock<StdMutex<String>> = OnceLock::new();

    fn last_event_slot() -> &'static StdMutex<String> {
        LAST_EVENT_JSON.get_or_init(|| StdMutex::new(String::new()))
    }

    unsafe extern "C" fn counting_callback(json: *const std::os::raw::c_char) {
        if json.is_null() {
            return;
        }
        let s = unsafe { std::ffi::CStr::from_ptr(json) }
            .to_str()
            .unwrap_or("")
            .to_string();
        if let Ok(mut slot) = last_event_slot().lock() {
            *slot = s;
        }
        EVENT_CALL_COUNT.fetch_add(1, AtomicOrdering::SeqCst);
    }

    fn reset_events() {
        EVENT_CALL_COUNT.store(0, AtomicOrdering::SeqCst);
        if let Ok(mut slot) = last_event_slot().lock() {
            slot.clear();
        }
        event_bus::register_callback(counting_callback);
    }

    // ── decide_peer_fate ────────────────────────────────────

    #[test]
    fn test_decide_peer_fate_alive_same_status() {
        let resp = json!({ "status": "available" });
        assert_eq!(decide_peer_fate(&resp, "available"), PeerFate::Alive);
    }

    #[test]
    fn test_decide_peer_fate_status_changed() {
        let resp = json!({ "status": "busy" });
        assert_eq!(
            decide_peer_fate(&resp, "available"),
            PeerFate::StatusChanged { new_status: "busy".to_string() }
        );
    }

    #[test]
    fn test_decide_peer_fate_remove_me_flag() {
        let resp = json!({ "status": "available", "remove_me": true });
        assert_eq!(decide_peer_fate(&resp, "available"), PeerFate::Remove);
    }

    #[test]
    fn test_decide_peer_fate_missing_status_defaults_available() {
        let resp = json!({});
        assert_eq!(decide_peer_fate(&resp, "available"), PeerFate::Alive);
    }

    #[test]
    fn test_decide_peer_fate_missing_remove_me_is_false() {
        let resp = json!({ "status": "available" });
        assert_ne!(decide_peer_fate(&resp, "available"), PeerFate::Remove);
    }

    // ── PeerUpdated emission on on_discovered ────────────────

    #[test]
    fn test_peer_updated_emitted_on_discovered_status_change() {
        let _g = test_guard();
        reset_state();
        reset_events();

        insert_peer_for_test(make_peer("10.0.0.5", 7878, "available"));
        let before = EVENT_CALL_COUNT.load(AtomicOrdering::SeqCst);

        on_discovered(
            "id".into(),
            "10.0.0.5".into(),
            7878,
            "Display".into(),
            "mac".into(),
            "2.0".into(),
            "other-instance".into(),
            "deadbeef".into(),
            Some("busy".into()),
        );

        let after = EVENT_CALL_COUNT.load(AtomicOrdering::SeqCst);
        assert!(after > before, "PeerUpdated should be emitted");

        let evt = last_event_slot().lock().unwrap().clone();
        assert!(evt.contains("peer_updated"), "event should be peer_updated: {}", evt);
        assert!(evt.contains("busy"), "event should contain new status: {}", evt);
    }

    #[test]
    fn test_peer_updated_not_emitted_when_nothing_changes() {
        let _g = test_guard();
        reset_state();
        reset_events();

        insert_peer_for_test(make_peer("10.0.0.6", 7878, "available"));
        let before = EVENT_CALL_COUNT.load(AtomicOrdering::SeqCst);

        on_discovered(
            "id".into(),
            "10.0.0.6".into(),
            7878,
            "Display".into(),
            "mac".into(),
            "2.0".into(),
            "other-instance".into(),
            "deadbeef".into(),
            Some("available".into()),
        );

        assert_eq!(EVENT_CALL_COUNT.load(AtomicOrdering::SeqCst), before);
    }

    // ── IPv6 link-local filter ──────────────────────────────

    #[test]
    fn test_on_discovered_filters_ipv6_link_local() {
        let _g = test_guard();
        reset_state();

        on_discovered(
            "id".into(),
            "fe80::1".into(),
            7878,
            "Display".into(),
            "mac".into(),
            "2.0".into(),
            "other-instance".into(),
            "deadbeef".into(),
            None,
        );

        assert_eq!(pinging_len_for_test(), 0);
        assert_eq!(peer_count_for_test(), 0);
    }

    #[test]
    fn test_on_discovered_filters_ipv6_link_local_uppercase() {
        let _g = test_guard();
        reset_state();

        on_discovered(
            "id".into(),
            "FE80::abcd".into(),
            7878,
            "Display".into(),
            "mac".into(),
            "2.0".into(),
            "other-instance".into(),
            "deadbeef".into(),
            None,
        );

        assert_eq!(pinging_len_for_test(), 0);
    }

    #[test]
    fn test_on_discovered_filters_ipv4_link_local() {
        let _g = test_guard();
        reset_state();

        on_discovered(
            "id".into(),
            "169.254.1.2".into(),
            7878,
            "Display".into(),
            "mac".into(),
            "2.0".into(),
            "other-instance".into(),
            "deadbeef".into(),
            None,
        );

        assert_eq!(pinging_len_for_test(), 0);
    }

    // ── pinging GC ──────────────────────────────────────────

    #[test]
    fn test_pinging_gc_removes_zombie_entries() {
        let _g = test_guard();
        reset_state();

        // Inject a zombie pinging entry older than TTL.
        if let Ok(mut m) = mgr().lock() {
            let zombie_at =
                Instant::now() - Duration::from_secs(PINGING_TTL_SECS + 5);
            m.pinging.insert("10.0.0.99:7878".into(), zombie_at);
        }
        assert_eq!(pinging_len_for_test(), 1);

        if let Ok(mut m) = mgr().lock() {
            pinging_gc(&mut m);
        }
        assert_eq!(
            pinging_len_for_test(),
            0,
            "GC must drop entries older than PINGING_TTL_SECS"
        );
    }

    #[test]
    fn test_pinging_gc_keeps_fresh_entries() {
        let _g = test_guard();
        reset_state();

        if let Ok(mut m) = mgr().lock() {
            m.pinging.insert("10.0.0.50:7878".into(), Instant::now());
        }
        assert_eq!(pinging_len_for_test(), 1);

        if let Ok(mut m) = mgr().lock() {
            pinging_gc(&mut m);
        }
        assert_eq!(pinging_len_for_test(), 1, "fresh entries must survive GC");
    }

    // ── Heartbeat pause/resume ──────────────────────────────

    #[test]
    fn test_heartbeat_pause_and_resume_flags() {
        let _g = test_guard();
        reset_state();

        assert!(!is_heartbeat_paused());
        pause_heartbeat();
        assert!(is_heartbeat_paused());
        resume_heartbeat();
        assert!(!is_heartbeat_paused());
    }

    // ── Heartbeat cancel replaces previous ──────────────────

    #[test]
    fn test_heartbeat_cancel_replaces_previous() {
        let _g = test_guard();
        reset_state();

        let rt1 = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        start_heartbeat_loop(&rt1);

        let first_token = heartbeat_cancel_slot()
            .lock()
            .unwrap()
            .as_ref()
            .map(|t| t.clone());
        assert!(first_token.is_some());

        start_heartbeat_loop(&rt1);
        let second_token = heartbeat_cancel_slot()
            .lock()
            .unwrap()
            .as_ref()
            .map(|t| t.clone());
        assert!(second_token.is_some());
        assert!(
            first_token.unwrap().is_cancelled(),
            "previous token must be cancelled"
        );

        cancel_heartbeat();
        assert!(second_token.unwrap().is_cancelled());
    }

    // ── remove_me flag triggers removal (via decide_peer_fate) ──

    #[test]
    fn test_remove_me_response_parses_to_remove() {
        let resp = json!({ "remove_me": true, "status": "available" });
        assert_eq!(decide_peer_fate(&resp, "available"), PeerFate::Remove);
    }

    #[test]
    fn test_remove_peer_helper_emits_event_and_clears() {
        let _g = test_guard();
        reset_state();
        reset_events();

        insert_peer_for_test(make_peer("10.0.0.30", 7878, "available"));
        assert!(has_peer_for_test("10.0.0.30:7878"));

        remove_peer("10.0.0.30:7878", true);

        assert!(!has_peer_for_test("10.0.0.30:7878"));
        assert!(mgr().lock().unwrap().lost.contains_key("10.0.0.30:7878"));
        let evt = last_event_slot().lock().unwrap().clone();
        assert!(evt.contains("peer_removed"), "event: {}", evt);
    }

    // ── is_link_local helper ────────────────────────────────

    #[test]
    fn test_is_link_local_matcher() {
        assert!(is_link_local("169.254.10.1"));
        assert!(is_link_local("fe80::1"));
        assert!(is_link_local("FE80::abcd"));
        assert!(is_link_local("fe80:0:0:0::1"));
        assert!(!is_link_local("10.0.0.1"));
        assert!(!is_link_local("192.168.1.1"));
        assert!(!is_link_local("2001:db8::1"));
    }

    #[test]
    fn test_learn_fingerprint_fills_empty() {
        let _g = test_guard();
        reset_state();
        let mut p = make_peer("10.0.0.5", 7878, "available");
        p.cert_fingerprint = String::new();
        insert_peer_for_test(p);

        learn_fingerprint("10.0.0.5", 7878, "abc123", None);

        assert_eq!(get_peer_fingerprint("10.0.0.5", 7878).as_deref(), Some("abc123"));
    }

    #[test]
    fn test_learn_fingerprint_preserves_existing_on_mismatch() {
        let _g = test_guard();
        reset_state();
        insert_peer_for_test(make_peer("10.0.0.6", 7878, "available"));

        learn_fingerprint("10.0.0.6", 7878, "different", None);

        assert_eq!(get_peer_fingerprint("10.0.0.6", 7878).as_deref(), Some("deadbeef"));
    }

    #[test]
    fn test_learn_fingerprint_ignores_empty_input() {
        let _g = test_guard();
        reset_state();
        let mut p = make_peer("10.0.0.7", 7878, "available");
        p.cert_fingerprint = String::new();
        insert_peer_for_test(p);

        learn_fingerprint("10.0.0.7", 7878, "", None);

        assert_eq!(get_peer_fingerprint("10.0.0.7", 7878).as_deref(), Some(""));
    }

    #[test]
    fn test_learn_fingerprint_materializes_unknown_peer() {
        let _g = test_guard();
        reset_state();

        learn_fingerprint("10.0.0.99", 7878, "abc123", Some("Phone"));

        assert!(has_peer("10.0.0.99", 7878));
        assert_eq!(
            get_peer_fingerprint("10.0.0.99", 7878).as_deref(),
            Some("abc123")
        );
    }
}
