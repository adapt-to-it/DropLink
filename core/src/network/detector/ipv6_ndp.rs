use super::*;
use crate::network::snapshot::DetectionSignal;
use async_trait::async_trait;

pub struct Ipv6NdpDetector;

#[async_trait]
impl Detector for Ipv6NdpDetector {
    fn name(&self) -> &'static str { "ipv6_ndp" }

    async fn run(&self, ctx: &DetectionContext) -> Option<DetectionSignal> {
        use tracing::info;

        // FASE 1 — ensure local IPv6
        let local_v6 = match ensure_local_ipv6(ctx.local_ipv6) {
            Some(v) => v,
            None => {
                info!("[ndp] no IPv6 link-local — detector skipped");
                return None;
            }
        };
        // AP-01: su iOS/Android probe_arp_subnet è stub → ipv4_peers==0 non è
        // un dato attendibile e la fusion rule 3 non deve considerarlo.
        let arp_checked = cfg!(not(any(target_os = "ios", target_os = "android")));

        // FASE 2 — count IPv4 peers via ARP probe condiviso (AP-08: una sola
        // esecuzione per run, riusata da arp_fingerprint).
        let ipv4_peers = ctx.arp_probe().await.0.len() as u32;

        if ctx.cancel.is_cancelled() {
            info!("[ndp] cancelled after fase 2");
            return Some(DetectionSignal::Ipv6NdpAsymmetry { ipv4_peers, ipv6_peers: 0, arp_checked });
        }

        // FASE 3 — probe + listen IPv6
        let cancel = ctx.cancel.clone();
        let deadline = ctx.deadline;
        let ipv6_peers = tokio::task::spawn_blocking(move || {
            probe_and_listen_ipv6(local_v6, &cancel, deadline)
        })
        .await
        .unwrap_or(0);

        info!("[ndp] signal: ipv4_peers={} ipv6_peers={} arp_checked={}", ipv4_peers, ipv6_peers, arp_checked);
        Some(DetectionSignal::Ipv6NdpAsymmetry { ipv4_peers, ipv6_peers, arp_checked })
    }
}

/// Indice dell'interfaccia che possiede `addr`, da /proc/net/if_inet6.
/// Linux lo richiede come scope id per spedire a un multicast link-local.
#[cfg(target_os = "linux")]
fn scope_id(addr: std::net::Ipv6Addr) -> u32 {
    let hex = format!("{:032x}", u128::from(addr));
    std::fs::read_to_string("/proc/net/if_inet6")
        .ok()
        .and_then(|table| {
            table.lines().find_map(|line| {
                let mut f = line.split_whitespace();
                (f.next()? == hex).then(|| u32::from_str_radix(f.next()?, 16).ok()).flatten()
            })
        })
        .unwrap_or(0)
}

#[cfg(not(target_os = "linux"))]
fn scope_id(_addr: std::net::Ipv6Addr) -> u32 { 0 }

