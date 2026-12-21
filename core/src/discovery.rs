use mdns_sd::{IfKind, ServiceDaemon, ServiceEvent, ServiceInfo};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

use crate::state::browse_alive_flag;
use crate::types::{DeviceInfo, DeviceStatus, OsType};

const SERVICE_TYPE: &str = "_droplink._udp.local.";

/// Debounce per-burst per il reflex re-announce.
/// Coalesca tutti i `ReflexReannounce` arrivati in 1.5s in un singolo
/// `daemon.register(svc)`, evitando feedback loop e flood multicast.
const REFLEX_DEBOUNCE_MS: u64 = 1500;

pub struct Discovery {
    daemon: ServiceDaemon,
    /// Dispositivi trovati sulla rete (id -> DeviceInfo)
    devices: Arc<Mutex<HashMap<String, DeviceInfo>>>,
    /// UUID univoco per questa istanza (self-filtering)
    pub instance_id: String,
    instance_name: Option<String>,
    /// Fullname del servizio alias (per unregister)
    alias_fullname: Option<String>,
    /// Stored announce params for re-registration
    current_display_name: String,
    current_port: u16,
    current_status: String,
    /// Whether the last announce/register succeeded
    pub announce_healthy: bool,
}

static PROCESS_INSTANCE_ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();

impl Discovery {
    pub fn new() -> anyhow::Result<Self> {
        let daemon = ServiceDaemon::new()?;
        // Disabilita IPv6: su macOS con interfacce tunnel (VPN/utun) causa
        // "No buffer space available" — mDNS LAN funziona interamente su IPv4.
        let _ = daemon.disable_interface(IfKind::IPv6);
        Ok(Self {
            daemon,
            devices: Arc::new(Mutex::new(HashMap::new())),
            // Stesso id per tutta la vita del processo: il riavvio di mDNS dopo
            // ogni trasferimento non deve far apparire ai peer un dispositivo nuovo.
            instance_id: PROCESS_INSTANCE_ID.get_or_init(|| Uuid::new_v4().to_string()).clone(),
            instance_name: None,
            alias_fullname: None,
            current_display_name: String::new(),
            current_port: 0,
            current_status: "available".to_string(),
            announce_healthy: false,
        })
    }

    /// Crea una nuova Discovery riutilizzando un instance_id esistente.
    /// Evita istanze fantasma mDNS quando si ri-annuncia dopo un cambio porta/nome.
    pub fn with_instance_id(instance_id: String) -> anyhow::Result<Self> {
        let daemon = ServiceDaemon::new()?;
        let _ = daemon.disable_interface(IfKind::IPv6);
        Ok(Self {
            daemon,
            devices: Arc::new(Mutex::new(HashMap::new())),
            instance_id,
            instance_name: None,
            alias_fullname: None,
            current_display_name: String::new(),
            current_port: 0,
            current_status: "available".to_string(),
            announce_healthy: false,
        })
    }

    /// Ritorna i parametri correnti di announce per poter ricreare il daemon.
    pub fn announce_params(&self) -> (String, u16) {
        (self.current_display_name.clone(), self.current_port)
    }

