use async_trait::async_trait;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::time::Instant;
use tokio_util::sync::CancellationToken;

pub use crate::network::snapshot::DetectionSignal;

pub struct DetectionContext {
    pub local_ip:    Ipv4Addr,
    pub local_ipv6:  Option<Ipv6Addr>,
    pub gateway_ip:  Ipv4Addr,
    pub gateway_mac: Option<[u8; 6]>,
    pub subnet_prefix: u8,
    pub internet_reachable: bool,
    pub deadline:    Instant,
    pub cancel:      CancellationToken,
    /// Risultato condiviso di `probe_arp_subnet` (AP-08): eseguito al massimo
    /// una volta per run e riusato da arp_fingerprint e ipv6_ndp.
    pub arp_probe:   tokio::sync::OnceCell<(Vec<Ipv4Addr>, Vec<[u8; 6]>)>,
}

impl DetectionContext {
    /// Esegue `probe_arp_subnet` una sola volta (anche con detector in
    /// parallelo: il secondo caller attende l'init del primo).
    pub async fn arp_probe(&self) -> &(Vec<Ipv4Addr>, Vec<[u8; 6]>) {
        self.arp_probe
            .get_or_init(|| async {
                let local = self.local_ip;
                let gw = self.gateway_ip;
                let cancel = self.cancel.clone();
                tokio::task::spawn_blocking(move || probe_arp_subnet(local, gw, &cancel))
                    .await
                    .unwrap_or_default()
            })
            .await
    }
}

#[async_trait]
pub trait Detector: Send + Sync {
    fn name(&self) -> &'static str;
    fn platform_supported(&self) -> bool { true }
    async fn run(&self, ctx: &DetectionContext) -> Option<DetectionSignal>;
}

pub mod fusion;
pub mod tcp_probe;
pub mod arp_table;
pub mod dhcp_hint;
pub mod arp_fingerprint;
pub mod ipv6_ndp;

// ─── Shared ARP helpers ─────────────────────────────────────────────────────
// Funzioni condivise tra arp_fingerprint e ipv6_ndp per leggere la ARP cache
// del kernel. Non disponibili su iOS (sandbox blocca arp(8) e i MIB sysctl
// ARP non sono esposti).

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub(super) fn format_mac(m: &[u8; 6]) -> String {
    format!("{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", m[0], m[1], m[2], m[3], m[4], m[5])
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub(super) fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let parts: Vec<&str> = s.split(':').collect();
    if parts.len() != 6 { return None; }
    let mut m = [0u8; 6];
    for (i, p) in parts.iter().enumerate() {
        m[i] = u8::from_str_radix(p, 16).ok()?;
    }
    Some(m)
}

#[cfg(windows)]
#[allow(dead_code)]
pub(super) fn read_arp_macs(_local: Ipv4Addr, targets: &[Ipv4Addr]) -> Vec<[u8; 6]> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    let output = match Command::new("arp").args(["-a"]).creation_flags(CREATE_NO_WINDOW).output() {
        Ok(o) => o,
        Err(_) => return vec![],
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut macs = Vec::new();
    for line in stdout.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 2 { continue; }
        let ip = match parts[0].parse::<Ipv4Addr>() { Ok(i) => i, Err(_) => continue };
        if !targets.contains(&ip) { continue; }
        let mac_str = parts[1].replace('-', ":");
        if let Some(m) = parse_mac(&mac_str) { macs.push(m); }
    }
    macs
}

#[cfg(target_os = "macos")]
#[allow(dead_code)]
pub(super) fn read_arp_macs(_local: Ipv4Addr, targets: &[Ipv4Addr]) -> Vec<[u8; 6]> {
    use std::process::Command;
    let output = match Command::new("arp").args(["-an"]).output() {
        Ok(o) => o,
        Err(_) => return vec![],
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut macs = Vec::new();
    for line in stdout.lines() {
        let Some(start) = line.find('(') else { continue };
        let Some(end) = line.find(')') else { continue };
        let ip_str = &line[start+1..end];
        let ip = match ip_str.parse::<Ipv4Addr>() { Ok(i) => i, Err(_) => continue };
        if !targets.contains(&ip) { continue; }
        let Some(at) = line.find(" at ") else { continue };
        let rest = &line[at+4..];
        let mac_str = rest.split_whitespace().next().unwrap_or("");
        if let Some(m) = parse_mac(mac_str) { macs.push(m); }
    }
    macs
}

#[cfg(windows)]
pub(super) fn read_arp_pairs(_local: Ipv4Addr, targets: &[Ipv4Addr]) -> Vec<(Ipv4Addr, [u8; 6])> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    let output = match Command::new("arp").args(["-a"]).creation_flags(CREATE_NO_WINDOW).output() {
        Ok(o) => o,
        Err(_) => return vec![],
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut out = Vec::new();
    for line in stdout.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 2 { continue; }
        let ip = match parts[0].parse::<Ipv4Addr>() { Ok(i) => i, Err(_) => continue };
        if !targets.contains(&ip) { continue; }
        let mac_str = parts[1].replace('-', ":");
        if let Some(m) = parse_mac(&mac_str) { out.push((ip, m)); }
    }
    out
}