/// FASE 3 isolata. Apre socket ICMPv6, manda RS a ff02::2 e Echo a ff02::1,
/// listen fino a deadline con dedup per source Ipv6Addr.
fn probe_and_listen_ipv6(
    local_v6: std::net::Ipv6Addr,
    cancel: &tokio_util::sync::CancellationToken,
    deadline: std::time::Instant,
) -> u32 {
    use socket2::{Domain, Protocol, Socket, Type};
    use std::collections::HashSet;
    use std::mem::MaybeUninit;
    use std::net::{Ipv6Addr, SocketAddr, SocketAddrV6};
    use std::time::{Duration, Instant};
    use tracing::{info, warn};

    let sock = match Socket::new(Domain::IPV6, Type::DGRAM, Some(Protocol::ICMPV6)) {
        Ok(s) => s,
        Err(e) => {
            warn!("[ndp] ICMPv6 socket: {}", e);
            return 0;
        }
    };
    if let Err(e) = sock.set_read_timeout(Some(Duration::from_millis(200))) {
        warn!("[ndp] set_read_timeout: {}", e);
    }

    let scope = scope_id(local_v6);

    // Send Router Solicitation → ff02::2
    // Su Linux il socket ICMPv6 non privilegiato accetta solo Echo Request: RS dà EINVAL.
    #[cfg(not(target_os = "linux"))]
    {
        let rs_target = SocketAddrV6::new(Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 2), 0, 0, scope);
        let rs_packet = [133u8, 0, 0, 0, 0, 0, 0, 0];
        if let Err(e) = sock.send_to(&rs_packet, &SocketAddr::V6(rs_target).into()) {
            warn!("[ndp] RS send failed: {}", e);
        }
    }

    // Send Echo Request → ff02::1
    let echo_target = SocketAddrV6::new(Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 1), 0, 0, scope);
    // type=128, code=0, checksum (kernel fills), id=0x1234, seq=0x0001
    let echo_packet = [128u8, 0, 0, 0, 0x12, 0x34, 0x00, 0x01];
    if let Err(e) = sock.send_to(&echo_packet, &SocketAddr::V6(echo_target).into()) {
        warn!("[ndp] Echo send failed: {}", e);
    }

    // Listen loop con dedup per source
    let mut seen: HashSet<Ipv6Addr> = HashSet::new();
    let mut buf = [MaybeUninit::<u8>::uninit(); 1500];

    loop {
        if cancel.is_cancelled() {
            info!("[ndp] cancelled by orchestrator");
            break;
        }
        if Instant::now() >= deadline {
            info!("[ndp] deadline reached, ipv6_peers={}", seen.len());
            break;
        }
        match sock.recv_from(&mut buf) {
            Ok((n, peer)) => {
                // SAFETY: recv_from ha garantito che i primi n byte sono init
                let init_slice: &[u8] = unsafe {
                    std::slice::from_raw_parts(buf.as_ptr() as *const u8, n.min(buf.len()))
                };
                let peer_std: SocketAddr = match peer.as_socket() {
                    Some(p) => p,
                    None => continue,
                };
                if let Some((_t, src)) = parse_icmpv6_source(init_slice, n, &peer_std) {
                    seen.insert(src);
                    if seen.len() >= 5 {
                        info!("[ndp] early-exit at 5 peers");
                        break;
                    }
                }
            }
            Err(e) => {
                match e.kind() {
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => {
                        continue;
                    }
                    _ => {
                        warn!("[ndp] recv error: {}", e);
                        break;
                    }
                }
            }
        }
    }

    seen.len() as u32
}

/// Restituisce un indirizzo IPv6 link-local (`fe80::/10`) utilizzabile per
/// aprire il socket ICMPv6. Se `hint` è `Some`, lo rispetta. Altrimenti
/// enumera le interfacce via `getifaddrs` e cerca il primo `fe80::` su
/// un'interfaccia up non-loopback.
///
/// Ritorna None se nessun IPv6 utilizzabile è disponibile.
#[cfg(unix)]
fn ensure_local_ipv6(hint: Option<std::net::Ipv6Addr>) -> Option<std::net::Ipv6Addr> {
    use libc::{getifaddrs, freeifaddrs, ifaddrs, IFF_UP, IFF_LOOPBACK, AF_INET6};
    use std::ffi::CStr;

    if let Some(v6) = hint {
        return Some(v6);
    }

    unsafe {
        let mut addrs: *mut ifaddrs = std::ptr::null_mut();
        if getifaddrs(&mut addrs) != 0 { return None; }
        let mut cur = addrs;
        let mut result: Option<std::net::Ipv6Addr> = None;
        while !cur.is_null() {
            let ifa = &*cur;
            let flags = ifa.ifa_flags as i32;
            let is_up = (flags & IFF_UP) != 0;
            let is_lo = (flags & IFF_LOOPBACK) != 0;
            if is_up && !is_lo && !ifa.ifa_addr.is_null() {
                let sa = &*(ifa.ifa_addr as *const libc::sockaddr);
                if sa.sa_family as i32 == AF_INET6 {
                    let sa6 = &*(ifa.ifa_addr as *const libc::sockaddr_in6);
                    let octets = sa6.sin6_addr.s6_addr;
                    let addr = std::net::Ipv6Addr::from(octets);
                    if (addr.segments()[0] & 0xffc0) == 0xfe80 {
                        if !ifa.ifa_name.is_null() {
                            let name = CStr::from_ptr(ifa.ifa_name)
                                .to_string_lossy().into_owned();
                            tracing::info!("[ndp] picked link-local {} on {}", addr, name);
                        }
                        result = Some(addr);
                        break;
                    }
                }
            }
            cur = ifa.ifa_next;
        }
        freeifaddrs(addrs);
        result
    }
}

