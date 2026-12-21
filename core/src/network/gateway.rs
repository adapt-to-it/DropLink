// core/src/network/gateway.rs
// Default gateway discovery via sysctl routing table (macOS) or route print (Windows).
// iOS returns None (sysctl not available in sandbox).

#[cfg(target_os = "macos")]
use std::ffi::c_void;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
use std::net::Ipv4Addr;
#[cfg(target_os = "macos")]
use std::ptr;
#[cfg(any(target_os = "macos", windows))]
use tracing::{debug, warn};

// ─── iOS / Android stub (sysctl/route non disponibili in sandbox) ──
#[cfg(any(target_os = "ios", target_os = "android"))]
pub fn get_default_gateway() -> Option<std::net::Ipv4Addr> { None }

// ─── sysctl routing table (macOS only, sandbox-safe) ─────────────

#[cfg(target_os = "macos")]
const CTL_NET: libc::c_int = 4;
#[cfg(target_os = "macos")]
const NET_RT_DUMP: libc::c_int = 1;
#[cfg(target_os = "macos")]
const RTF_GATEWAY: libc::c_int = 0x0002;
#[cfg(target_os = "macos")]
const RTAX_DST: usize = 0;
#[cfg(target_os = "macos")]
const RTAX_GATEWAY: usize = 1;
#[cfg(target_os = "macos")]
const RTAX_NETMASK: usize = 2;
#[cfg(target_os = "macos")]
const SA_ALIGN: usize = 4;

#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Copy, Clone)]
struct RtMetrics {
    rmx_locks: u32,
    rmx_mtu: u32,
    rmx_hopcount: u32,
    rmx_expire: i32,
    rmx_recvpipe: u32,
    rmx_sendpipe: u32,
    rmx_ssthresh: u32,
    rmx_rtt: u32,
    rmx_rttvar: u32,
    rmx_pksent: u32,
    rmx_state: u32,
    rmx_filler: [u32; 3],
}

#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Copy, Clone)]
struct RtMsghdr {
    rtm_msglen: u16,
    rtm_version: u8,
    rtm_type: u8,
    rtm_index: u16,
    rtm_flags: libc::c_int,
    rtm_addrs: libc::c_int,
    rtm_pid: libc::pid_t,
    rtm_seq: libc::c_int,
    rtm_errno: libc::c_int,
    rtm_use: libc::c_int,
    rtm_inits: u32,
    rtm_rmx: RtMetrics,
}

#[cfg(target_os = "macos")]
#[inline]
fn sa_roundup(len: usize) -> usize {
    if len == 0 { SA_ALIGN } else { (len + (SA_ALIGN - 1)) & !(SA_ALIGN - 1) }
}

/// Ottiene il gateway di default leggendo la routing table via sysctl.
/// Funziona nella sandbox (non serve subprocess).
#[cfg(target_os = "macos")]
pub fn get_default_gateway() -> Option<Ipv4Addr> {
    let mut mib: [libc::c_int; 6] = [CTL_NET, libc::PF_ROUTE, 0, libc::AF_INET, NET_RT_DUMP, 0];

    // Prima chiamata: dimensione buffer
    let mut len: libc::size_t = 0;
    let r = unsafe {
        libc::sysctl(mib.as_mut_ptr(), 6, ptr::null_mut(), &mut len, ptr::null_mut(), 0)
    };
    if r < 0 || len == 0 {
        warn!("[gw] sysctl size query failed: {}", std::io::Error::last_os_error());
        return None;
    }

    // Seconda chiamata: leggi routing table
    let mut buf = vec![0u8; len];
    let r = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(), 6,
            buf.as_mut_ptr() as *mut c_void, &mut len,
            ptr::null_mut(), 0,
        )
    };
    if r < 0 {
        // Retry su ENOMEM (buffer cresciuto tra le due chiamate)
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ENOMEM) {
            let mut len2: libc::size_t = 0;
            unsafe { libc::sysctl(mib.as_mut_ptr(), 6, ptr::null_mut(), &mut len2, ptr::null_mut(), 0); }
            buf.resize(len2, 0);
            let r2 = unsafe {
                libc::sysctl(mib.as_mut_ptr(), 6, buf.as_mut_ptr() as *mut c_void, &mut len2, ptr::null_mut(), 0)
            };
            if r2 < 0 {
                warn!("[gw] sysctl retry failed: {}", std::io::Error::last_os_error());
                return None;
            }
            len = len2;
        } else {
            warn!("[gw] sysctl read failed: {}", err);
            return None;
        }
    }
    buf.truncate(len);

    // Parse messaggi di routing
    let hdr_size = std::mem::size_of::<RtMsghdr>();
    let mut off = 0usize;

    while off + hdr_size <= buf.len() {
        let hdr = unsafe { &*(buf[off..].as_ptr() as *const RtMsghdr) };
        let msglen = hdr.rtm_msglen as usize;
        if msglen == 0 || off + msglen > buf.len() {
            break;
        }

        // Solo route con flag GATEWAY
        if (hdr.rtm_flags & RTF_GATEWAY) != 0 {
            let addr_block = &buf[off + hdr_size..off + msglen];
            if let Some(gw) = parse_rt_gateway(hdr, addr_block) {
                debug!("[gw] Gateway da sysctl: {}", gw);
                return Some(gw);
            }
        }

        off += msglen;
    }

    debug!("[gw] sysctl ok ma nessun default gateway trovato");
    None
}