    /// Annuncia questo nodo sulla rete locale.
    /// `display_name` è il nome leggibile (es. "Marco's PC"), viene pubblicato come proprietà.
    /// L'instance name mDNS usa un UUID univoco per evitare conflitti.
    /// Gli indirizzi li gestisce mdns-sd (`enable_addr_auto`): un IP letto
    /// all'avvio resta sbagliato se la rete arriva dopo o cambia, e mdns-sd
    /// non annuncia un servizio su un'interfaccia di un'altra sottorete.
    pub fn announce(&mut self, display_name: &str, port: u16) -> anyhow::Result<()> {
        self.current_display_name = display_name.to_string();
        self.current_port = port;
        self.current_status = "available".to_string();
        if !crate::state::is_discoverable() {
            // Non rilevabile: parametri salvati per quando torna visibile, nessun annuncio.
            self.announce_healthy = true;
            return Ok(());
        }

        let hostname = gethostname();
        // Include QUIC cert fingerprint and port in TXT record for TOFU
        let cert_fp = crate::state::get_quic_transport()
            .map(|t| t.fingerprint().to_string())
            .unwrap_or_default();
        let quic_port = (port + 1).to_string();
        let properties: Option<HashMap<String, String>> = Some(HashMap::from([
            ("version".to_string(), crate::build_version::BUILD_VERSION.to_string()),
            ("os".to_string(), current_os().to_string()),
            ("display_name".to_string(), display_name.to_string()),
            ("instance_id".to_string(), self.instance_id.clone()),
            ("status".to_string(), "available".to_string()),
            ("cert_fp".to_string(), cert_fp),
            ("quic_port".to_string(), quic_port),
        ]));

        let instance_name = format!("droplink-{}", &self.instance_id[..8]);

        let service = ServiceInfo::new(
            SERVICE_TYPE,
            &instance_name,
            &format!("{}.local.", hostname),
            (),
            port,
            properties,
        )?
        .enable_addr_auto();

        // Retry loop: max 3 attempts with backoff 500ms, 1s, 2s
        let backoffs = [500, 1000, 2000];
        let mut last_err = None;
        for (attempt, &delay_ms) in backoffs.iter().enumerate() {
            match self.daemon.register(service.clone()) {
                Ok(()) => {
                    self.announce_healthy = true;
                    self.instance_name = Some(instance_name.clone());
                    tracing::info!(
                        "[Discovery] Annunciato come '{}' (id={}) su porta {}",
                        display_name, instance_name, port
                    );
                    return Ok(());
                }
                Err(e) => {
                    tracing::warn!(
                        "[Discovery] Announce attempt {}/3 failed: {}",
                        attempt + 1, e
                    );
                    last_err = Some(e);
                    if attempt < backoffs.len() - 1 {
                        std::thread::sleep(Duration::from_millis(delay_ms));
                    }
                }
            }
        }

        self.announce_healthy = false;
        Err(last_err.unwrap().into())
    }

    /// Re-registers the mDNS service to include the QUIC cert fingerprint.
    /// Called after QUIC transport is initialized, since the initial announce
    /// may have happened before the fingerprint was available.
    pub fn re_announce_with_cert_fp(&mut self) -> anyhow::Result<()> {
        let Some(ref instance_name) = self.instance_name else {
            return Ok(()); // not announced yet
        };

        let cert_fp = crate::state::get_quic_transport()
            .map(|t| t.fingerprint().to_string())
            .unwrap_or_default();

        if cert_fp.is_empty() {
            // Non è ancora pronto: segnala l'errore così che il retry
            // loop in server.rs possa distinguere "tutto ok" da "riprovare".
            anyhow::bail!("cert_fp not ready");
        }

        let hostname = gethostname();
        let quic_port = (self.current_port + 1).to_string();
        let properties: Option<HashMap<String, String>> = Some(HashMap::from([
            ("version".to_string(), crate::build_version::BUILD_VERSION.to_string()),
            ("os".to_string(), current_os().to_string()),
            ("display_name".to_string(), self.current_display_name.clone()),
            ("instance_id".to_string(), self.instance_id.clone()),
            ("status".to_string(), self.current_status.clone()),
            ("cert_fp".to_string(), cert_fp.clone()),
            ("quic_port".to_string(), quic_port),
        ]));

        let service = ServiceInfo::new(
            SERVICE_TYPE,
            instance_name,
            &format!("{}.local.", hostname),
            (),
            self.current_port,
            properties,
        )?
        .enable_addr_auto();

        self.daemon.register(service)?;
        tracing::info!(
            "[Discovery] Re-announced con cert_fp={}...",
            &cert_fp[..8.min(cert_fp.len())]
        );
        Ok(())
    }