#[cfg(windows)]
fn ensure_local_ipv6(hint: Option<std::net::Ipv6Addr>) -> Option<std::net::Ipv6Addr> {
    // Windows: se hint c'è lo rispettiamo; altrimenti None. L'equivalente
    // Win32 (GetAdaptersAddresses) è più verboso e non urgente: su Windows
    // l'hint da NotifyNetworkConnectivityHintChange è quasi sempre popolato.
    hint
}

/// ICMPv6 type byte → true se è una reply/advertisement che indica
/// presenza di un peer IPv6 distinto sulla link. Include:
/// - 129 Echo Reply
/// - 134 Router Advertisement
/// - 135 Neighbor Solicitation (spesso unsolicited da host vicini)
/// - 136 Neighbor Advertisement
///
/// NON include Echo Request (128) o Router Solicitation (133): quelle sono
/// le nostre sonde, non reply.
fn is_relevant_icmpv6_type(t: u8) -> bool {
    matches!(t, 129 | 134 | 135 | 136)
}

/// Estrae (type_byte, source_ipv6) da un pacchetto ICMPv6 ricevuto via
/// socket DGRAM. Per DGRAM, il kernel rimuove l'header IPv6 quindi il source
/// address arriva dal `peer` sockaddr di `recv_from`, non dal buffer.
///
/// Ritorna None se:
/// - `bytes_read < 8` (sotto la dimensione minima dell'header ICMPv6)
/// - Il type non è nella whitelist `is_relevant_icmpv6_type`
/// - Il peer non è un indirizzo IPv6 (safety guard)
fn parse_icmpv6_source(
    buf: &[u8],
    bytes_read: usize,
    peer: &std::net::SocketAddr,
) -> Option<(u8, std::net::Ipv6Addr)> {
    if bytes_read < 8 { return None; }
    if buf.is_empty() { return None; }
    let t = buf[0];
    if !is_relevant_icmpv6_type(t) { return None; }
    match peer {
        std::net::SocketAddr::V6(v6) => Some((t, *v6.ip())),
        std::net::SocketAddr::V4(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    use std::time::{Duration, Instant};
    use tokio_util::sync::CancellationToken;

    fn v6(s: &str) -> std::net::Ipv6Addr { s.parse().unwrap() }

    fn peer(addr: std::net::Ipv6Addr) -> std::net::SocketAddr {
        std::net::SocketAddr::V6(std::net::SocketAddrV6::new(addr, 0, 0, 0))
    }

    #[test]
    fn test_ensure_local_ipv6_respects_hint_link_local() {
        let got = ensure_local_ipv6(Some(v6("fe80::dead:beef")));
        assert_eq!(got, Some(v6("fe80::dead:beef")));
    }

    #[test]
    fn test_ensure_local_ipv6_respects_hint_non_link_local() {
        // Anche un IPv6 GUA passato come hint viene rispettato — il caller è
        // responsabile di dare un addr utilizzabile sulla link.
        let got = ensure_local_ipv6(Some(v6("2001:db8::1")));
        assert_eq!(got, Some(v6("2001:db8::1")));
    }

    #[cfg(unix)]
    #[test]
    fn test_ensure_local_ipv6_autodetect_smoke() {
        // Non panica. Sulla macchina di sviluppo (mac/linux) tipicamente
        // ritorna Some(fe80::...). Non asserzioniamo Some perché un CI
        // container potrebbe non avere IPv6 configurato.
        let _ = ensure_local_ipv6(None);
    }

    #[test]
    fn test_parse_icmpv6_source_ra() {
        let buf = [134u8, 0, 0, 0, 0, 0, 0, 0];
        let p = peer(v6("fe80::1"));
        let got = parse_icmpv6_source(&buf, buf.len(), &p);
        assert_eq!(got, Some((134, v6("fe80::1"))));
    }

    #[test]
    fn test_parse_icmpv6_source_na() {
        let buf = [136u8, 0, 0, 0, 0, 0, 0, 0];
        let p = peer(v6("fe80::abcd"));
        let got = parse_icmpv6_source(&buf, buf.len(), &p);
        assert_eq!(got, Some((136, v6("fe80::abcd"))));
    }

    #[test]
    fn test_parse_icmpv6_source_ns() {
        let buf = [135u8, 0, 0, 0, 0, 0, 0, 0];
        let p = peer(v6("fe80::2"));
        let got = parse_icmpv6_source(&buf, buf.len(), &p);
        assert_eq!(got, Some((135, v6("fe80::2"))));
    }

    #[test]
    fn test_parse_icmpv6_source_echo_reply() {
        let buf = [129u8, 0, 0, 0, 0, 0, 0, 0];
        let p = peer(v6("fe80::3"));
        let got = parse_icmpv6_source(&buf, buf.len(), &p);
        assert_eq!(got, Some((129, v6("fe80::3"))));
    }

    #[test]
    fn test_parse_icmpv6_source_ignores_echo_request() {
        let buf = [128u8, 0, 0, 0, 0, 0, 0, 0];
        let p = peer(v6("fe80::4"));
        assert_eq!(parse_icmpv6_source(&buf, buf.len(), &p), None);
    }

    #[test]
    fn test_parse_icmpv6_source_ignores_irrelevant_type() {
        let buf = [1u8, 0, 0, 0, 0, 0, 0, 0];
        let p = peer(v6("fe80::5"));
        assert_eq!(parse_icmpv6_source(&buf, buf.len(), &p), None);
    }

    #[test]
    fn test_parse_icmpv6_source_truncated_buffer() {
        let buf = [134u8, 0, 0];
        let p = peer(v6("fe80::6"));
        assert_eq!(parse_icmpv6_source(&buf, 3, &p), None);
    }

    #[test]
    fn test_parse_icmpv6_source_ipv4_peer_returns_none() {
        let buf = [134u8, 0, 0, 0, 0, 0, 0, 0];
        let p = std::net::SocketAddr::V4(std::net::SocketAddrV4::new(
            std::net::Ipv4Addr::new(127, 0, 0, 1), 0));
        assert_eq!(parse_icmpv6_source(&buf, buf.len(), &p), None);
    }

    #[test]
    fn test_is_relevant_icmpv6_type() {
        // Rilevanti: 129 Echo Reply, 134 RA, 135 NS, 136 NA
        assert!(is_relevant_icmpv6_type(129));
        assert!(is_relevant_icmpv6_type(134));
        assert!(is_relevant_icmpv6_type(135));
        assert!(is_relevant_icmpv6_type(136));

        // Non rilevanti: 128 Echo Request (non reply), 1 Dest Unreach, 133 RS,
        // 137 Redirect, 0 (invalid), 255 (invalid)
        assert!(!is_relevant_icmpv6_type(128));
        assert!(!is_relevant_icmpv6_type(1));
        assert!(!is_relevant_icmpv6_type(133));
        assert!(!is_relevant_icmpv6_type(137));
        assert!(!is_relevant_icmpv6_type(0));
        assert!(!is_relevant_icmpv6_type(255));
    }

    #[tokio::test]
    async fn test_run_smoke_no_panic() {
        // Smoke test: il detector non deve panicare su un context minimale.
        // Con autodetect di fe80::, su macchine dev tipicamente ritorna
        // Some(signal). In CI container senza IPv6 ritorna None. Entrambe
        // le possibilità sono accettabili — testiamo solo che non esploda.
        // Deadline molto corta (100ms) per non rallentare CI: il detector
        // rispetterà il deadline in fase 3 e uscirà velocemente.
        let cancel = CancellationToken::new();
        cancel.cancel(); // cancella immediatamente per short-circuit
        let ctx = DetectionContext {
            local_ip: Ipv4Addr::new(10, 0, 0, 1),
            local_ipv6: None,
            gateway_ip: Ipv4Addr::new(10, 0, 0, 1),
            gateway_mac: None,
            subnet_prefix: 24,
            internet_reachable: true,
            deadline: Instant::now() + Duration::from_millis(100),
            cancel,
            arp_probe: tokio::sync::OnceCell::new(),
        };
        let d = Ipv6NdpDetector;
        let _ = d.run(&ctx).await;
    }
}
