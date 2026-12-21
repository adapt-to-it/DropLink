//! Filtro deterministico dei `direct_addresses` pubblicati al relay/peer.
//!
//! Razionale (vedi log mobile dual-stack):
//! - iOS in dual-stack Wi-Fi+cellulare pubblica indirizzi misti (Wi-Fi pubblico,
//!   CGNAT cellulare `100.64/10`, CLAT `192.0.0.6`, IPv6 GUA Wi-Fi e cellulare,
//!   IPv4 LAN privata). Senza filtro il peer remoto tenta hole-punching su tutti,
//!   con timeout lunghi sui CGNAT/CLAT (che sembrano pubblici ma non sono mai
//!   raggiungibili dall'esterno del carrier). Risultato osservato: ~7 minuti
//!   prima che un path diretto si stabilisca, oppure fallback su DERP relay con
//!   throughput limitato (~1.5–2.5 MB/s).
//! - Le LAN private RFC1918 (`10/8`, `172.16/12`, `192.168/16`) sono diverse:
//!   se il peer remoto è su Internet pubblico, i tentativi falliscono in 1–2 RTT
//!   (costo trascurabile); se il peer è same-LAN, sono ESSENZIALI per stabilire
//!   una connessione che resti sulla rete locale a piena velocità anche dopo
//!   discovery via relay. Quindi RFC1918 le manteniamo.
//!
//! Politica:
//! - `is_useful_for_peer_handshake` → semantica "pubblicabile come direct_address":
//!   scarta classi mai-routable e CGNAT/CLAT, mantiene RFC1918 per same-LAN.
//! - `is_publicly_routable` → semantica "raggiungibile da Internet pubblico":
//!   più stringente, esclude anche RFC1918. Esposta per riuso futuro lato relay
//!   (`web-server/src/gateway.rs`) come defense-in-depth, non usata nel flusso
//!   pratico di pubblicazione.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// `peer` sta su una rete locale: ha un indirizzo non pubblico, oppure sta nella stessa
/// sottorete dell'indirizzo `local` su cui è arrivata la connessione (/24 IPv4, /64 IPv6).
/// I listener accettano solo questi client: la condivisione vale per chi è sulla stessa rete.
pub fn is_local_network(peer: IpAddr, local: Option<IpAddr>) -> bool {
    match (peer.to_canonical(), local.map(|l| l.to_canonical())) {
        (IpAddr::V4(p), l) => {
            !is_publicly_routable_v4(p) || matches!(l, Some(IpAddr::V4(l)) if p.octets()[..3] == l.octets()[..3])
        }
        (IpAddr::V6(p), l) => {
            !is_publicly_routable_v6(p) || matches!(l, Some(IpAddr::V6(l)) if p.segments()[..4] == l.segments()[..4])
        }
    }
}

/// `true` se l'indirizzo IPv4 è raggiungibile da Internet pubblico globale.
/// Esclude tutte le classi non-routable e RFC1918/CGNAT.
pub fn is_publicly_routable_v4(addr: Ipv4Addr) -> bool {
    if addr.is_loopback()
        || addr.is_link_local()
        || addr.is_multicast()
        || addr.is_broadcast()
        || addr.is_unspecified()
        || addr.is_documentation()
        || addr.is_private()
    {
        return false;
    }
    let o = addr.octets();
    // CGNAT 100.64.0.0/10 (RFC 6598)
    if o[0] == 100 && (o[1] & 0xC0) == 64 {
        return false;
    }
    // IETF Protocol Assignments 192.0.0.0/24 (RFC 6890, include CLAT 192.0.0.6)
    if o[0] == 192 && o[1] == 0 && o[2] == 0 {
        return false;
    }
    // Benchmark 198.18.0.0/15 (RFC 2544)
    if o[0] == 198 && (o[1] & 0xFE) == 18 {
        return false;
    }
    true
}

/// `true` se l'indirizzo IPv6 è raggiungibile da Internet pubblico globale.
/// Mantiene solo Global Unicast `2000::/3`.
pub fn is_publicly_routable_v6(addr: Ipv6Addr) -> bool {
    if addr.is_loopback() || addr.is_unspecified() || addr.is_multicast() {
        return false;
    }
    let s = addr.segments();
    // Link-local fe80::/10
    if (s[0] & 0xFFC0) == 0xFE80 {
        return false;
    }
    // Unique Local fc00::/7
    if (s[0] & 0xFE00) == 0xFC00 {
        return false;
    }
    // Documentation 2001:db8::/32
    if s[0] == 0x2001 && s[1] == 0x0DB8 {
        return false;
    }
    // IPv4-mapped ::ffff:0:0/96
    if s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0xFFFF {
        return false;
    }
    // Global Unicast 2000::/3
    (s[0] & 0xE000) == 0x2000
}