    /// Re-registers the mDNS service with updated status TXT record.
    pub fn update_status(&mut self, status: &str) -> anyhow::Result<()> {
        if self.instance_name.is_none() || status == self.current_status {
            return Ok(());
        }
        self.current_status = status.to_string();

        let hostname = gethostname();
        let instance_name = self.instance_name.as_ref().unwrap().clone();
        let cert_fp = crate::state::get_quic_transport()
            .map(|t| t.fingerprint().to_string())
            .unwrap_or_default();
        let quic_port = (self.current_port + 1).to_string();
        let properties: Option<HashMap<String, String>> = Some(HashMap::from([
            ("version".to_string(), crate::build_version::BUILD_VERSION.to_string()),
            ("os".to_string(), current_os().to_string()),
            ("display_name".to_string(), self.current_display_name.clone()),
            ("instance_id".to_string(), self.instance_id.clone()),
            ("status".to_string(), status.to_string()),
            ("cert_fp".to_string(), cert_fp),
            ("quic_port".to_string(), quic_port),
        ]));

        let service = ServiceInfo::new(
            SERVICE_TYPE,
            &instance_name,
            &format!("{}.local.", hostname),
            (),
            self.current_port,
            properties,
        )?
        .enable_addr_auto();

        self.daemon.register(service)?;
        tracing::info!("[Discovery] Status aggiornato a '{}'", status);
        Ok(())
    }

    /// Avvia il browsing per trovare altri nodi DropLink.
    pub fn browse(&self) -> anyhow::Result<mdns_sd::Receiver<ServiceEvent>> {
        let receiver = self.daemon.browse(SERVICE_TYPE)?;
        Ok(receiver)
    }

    /// UUID di questa istanza (per self-filtering nel browse loop)
    pub fn instance_id(&self) -> &str {
        &self.instance_id
    }

    /// Processa un evento di discovery e aggiorna la lista dispositivi
    pub fn process_event(&self, event: ServiceEvent) {
        match event {
            ServiceEvent::ServiceResolved(info) => {
                let status = parse_device_status(info.get_property_val_str("status"));
                let device = DeviceInfo {
                    id: info.get_fullname().to_string(),
                    name: info
                        .get_property_val_str("display_name")
                        .unwrap_or_else(|| info.get_hostname().trim_end_matches('.'))
                        .to_string(),
                    os: match info.get_property_val_str("os").unwrap_or("") {
                        "mac" => crate::types::OsType::Mac,
                        "windows" => crate::types::OsType::Windows,
                        "linux" => crate::types::OsType::Linux,
                        "ios" => crate::types::OsType::Ios,
                        "android" => crate::types::OsType::Android,
                        _ => crate::types::OsType::Mac,
                    },
                    ip: prefer_ipv4(&info),
                    port: info.get_port(),
                    version: info
                        .get_property_val_str("version")
                        .unwrap_or("unknown")
                        .to_string(),
                    status,
                    last_seen: Some(Instant::now()),
                };
                let mut map = self.devices.lock().unwrap();
                let changed = match map.get(&device.id) {
                    Some(existing) => existing.status != device.status || existing.ip != device.ip || existing.port != device.port,
                    None => true,
                };
                if changed {
                    tracing::info!("[Discovery] Trovato: {} @ {}:{} (status: {:?})", device.name, device.ip, device.port, device.status);
                }
                map.insert(device.id.clone(), device);
            }
            ServiceEvent::ServiceRemoved(_, fullname) => {
                tracing::info!("[Discovery] Rimosso: {}", fullname);
                self.devices.lock().unwrap().remove(&fullname);
            }
            _ => {}
        }
    }

    /// Handle condiviso alla mappa dispositivi (per browse loop esterno)
    pub fn devices_handle(&self) -> Arc<Mutex<HashMap<String, DeviceInfo>>> {
        self.devices.clone()
    }

    /// Nome istanza usato per l'annuncio (per unregister)
    pub fn instance_name(&self) -> Option<&str> {
        self.instance_name.as_deref()
    }

    /// Lista dispositivi attualmente visibili.
    /// La mappa `devices` è alimentata dal `browse_loop` su ServiceResolved e
    /// pulita su ServiceRemoved. Non c'è più sweep stale: l'autorità sui peer
    /// vivi è il PeerManager via PING (modello a 3 op).
    pub fn get_devices(&self) -> Vec<DeviceInfo> {
        self.devices.lock().unwrap().values().cloned().collect()
    }

    /// Smette di annunciarsi
    pub fn unannounce(&mut self) -> anyhow::Result<()> {
        if let Some(ref name) = self.instance_name {
            let fullname = format!("{}.{}", name, SERVICE_TYPE);
            self.daemon.unregister(&fullname)?;
            self.instance_name = None;
            tracing::info!("[Discovery] Annuncio rimosso");
        }
        Ok(())
    }