/// Parsa i sockaddr da un messaggio di routing per estrarre il gateway IP.
/// Ritorna Some solo se la destinazione è 0.0.0.0 (default route).
#[cfg(target_os = "macos")]
fn parse_rt_gateway(hdr: &RtMsghdr, addr_block: &[u8]) -> Option<Ipv4Addr> {
    let sa_size = std::mem::size_of::<libc::sockaddr>();
    let mut off = 0usize;
    let mut addrs: [Option<*const libc::sockaddr>; 8] = [None; 8];

    for (idx, slot) in addrs.iter_mut().enumerate() {
        if (hdr.rtm_addrs & (1 << idx)) != 0 {
            if off + sa_size > addr_block.len() {
                return None;
            }
            let sa = unsafe { &*(addr_block[off..].as_ptr() as *const libc::sockaddr) };
            *slot = Some(sa as *const libc::sockaddr);
            let sa_len = sa.sa_len as usize;
            off += sa_roundup(if sa_len == 0 { 0 } else { sa_len });
            if off > addr_block.len() {
                return None;
            }
        }
    }

    // Verifica che la destinazione sia 0.0.0.0 (default route)
    let dst_ptr = addrs[RTAX_DST]?;
    let dst_sa = unsafe { &*dst_ptr };
    if dst_sa.sa_family as libc::c_int != libc::AF_INET {
        return None;
    }
    let dst_sin = unsafe { &*(dst_ptr as *const libc::sockaddr_in) };
    if dst_sin.sin_addr.s_addr != 0 {
        // Controlla la netmask — se mask è 0.0.0.0 o sa_len == 0 è la default route
        if let Some(mask_ptr) = addrs[RTAX_NETMASK] {
            let mask_sa = unsafe { &*mask_ptr };
            if mask_sa.sa_len != 0 {
                let mask_sin = unsafe { &*(mask_ptr as *const libc::sockaddr_in) };
                if mask_sin.sin_addr.s_addr != 0 {
                    return None; // Non è default route
                }
            }
        } else {
            return None;
        }
    }

    // Estrai gateway IP
    let gw_ptr = addrs[RTAX_GATEWAY]?;
    let gw_sa = unsafe { &*gw_ptr };
    if gw_sa.sa_family as libc::c_int != libc::AF_INET {
        return None;
    }
    let gw_sin = unsafe { &*(gw_ptr as *const libc::sockaddr_in) };
    let addr = u32::from_be(gw_sin.sin_addr.s_addr);
    Some(Ipv4Addr::from(addr))
}

// ─── Linux: default route da /proc/net/route ─────────────────────