/// Wrapper SocketAddr di [`is_publicly_routable_v4`] / [`is_publicly_routable_v6`].
pub fn is_publicly_routable(addr: SocketAddr) -> bool {
    match addr {
        SocketAddr::V4(a) => is_publicly_routable_v4(*a.ip()),
        SocketAddr::V6(a) => is_publicly_routable_v6(*a.ip()),
    }
}

/// `true` se l'indirizzo IPv4 ha senso pubblicare come direct_address per peer
/// handshake. Mantiene RFC1918 (utile same-LAN), scarta classi mai-routable e
/// CGNAT/CLAT (che causano stallo lungo nel peer remoto).
pub fn is_useful_for_peer_handshake_v4(addr: Ipv4Addr) -> bool {
    if addr.is_loopback()
        || addr.is_link_local()
        || addr.is_multicast()
        || addr.is_broadcast()
        || addr.is_unspecified()
        || addr.is_documentation()
    {
        return false;
    }
    let o = addr.octets();
    // CGNAT 100.64.0.0/10 — sembra pubblico ma non lo è, causa timeout lunghi
    if o[0] == 100 && (o[1] & 0xC0) == 64 {
        return false;
    }
    // IETF Protocol Assignments 192.0.0.0/24 (include CLAT 192.0.0.6 di iOS)
    if o[0] == 192 && o[1] == 0 && o[2] == 0 {
        return false;
    }
    // Benchmark 198.18.0.0/15
    if o[0] == 198 && (o[1] & 0xFE) == 18 {
        return false;
    }
    // RFC1918 (10/8, 172.16/12, 192.168/16) → MANTENUTI per same-LAN
    true
}

/// `true` se l'indirizzo IPv6 ha senso pubblicare come direct_address.
/// Mantiene Global Unicast e ULA, scarta link-local e classi non-routable.
pub fn is_useful_for_peer_handshake_v6(addr: Ipv6Addr) -> bool {
    if addr.is_loopback() || addr.is_unspecified() || addr.is_multicast() {
        return false;
    }
    let s = addr.segments();
    // Link-local fe80::/10 — non instradabile fuori dal segmento
    if (s[0] & 0xFFC0) == 0xFE80 {
        return false;
    }
    // Documentation 2001:db8::/32
    if s[0] == 0x2001 && s[1] == 0x0DB8 {
        return false;
    }
    // IPv4-mapped ::ffff:0:0/96
    if s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0xFFFF {
        return false;
    }
    // ULA fc00::/7 → MANTENUTO per same-network IPv6 enterprise
    // GUA 2000::/3 → MANTENUTO
    true
}

/// Wrapper SocketAddr.
pub fn is_useful_for_peer_handshake(addr: SocketAddr) -> bool {
    match addr {
        SocketAddr::V4(a) => is_useful_for_peer_handshake_v4(*a.ip()),
        SocketAddr::V6(a) => is_useful_for_peer_handshake_v6(*a.ip()),
    }
}

/// Filtra la lista di indirizzi candidati alla pubblicazione al relay,
/// dedupando preservando l'ordine. Se il filtro produce lista vuota,
/// ritorna l'originale (fallback safe: meglio provare che bloccare).
pub fn filter_for_relay_publication(addrs: &[SocketAddr]) -> Vec<SocketAddr> {
    let mut seen = std::collections::HashSet::new();
    let virtual_ips = virtual_iface_ips();
    let filtered: Vec<SocketAddr> = addrs
        .iter()
        .copied()
        .filter(|a| is_useful_for_peer_handshake(*a) && !virtual_ips.contains(&a.ip()))
        .filter(|a| seen.insert(*a))
        .collect();

    if filtered.is_empty() {
        // Dedup anche del fallback per coerenza
        let mut seen_fb = std::collections::HashSet::new();
        return addrs
            .iter()
            .copied()
            .filter(|a| seen_fb.insert(*a))
            .collect();
    }
    filtered
}