    /// Graceful shutdown: unannounce + unregister alias + shutdown daemon.
    /// Blocks until the daemon has sent goodbye packets and stopped.
    pub fn shutdown(mut self) {
        if let Err(e) = self.unannounce() {
            tracing::warn!("[Discovery] Unannounce failed during shutdown: {}", e);
        }
        if let Err(e) = self.unregister_alias() {
            tracing::warn!("[Discovery] Unregister alias failed during shutdown: {}", e);
        }

        match self.daemon.shutdown() {
            Ok(receiver) => {
                // Wait up to 2s for daemon to finish sending goodbye packets
                let _ = receiver.recv_timeout(std::time::Duration::from_secs(2));
                tracing::info!("[Discovery] Daemon shutdown completato");
            }
            Err(e) => {
                tracing::warn!("[Discovery] Daemon shutdown error: {}", e);
            }
        }
    }

    /// Registra un alias .local personalizzato (es. "droplink" -> droplink.local risolvibile)
    pub fn register_alias(&mut self, alias_name: &str, port: u16) -> anyhow::Result<()> {
        // Rimuovi alias precedente se presente
        let _ = self.unregister_alias();

        let hostname = format!("{}.local.", alias_name);
        // Includi instance_id nel TXT record per il self-filtering nel browse loop
        let properties: Option<HashMap<String, String>> = Some(HashMap::from([
            ("instance_id".to_string(), self.instance_id.clone()),
        ]));
        let service = ServiceInfo::new(
            SERVICE_TYPE,
            &format!("{}-alias", alias_name),
            &hostname,
            (),
            port,
            properties,
        )?
        .enable_addr_auto();
        self.daemon.register(service)?;
        self.alias_fullname = Some(format!("{}-alias.{}", alias_name, SERVICE_TYPE));
        tracing::info!("[Discovery] Alias registrato: {}", hostname);
        Ok(())
    }

    /// Rimuovi alias .local
    pub fn unregister_alias(&mut self) -> anyhow::Result<()> {
        if let Some(ref fullname) = self.alias_fullname {
            self.daemon.unregister(fullname)?;
            tracing::info!("[Discovery] Alias rimosso");
        }
        self.alias_fullname = None;
        Ok(())
    }
}

fn parse_device_status(s: Option<&str>) -> DeviceStatus {
    match s {
        Some("busy") => DeviceStatus::Busy,
        // Backward compat: old clients announcing sharing/receiving → Busy
        Some("sharing") | Some("receiving") => DeviceStatus::Busy,
        // Everything else (including "available", "idle", unknown) → Available
        _ => DeviceStatus::Available,
    }
}