#[cfg(target_os = "linux")]
pub fn get_default_gateway() -> Option<Ipv4Addr> {
    // Colonne: Iface Destination Gateway Flags RefCnt Use Metric ...
    // Gli indirizzi sono in esadecimale, nell'ordine dei byte in memoria.
    let table = std::fs::read_to_string("/proc/net/route").ok()?;
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            let gw = u32::from_str_radix(f.get(2)?, 16).ok()?;
            let metric = f.get(6)?.parse::<u32>().ok()?;
            (*f.get(1)? == "00000000" && gw != 0).then_some((metric, gw))
        })
        .min_by_key(|(metric, _)| *metric)
        .map(|(_, gw)| Ipv4Addr::from(gw.to_ne_bytes()))
}

// ─── Windows: get_default_gateway via route print ────────────────

#[cfg(windows)]
pub fn get_default_gateway() -> Option<Ipv4Addr> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NO_WINDOW: u32 = 0x08000000;

    // Nomi di interfacce virtuali da ignorare (VPN, WSL, Docker, Hyper-V)
    const VIRTUAL_IFACE_KEYWORDS: &[&str] = &[
        "vEthernet", "VMware", "WSL", "Hyper-V", "Docker",
    ];

    // Ottieni le interfacce da "route print" — la sezione "Interface List"
    // mappa indice → nome, così possiamo escludere le virtuali.
    let output = Command::new("cmd")
        .args(["/C", "route", "print", "0.0.0.0"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    let stdout = String::from_utf8_lossy(&output.stdout);

    // Parsa la Interface List per sapere quali interfacce sono virtuali.
    // Approccio: raccogli le route candidate, poi scegli la migliore per metrica.

    struct RouteCandidate {
        gateway: Ipv4Addr,
        interface_ip: Ipv4Addr,
        metric: u32,
    }

    let mut candidates: Vec<RouteCandidate> = Vec::new();

    // Cerchiamo anche interfacce virtuali dalla Interface List
    let mut in_iface_list = false;
    let mut virtual_iface_lines: Vec<String> = Vec::new();

    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("Interface List") {
            in_iface_list = true;
            continue;
        }
        if in_iface_list {
            if trimmed.is_empty() || trimmed.starts_with("=") {
                if !trimmed.starts_with("=") {
                    in_iface_list = false;
                }
                continue;
            }
            // Controlla se contiene keyword di interfaccia virtuale
            for kw in VIRTUAL_IFACE_KEYWORDS {
                if trimmed.contains(kw) {
                    virtual_iface_lines.push(trimmed.to_string());
                    break;
                }
            }
        }
    }

    // Parsa le route 0.0.0.0
    for line in stdout.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        // Format: "0.0.0.0  0.0.0.0  <gateway>  <interface>  <metric>"
        if parts.len() >= 5 && parts[0] == "0.0.0.0" && parts[1] == "0.0.0.0" {
            let gw = match parts[2].parse::<Ipv4Addr>() {
                Ok(ip) => ip,
                Err(_) => continue,
            };
            let iface_ip = match parts[3].parse::<Ipv4Addr>() {
                Ok(ip) => ip,
                Err(_) => continue,
            };
            let metric = parts[4].parse::<u32>().unwrap_or(9999);

            // Controlla se l'interfaccia è virtuale: cerca l'IP dell'interfaccia
            // tra le righe della Interface List che matchano keyword virtuali
            let is_virtual = virtual_iface_lines.iter().any(|vl| vl.contains(&iface_ip.to_string()));

            if is_virtual {
                debug!("[gw] Ignoro route via interfaccia virtuale: gw={} iface={}", gw, iface_ip);
                continue;
            }

            candidates.push(RouteCandidate { gateway: gw, interface_ip: iface_ip, metric });
        }
    }

    // Scegli la route con metrica più bassa
    candidates.sort_by_key(|c| c.metric);

    if let Some(best) = candidates.first() {
        debug!("[gw] Gateway da route print: {} (iface={}, metric={})", best.gateway, best.interface_ip, best.metric);
        return Some(best.gateway);
    }

    warn!("[gw] Nessun default gateway trovato via route print");
    None
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn test_get_default_gateway() {
        let gw = get_default_gateway();
        assert!(gw.is_some(), "get_default_gateway() should return a valid IP on a connected machine");
        let ip = gw.unwrap();
        assert!(!ip.is_unspecified());
    }
}