#[cfg(target_os = "macos")]
pub(super) fn read_arp_pairs(_local: Ipv4Addr, targets: &[Ipv4Addr]) -> Vec<(Ipv4Addr, [u8; 6])> {
    use std::process::Command;
    let output = match Command::new("arp").args(["-an"]).output() {
        Ok(o) => o,
        Err(_) => return vec![],
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut out = Vec::new();
    for line in stdout.lines() {
        let Some(start) = line.find('(') else { continue };
        let Some(end) = line.find(')') else { continue };
        let ip_str = &line[start+1..end];
        let ip = match ip_str.parse::<Ipv4Addr>() { Ok(i) => i, Err(_) => continue };
        if !targets.contains(&ip) { continue; }
        let Some(at) = line.find(" at ") else { continue };
        let rest = &line[at+4..];
        let mac_str = rest.split_whitespace().next().unwrap_or("");
        if let Some(m) = parse_mac(mac_str) { out.push((ip, m)); }
    }
    out
}

#[cfg(target_os = "linux")]
pub(super) fn read_arp_pairs(_local: Ipv4Addr, targets: &[Ipv4Addr]) -> Vec<(Ipv4Addr, [u8; 6])> {
    // /proc/net/arp: "IP address  HW type  Flags  HW address  Mask  Device".
    // Flags 0x0 indica una voce incompleta, senza MAC.
    let Ok(table) = std::fs::read_to_string("/proc/net/arp") else { return vec![] };
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            let ip = f.first()?.parse::<Ipv4Addr>().ok()?;
            if !targets.contains(&ip) || *f.get(2)? == "0x0" { return None; }
            Some((ip, parse_mac(f.get(3)?)?))
        })
        .collect()
}

/// Esegue 8 TCP connect a IP pseudo-random in /24 per triggerare ARP resolution,
/// attende 200ms di settle, poi legge la ARP cache del kernel restituendo i MAC
/// dei peer che hanno risposto.
///
/// Ritorna una coppia:
/// - `peers_ipv4`: IP per cui è stata trovata una entry ARP valida (distinti)
/// - `macs`: MAC address di quelle entry (stesso ordinamento di peers_ipv4)
///
/// Entrambi vuoti su iOS (sandbox).
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub(super) fn probe_arp_subnet(
    local: Ipv4Addr,
    gateway: Ipv4Addr,
    cancel: &tokio_util::sync::CancellationToken,
) -> (Vec<Ipv4Addr>, Vec<[u8; 6]>) {
    use std::time::Duration;

    let o = local.octets();
    let mut targets: Vec<Ipv4Addr> = Vec::with_capacity(8);
    let seed = (o[3] as u32).wrapping_mul(2654435761);
    for i in 0..8u32 {
        let last = (((seed.wrapping_add(i.wrapping_mul(97))) % 253) as u8) + 1;
        let ip = Ipv4Addr::new(o[0], o[1], o[2], last);
        if ip == local || ip == gateway { continue; }
        if !targets.contains(&ip) { targets.push(ip); }
    }

    if cancel.is_cancelled() { return (vec![], vec![]); }

    let timeout = Duration::from_millis(100);
    let mut handles = Vec::with_capacity(targets.len());
    for ip in &targets {
        let ip = *ip;
        handles.push(std::thread::spawn(move || {
            let _ = std::net::TcpStream::connect_timeout(
                &std::net::SocketAddr::new(ip.into(), 9),
                timeout,
            );
        }));
    }
    for h in handles { let _ = h.join(); }

    if cancel.is_cancelled() { return (vec![], vec![]); }
    std::thread::sleep(Duration::from_millis(200));
    if cancel.is_cancelled() { return (vec![], vec![]); }

    let pairs = read_arp_pairs(local, &targets);
    let peers: Vec<Ipv4Addr> = pairs.iter().map(|(ip, _)| *ip).collect();
    let macs: Vec<[u8; 6]> = pairs.iter().map(|(_, m)| *m).collect();
    (peers, macs)
}

#[cfg(any(target_os = "ios", target_os = "android"))]
pub(super) fn probe_arp_subnet(
    _local: Ipv4Addr,
    _gateway: Ipv4Addr,
    _cancel: &tokio_util::sync::CancellationToken,
) -> (Vec<Ipv4Addr>, Vec<[u8; 6]>) {
    (vec![], vec![])
}

#[cfg(all(test, not(target_os = "ios")))]
mod shared_tests {
    use super::*;

    #[test]
    fn test_parse_mac() {
        assert_eq!(parse_mac("aa:bb:cc:dd:ee:ff"), Some([0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff]));
        assert_eq!(parse_mac("invalid"), None);
    }

    #[test]
    fn test_format_mac() {
        assert_eq!(format_mac(&[0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff]), "aa:bb:cc:dd:ee:ff");
    }

    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    #[test]
    fn test_probe_arp_subnet_smoke() {
        use std::net::Ipv4Addr;
        use tokio_util::sync::CancellationToken;
        // Non panica; ritorna Vec validi. Count dipende dalla macchina — nessun assert numerico.
        let cancel = CancellationToken::new();
        let (peers, macs) = probe_arp_subnet(
            Ipv4Addr::new(192, 168, 1, 100),
            Ipv4Addr::new(192, 168, 1, 1),
            &cancel,
        );
        assert_eq!(peers.len(), macs.len());
    }
}

pub async fn run_all(ctx: Arc<DetectionContext>) -> Vec<DetectionSignal> {
    let detectors: Vec<Box<dyn Detector>> = vec![
        Box::new(arp_fingerprint::ArpFingerprintDetector),
        Box::new(arp_table::ArpTableDetector),
        Box::new(ipv6_ndp::Ipv6NdpDetector),
        Box::new(dhcp_hint::DhcpHintDetector),
        Box::new(tcp_probe::TcpProbeDetector),
    ];

    // AP-08: detector in parallelo — il budget complessivo è ctx.deadline,
    // non la somma dei singoli run.
    let results = futures::future::join_all(
        detectors
            .iter()
            .filter(|d| d.platform_supported())
            .map(|d| d.run(&ctx)),
    )
    .await;
    results.into_iter().flatten().collect()
}