/// Blocking browse loop — runs inside `tokio::task::spawn_blocking`.
/// Listens for mDNS service events and updates the shared device map.
/// Sets the global `browse_alive_flag` to true while running; clears it on exit.
pub fn browse_loop(
    receiver: mdns_sd::Receiver<ServiceEvent>,
    devices: Arc<Mutex<HashMap<String, DeviceInfo>>>,
    own_instance_id: String,
    cancel: Arc<AtomicBool>,
    state: Option<crate::state::SharedState>,
) {
    // Promuove il QoS di questo thread per evitare priority inversion.
    // mdns-sd spawna `std::thread::spawn` internamente che su macOS
    // nasce a QOS_CLASS_DEFAULT; quando altri thread User-Interactive
    // dello stesso runtime aspettano su mutex condivisi (browse_alive,
    // devices map) il kernel deve fare temporary priority boost e
    // introduce context switch overhead visibile nei benchmark HTTP
    // paralleli. Allineiamo al resto del runtime tokio.
    crate::state::ensure_qos_user_initiated();

    let alive = browse_alive_flag();
    alive.store(true, Ordering::SeqCst);
    // Tracks whether a reflex re-announce task is already scheduled. The task
    // sleeps REFLEX_DEBOUNCE_MS, then performs one mDNS write and clears the
    // flag — coalescing all ServiceResolved events arrived during the window
    // into a single multicast burst.
    let reflex_in_flight = Arc::new(AtomicBool::new(false));
    loop {
        if cancel.load(Ordering::SeqCst) {
            tracing::info!("[Discovery] Browse loop cancelled");
            break;
        }
        match receiver.recv_timeout(Duration::from_secs(1)) {
            Ok(event) => {
                match event {
                ServiceEvent::ServiceResolved(info) => {
                    let fullname = info.get_fullname().to_string();

                    // Self-filter: skip if the instance_id property matches ours.
                    // mdns-sd 0.11 risolve anche senza TXT: senza instance_id il
                    // self-filter non funziona e nome/os sarebbero di ripiego.
                    // Il ServiceResolved completo arriva con il TXT.
                    let remote_id = info.get_property_val_str("instance_id")
                        .or_else(|| info.get_property_val_str("iid"))
                        .unwrap_or("");
                    if remote_id.is_empty() || remote_id == own_instance_id {
                        continue;
                    }

                    let status = parse_device_status(info.get_property_val_str("status"));

                    let device = DeviceInfo {
                        id: fullname.clone(),
                        name: info
                            .get_property_val_str("display_name")
                            .unwrap_or_else(|| info.get_hostname().trim_end_matches('.'))
                            .to_string(),
                        os: match info.get_property_val_str("os").unwrap_or("") {
                            "mac" => OsType::Mac,
                            "windows" => OsType::Windows,
                            "linux" => OsType::Linux,
                            "ios" => OsType::Ios,
                            "android" => OsType::Android,
                            _ => OsType::Mac,
                        },
                        ip: prefer_ipv4(&info),
                        port: info.get_port(),
                        version: info
                            .get_property_val_str("version")
                            .unwrap_or("unknown")
                            .to_string(),
                        status,
                        last_seen: Some(Instant::now()),
                    };
                    // Alimenta il PeerManager (heartbeat decidera la vita/morte)
                    let cert_fp = info
                        .get_property_val_str("cert_fp")
                        .unwrap_or("")
                        .to_string();
                    let status_str = match device.status {
                        DeviceStatus::Busy => "busy".to_string(),
                        DeviceStatus::Available => "available".to_string(),
                    };
                    crate::peer_manager::on_discovered(
                        fullname.clone(),
                        device.ip.clone(),
                        device.port,
                        device.name.clone(),
                        match device.os {
                            OsType::Mac => "mac",
                            OsType::Windows => "windows",
                            OsType::Linux => "linux",
                            OsType::Ios => "ios",
                            OsType::Android => "android",
                        }
                        .to_string(),
                        device.version.clone(),
                        remote_id.to_string(),
                        cert_fp,
                        Some(status_str),
                    );

                    // Reflex re-announce per-burst: quando scopriamo un peer non
                    // ancora noto al PeerManager, ri-annunciamo il nostro servizio
                    // mDNS. Il NWBrowser del peer (iOS) riceve il multicast fresco
                    // e ci scopre senza attendere il suo query interval (~30s).
                    // Il debounce di REFLEX_DEBOUNCE_MS (1.5s) coalesca burst di
                    // ServiceResolved consecutivi in una singola scrittura mDNS,
                    // evitando feedback loop e flood multicast.
                    let is_new_peer = !crate::peer_manager::has_peer(&device.ip, device.port);

                    // Mantieni anche la mappa locale per backward compat (droplink_get_devices)
                    let mut map = devices.lock().unwrap();
                    map.insert(fullname, device);
                    drop(map);
                    if is_new_peer
                        && reflex_in_flight
                            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                            .is_ok()
                    {
                        if let Some(ref st) = state {
                            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                                let st2 = st.clone();
                                let flag = reflex_in_flight.clone();
                                handle.spawn(async move {
                                    tokio::time::sleep(
                                        Duration::from_millis(REFLEX_DEBOUNCE_MS),
                                    )
                                    .await;
                                    {
                                        let mut s = st2.write().await;
                                        if let Some(ref mut d) = s.discovery {
                                            match d.re_announce_with_cert_fp() {
                                                Ok(()) => tracing::info!(
                                                    "[Discovery] Reflex re-announce dopo nuovo peer (debounce {}ms)",
                                                    REFLEX_DEBOUNCE_MS
                                                ),
                                                Err(e) => tracing::debug!(
                                                    "[Discovery] Reflex re-announce fallito: {}",
                                                    e
                                                ),
                                            }
                                        }
                                    }
                                    flag.store(false, Ordering::SeqCst);
                                });
                            } else {
                                // Nessun runtime → riapri immediatamente la finestra.
                                reflex_in_flight.store(false, Ordering::SeqCst);
                            }
                        } else {
                            reflex_in_flight.store(false, Ordering::SeqCst);
                        }
                    }
                }
                ServiceEvent::ServiceRemoved(_, fullname) => {
                    // mDNS removal ignorata — il PeerManager heartbeat decide la vita/morte
                    tracing::debug!("[Discovery] Browse: mDNS removed {} (ignored, heartbeat decides)", fullname);
                }
                _ => {}
            }},
            Err(mdns_sd::RecvTimeoutError::Timeout) => {
                // Nessun lavoro periodico nel browse_loop. La vita/morte dei peer
                // è decisa dall'heartbeat (5s tick) del PeerManager; il refresh
                // dell'announce arriva via reflex (su nuovo peer) oppure via OP-A
                // force_rescan (network change da piattaforma).
                continue;
            }
            Err(mdns_sd::RecvTimeoutError::Disconnected) => {
                tracing::warn!("[Discovery] Browse receiver disconnected");
                break;
            }
        }
    }
    alive.store(false, Ordering::SeqCst);
    tracing::info!("[Discovery] Browse loop terminated");
}