/// IP delle interfacce virtuali di container e VM (Docker, libvirt, Hyper-V, VMware,
/// VirtualBox): sono RFC1918 ma raggiungibili solo da questo host, quindi un peer li
/// proverebbe a vuoto. Si riconoscono dal nome dell'interfaccia, non dall'indirizzo.
/// `vEthernet` di Hyper-V resta se è uno switch esterno (la scheda della LAN vera); quelle di
/// WSL e del Default Switch sono reti interne del PC.
#[cfg(feature = "local-network")]
fn virtual_iface_ips() -> Vec<IpAddr> {
    const NAMES: [&str; 10] =
        ["docker", "br-", "veth", "virbr", "vboxnet", "podman", "lxcbr", "cni", "virtualbox", "vmware"];
    local_ip_address::list_afinet_netifas()
        .unwrap_or_default()
        .into_iter()
        .filter(|(name, _)| {
            let name = name.to_lowercase();
            if name.starts_with("vethernet") {
                name.contains("wsl") || name.contains("default switch")
            } else {
                NAMES.iter().any(|n| name.starts_with(n))
            }
        })
        .map(|(_, ip)| ip)
        .collect()
}

#[cfg(not(feature = "local-network"))]
fn virtual_iface_ips() -> Vec<IpAddr> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};

    fn v4(s: &str) -> Ipv4Addr {
        s.parse().unwrap()
    }
    fn v6(s: &str) -> Ipv6Addr {
        s.parse().unwrap()
    }
    fn sa(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn handshake_v4_scarta_non_routable_e_cgnat_clat() {
        assert!(!is_useful_for_peer_handshake_v4(v4("127.0.0.1")));
        assert!(!is_useful_for_peer_handshake_v4(v4("169.254.1.1")));
        assert!(!is_useful_for_peer_handshake_v4(v4("224.0.0.1")));
        assert!(!is_useful_for_peer_handshake_v4(v4("0.0.0.0")));
        assert!(!is_useful_for_peer_handshake_v4(v4("255.255.255.255")));
        assert!(!is_useful_for_peer_handshake_v4(v4("203.0.113.5"))); // doc
        assert!(!is_useful_for_peer_handshake_v4(v4("198.51.100.1"))); // doc
        assert!(!is_useful_for_peer_handshake_v4(v4("192.0.2.1"))); // doc
        assert!(!is_useful_for_peer_handshake_v4(v4("198.18.0.1"))); // benchmark
        assert!(!is_useful_for_peer_handshake_v4(v4("100.69.102.194"))); // CGNAT
        assert!(!is_useful_for_peer_handshake_v4(v4("100.64.0.1"))); // CGNAT edge
        assert!(!is_useful_for_peer_handshake_v4(v4("100.127.255.255"))); // CGNAT edge
        assert!(!is_useful_for_peer_handshake_v4(v4("192.0.0.6"))); // CLAT
    }

    #[test]
    fn handshake_v4_tiene_pubblici_e_rfc1918() {
        // Pubblici globali
        assert!(is_useful_for_peer_handshake_v4(v4("8.8.4.4")));
        assert!(is_useful_for_peer_handshake_v4(v4("8.8.8.8")));
        assert!(is_useful_for_peer_handshake_v4(v4("1.1.1.1")));
        // RFC1918 mantenuti per same-LAN
        assert!(is_useful_for_peer_handshake_v4(v4("10.0.0.5")));
        assert!(is_useful_for_peer_handshake_v4(v4("172.20.1.1")));
        assert!(is_useful_for_peer_handshake_v4(v4("192.168.1.177")));
        // Edge: 100.63 NON è CGNAT (CGNAT inizia a 100.64)
        assert!(is_useful_for_peer_handshake_v4(v4("100.63.255.255")));
        // Edge: 100.128 NON è CGNAT
        assert!(is_useful_for_peer_handshake_v4(v4("100.128.0.1")));
    }

    #[test]
    fn handshake_v6_scarta_link_local_doc_loopback() {
        assert!(!is_useful_for_peer_handshake_v6(v6("::1")));
        assert!(!is_useful_for_peer_handshake_v6(v6("::")));
        assert!(!is_useful_for_peer_handshake_v6(v6("fe80::1")));
        assert!(!is_useful_for_peer_handshake_v6(v6("febf::1"))); // edge link-local
        assert!(!is_useful_for_peer_handshake_v6(v6("ff00::1"))); // multicast
        assert!(!is_useful_for_peer_handshake_v6(v6("2001:db8::1"))); // doc
        assert!(!is_useful_for_peer_handshake_v6(v6("::ffff:192.168.1.1"))); // v4-mapped
    }

    #[test]
    fn handshake_v6_tiene_gua_e_ula() {
        assert!(is_useful_for_peer_handshake_v6(v6("2001:b07:5d29::1"))); // GUA Fastweb
        assert!(is_useful_for_peer_handshake_v6(v6("2001:b04:a4:c11::1"))); // GUA
        assert!(is_useful_for_peer_handshake_v6(v6("2606:4700::1111"))); // GUA Cloudflare
        assert!(is_useful_for_peer_handshake_v6(v6("fc00::1"))); // ULA
        assert!(is_useful_for_peer_handshake_v6(v6("fdab::1"))); // ULA
    }

    #[test]
    fn publicly_routable_v4_piu_stringente_di_handshake() {
        // RFC1918 NON pubblicamente routable (differenza chiave da handshake)
        assert!(!is_publicly_routable_v4(v4("10.0.0.5")));
        assert!(!is_publicly_routable_v4(v4("192.168.1.1")));
        assert!(!is_publicly_routable_v4(v4("172.16.0.1")));
        // Ma pubblici sì
        assert!(is_publicly_routable_v4(v4("8.8.4.4")));
        assert!(is_publicly_routable_v4(v4("8.8.8.8")));
        // CGNAT/CLAT no
        assert!(!is_publicly_routable_v4(v4("100.69.102.194")));
        assert!(!is_publicly_routable_v4(v4("192.0.0.6")));
    }

    #[test]
    fn publicly_routable_v6_solo_gua() {
        assert!(is_publicly_routable_v6(v6("2001:b07:5d29::1")));
        assert!(is_publicly_routable_v6(v6("2606:4700::1111")));
        // ULA no (differenza da handshake)
        assert!(!is_publicly_routable_v6(v6("fc00::1")));
        assert!(!is_publicly_routable_v6(v6("fdab::1")));
        // Link-local no
        assert!(!is_publicly_routable_v6(v6("fe80::1")));
    }

    #[test]
    fn filter_for_relay_publication_log_reale_ios() {
        // Set esatto dal log iOS: 9 indirizzi → attesi 7 dopo filtro
        let input = vec![
            sa("8.8.4.4:57746"),
            sa("8.8.4.4:63740"),
            sa("100.69.102.194:63740"), // CGNAT, scartato
            sa("192.0.0.6:63740"),      // CLAT, scartato
            sa("192.168.1.177:63740"),  // RFC1918, mantenuto
            sa("[2001:b04:a4:c11:4ef:3c6:f293:5315]:56611"),
            sa("[2001:b04:a4:c11:7090:d87d:9ea5:a66e]:56611"),
            sa("[2001:b07:5d29:8b96:1412:ffba:e4a4:8133]:56611"),
            sa("[2001:b07:5d29:8b96:788b:9746:d2e:68e2]:56611"),
        ];
        let out = filter_for_relay_publication(&input);
        assert_eq!(out.len(), 7);
        assert!(!out.contains(&sa("100.69.102.194:63740")));
        assert!(!out.contains(&sa("192.0.0.6:63740")));
        assert!(out.contains(&sa("192.168.1.177:63740")));
        assert!(out.contains(&sa("8.8.4.4:57746")));
    }

    #[test]
    fn filter_dedupa_preservando_ordine() {
        let input = vec![
            sa("8.8.4.4:57746"),
            sa("192.168.1.1:8080"),
            sa("8.8.4.4:57746"), // duplicato esatto
            sa("8.8.8.8:53"),
        ];
        let out = filter_for_relay_publication(&input);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0], sa("8.8.4.4:57746"));
        assert_eq!(out[1], sa("192.168.1.1:8080"));
        assert_eq!(out[2], sa("8.8.8.8:53"));
    }

    #[test]
    fn filter_fallback_se_tutto_scartato() {
        // Solo indirizzi non-utili → ritorna originale (con dedup) come fallback
        let input = vec![
            sa("127.0.0.1:8080"),
            sa("169.254.1.1:8080"),
            sa("127.0.0.1:8080"), // dup
        ];
        let out = filter_for_relay_publication(&input);
        // Fallback ritorna la lista originale dedupata (2 elementi unici)
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn solo_reti_locali() {
        let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
        for peer in ["192.168.1.9", "10.0.0.2", "100.64.1.2", "127.0.0.1", "fd00::2", "fe80::1", "::ffff:192.168.1.9"] {
            assert!(is_local_network(ip(peer), None), "{peer}");
        }
        assert!(!is_local_network(ip("8.8.8.8"), Some(ip("192.168.1.5"))));
        assert!(!is_local_network(ip("2001:4860:4860::8888"), Some(ip("2a01:1:2:3::5"))));
        // Stessa sottorete dell'indirizzo locale: una LAN con indirizzi pubblici.
        assert!(is_local_network(ip("2a01:1:2:3::9"), Some(ip("2a01:1:2:3::5"))));
        assert!(is_local_network(ip("151.10.20.9"), Some(ip("151.10.20.5"))));
    }

    #[test]
    fn filter_lista_vuota_resta_vuota() {
        let out = filter_for_relay_publication(&[]);
        assert!(out.is_empty());
    }
}