/// Un peer può annunciare molti IPv4 (bridge, VPN, loopback: il simulatore iOS
/// ne annuncia 7-8). L'ordine dell'HashSet è casuale: sceglie l'IPv4 con il
/// prefisso più lungo in comune con il nostro IP locale, a parità il più alto.
/// Quando il peer cambia IP, il primo evento può contenere ancora quello vecchio:
/// se il peer pubblica l'IP attuale nel TXT (`ip`, iOS), vince quello.
pub fn prefer_ipv4(info: &mdns_sd::ResolvedService) -> String {
    if let Some(ip) = info.get_property_val_str("ip").filter(|ip| !ip.is_empty()) {
        return ip.to_string();
    }
    let local = match local_ip_address::local_ip() {
        Ok(std::net::IpAddr::V4(v)) => u32::from(v),
        _ => 0,
    };
    pick_ipv4(&info.get_addresses().iter().map(|a| a.to_ip_addr()).collect(), local)
}

fn pick_ipv4(addrs: &std::collections::HashSet<std::net::IpAddr>, local: u32) -> String {
    addrs
        .iter()
        .filter_map(|a| match a {
            std::net::IpAddr::V4(v) if !v.is_loopback() && !v.is_link_local() => Some(u32::from(*v)),
            _ => None,
        })
        .max_by_key(|v| ((v ^ local).leading_zeros(), *v))
        .map(|v| std::net::Ipv4Addr::from(v).to_string())
        .or_else(|| addrs.iter().next().map(|a| a.to_string()))
        .unwrap_or_default()
}

fn current_os() -> &'static str {
    if cfg!(target_os = "macos") {
        "mac"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "ios") {
        "ios"
    } else if cfg!(target_os = "android") {
        "android"
    } else {
        "linux"
    }
}

/// Returns the OS hostname, cleaned up for use as a display name.
/// Strips the `.local` suffix common on macOS.
pub fn gethostname_display() -> String {
    let raw = gethostname();
    raw.trim_end_matches(".local").to_string()
}

fn gethostname() -> String {
    #[cfg(target_os = "windows")]
    {
        std::env::var("COMPUTERNAME").unwrap_or_else(|_| "windows-pc".to_string())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let mut buf = [0u8; 256];
        let ret = unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
        if ret == 0 {
            let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            String::from_utf8_lossy(&buf[..len]).to_string()
        } else {
            "unknown".to_string()
        }
    }
}

/// Debounce su `force_rescan`: chiamate ravvicinate (boot rapido + network change
/// + wake from suspend) vengono coalesate in una sola scrittura mDNS.
static FORCE_RESCAN_LAST_AT: Mutex<Option<Instant>> = Mutex::new(None);
const FORCE_RESCAN_DEBOUNCE_MS: u64 = 500;

/// Forza un OP-A DISCOVER on-demand. Chiamato dalle piattaforme su:
/// - Network change confermato (NWPathMonitor / ConnectivityManager.NetworkCallback)
/// - Wake from suspend
///
/// Effetto: re-announce con cert_fp corrente (refresh del TXT mDNS).
/// Idempotente: chiamate entro `FORCE_RESCAN_DEBOUNCE_MS` vengono ignorate.
pub async fn force_rescan(state: crate::state::SharedState) -> anyhow::Result<()> {
    {
        let mut last = FORCE_RESCAN_LAST_AT.lock().unwrap();
        if let Some(t) = *last {
            if t.elapsed() < Duration::from_millis(FORCE_RESCAN_DEBOUNCE_MS) {
                tracing::debug!(
                    "[Discovery] force_rescan debounced ({}ms window)",
                    FORCE_RESCAN_DEBOUNCE_MS
                );
                return Ok(());
            }
        }
        *last = Some(Instant::now());
    }

    // Resetta il watchdog: equivalente all'aver appena ricevuto un evento mDNS
    // → impedisce a `spawn_monitored_browse` di attivare la procedura di
    // recreate-daemon mentre stiamo già spingendo un refresh.

    // Refresh announce (TXT record). Dopo un network change il vecchio annuncio
    // potrebbe avere un IP non più raggiungibile sull'interfaccia attiva — il
    // daemon mdns-sd intercetta i nuovi indirizzi via `disable_interface`/auto
    // re-binding, ma è la `register()` esplicita a convertire l'evento in un
    // multicast burst osservabile dai peer.
    let mut s = state.write().await;
    if let Some(ref mut d) = s.discovery {
        // mdns-sd ricontrolla le interfacce ogni 5 s: senza questo il
        // riannuncio dopo il ritorno della rete non esce da nessun socket (I1).
        // Solo IPv4: IPv6 resta disattivato come in `Discovery::new`.
        let _ = d.daemon.enable_interface(mdns_sd::IfKind::IPv4);
        d.re_announce_with_cert_fp()?;
        tracing::info!("[Discovery] force_rescan: re-announce inviato");
    } else {
        tracing::warn!("[Discovery] force_rescan: nessuna Discovery attiva, skip");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifica che `re_announce_with_cert_fp` restituisca un errore (non `Ok`)
    /// quando il QUIC transport globale non è inizializzato e il servizio è già
    /// stato annunciato.
    ///
    /// Questo test dipende dal fatto che `QUIC_TRANSPORT` (una `OnceLock` globale)
    /// non sia già stato settato da un altro test nello stesso processo. Se
    /// l'ambiente non soddisfa questa precondizione (es. un test parallelo ha
    /// inizializzato il transport), il test viene saltato con un log.
    #[test]
    fn test_re_announce_bails_when_cert_fp_missing() {
        // Precondizione: niente QUIC transport globale.
        if crate::state::get_quic_transport().is_some() {
            eprintln!(
                "[test_re_announce_bails_when_cert_fp_missing] skip: QUIC_TRANSPORT \
                 già inizializzato da un altro test in questo processo"
            );
            return;
        }

        let mut d = Discovery::new().expect("Discovery::new failed");
        // Simula uno stato "già annunciato" senza dover attivare mDNS sulla
        // rete (evita dipendenze da interfacce reali nei test).
        d.instance_name = Some("droplink-testinst".to_string());
        d.current_display_name = "Test".to_string();
        d.current_port = 17878;

        let res = d.re_announce_with_cert_fp();
        assert!(
            res.is_err(),
            "Atteso Err quando cert_fp non è ancora disponibile, ma è tornato Ok"
        );
    }

    #[test]
    fn pick_ipv4_prefers_local_subnet() {
        let addrs: std::collections::HashSet<std::net::IpAddr> = [
            "127.0.0.1", "192.168.97.0", "192.168.117.0", "192.168.139.3", "192.168.1.49", "fe80::1",
        ]
        .iter()
        .map(|s| s.parse().unwrap())
        .collect();
        let local = u32::from("192.168.1.20".parse::<std::net::Ipv4Addr>().unwrap());
        assert_eq!(super::pick_ipv4(&addrs, local), "192.168.1.49");
    }
}
