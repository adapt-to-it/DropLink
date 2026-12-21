use super::*;
use crate::network::snapshot::DetectionSignal;
use async_trait::async_trait;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
use std::net::Ipv4Addr;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
use tracing::debug;

pub struct ArpTableDetector;

#[async_trait]
impl Detector for ArpTableDetector {
    fn name(&self) -> &'static str { "arp_table" }

    #[cfg(any(target_os = "ios", target_os = "android"))]
    fn platform_supported(&self) -> bool { false }

    #[cfg(any(target_os = "ios", target_os = "android"))]
    async fn run(&self, _ctx: &DetectionContext) -> Option<DetectionSignal> { None }

    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    async fn run(&self, ctx: &DetectionContext) -> Option<DetectionSignal> {
        let local = ctx.local_ip;
        let gateway = ctx.gateway_ip;
        let peers = tokio::task::spawn_blocking(move || read_arp_peers(local, gateway))
            .await.unwrap_or_default();
        debug!("[arp_table] peers={}", peers.len());
        Some(DetectionSignal::ArpTablePeers { peer_count: peers.len() as u32 })
    }
}

#[cfg(windows)]
fn read_arp_peers(local: Ipv4Addr, gateway: Ipv4Addr) -> Vec<Ipv4Addr> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use tracing::warn;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    let output = match Command::new("arp").args(["-a"]).creation_flags(CREATE_NO_WINDOW).output() {
        Ok(o) => o,
        Err(e) => { warn!("[arp_table] arp -a failed: {}", e); return vec![]; }
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lo = local.octets();
    let mut peers = Vec::new();
    for line in stdout.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 2 { continue; }
        let ip = match parts[0].parse::<Ipv4Addr>() { Ok(ip) => ip, Err(_) => continue };
        let o = ip.octets();
        if o[0] != lo[0] || o[1] != lo[1] || o[2] != lo[2] { continue; }
        if ip == local || ip == gateway || o[3] == 0 || o[3] == 255 { continue; }
        let mac = parts[1].to_lowercase();
        if mac == "ff-ff-ff-ff-ff-ff" || mac.starts_with("01-") { continue; }
        peers.push(ip);
    }
    peers
}

#[cfg(target_os = "macos")]
fn read_arp_peers(local: Ipv4Addr, gateway: Ipv4Addr) -> Vec<Ipv4Addr> {
    // sysctl(NET_RT_FLAGS) dump of ARP entries
    use libc::{sysctl, AF_INET, CTL_NET, PF_ROUTE};
    use std::ffi::c_void;
    use std::ptr;

    const NET_RT_FLAGS: libc::c_int = 2;
    const RTF_LLINFO: libc::c_int = 0x400;

    let mut mib: [libc::c_int; 6] = [CTL_NET, PF_ROUTE, 0, AF_INET, NET_RT_FLAGS, RTF_LLINFO];
    let mut len: libc::size_t = 0;
    let r = unsafe { sysctl(mib.as_mut_ptr(), 6, ptr::null_mut(), &mut len, ptr::null_mut(), 0) };
    if r < 0 || len == 0 { return vec![]; }
    let mut buf = vec![0u8; len];
    let r = unsafe { sysctl(mib.as_mut_ptr(), 6, buf.as_mut_ptr() as *mut c_void, &mut len, ptr::null_mut(), 0) };
    if r < 0 { return vec![]; }
    buf.truncate(len);

    // Iterate rt_msghdr entries with sockaddr_inarp. We reuse gateway.rs parser layout:
    // each entry starts with a rtm_msglen u16 field at offset 0.
    let mut peers = Vec::new();
    let mut off = 0usize;
    while off + 4 <= buf.len() {
        let msglen = u16::from_ne_bytes([buf[off], buf[off+1]]) as usize;
        if msglen == 0 || off + msglen > buf.len() { break; }
        // The dst sockaddr_inarp sits at offset (size_of::<rt_msghdr2>()). Simpler: scan the
        // payload for an AF_INET sockaddr_in with family byte == AF_INET and valid IPv4 within /24.
        let entry = &buf[off..off + msglen];
        for w in entry.windows(8) {
            if w[1] as libc::c_int == AF_INET && w[0] >= 16 {
                let ip = Ipv4Addr::new(w[4], w[5], w[6], w[7]);
                let lo = local.octets();
                let oct = ip.octets();
                if oct[0] == lo[0] && oct[1] == lo[1] && oct[2] == lo[2]
                   && ip != local && ip != gateway && oct[3] != 0 && oct[3] != 255
                    && !peers.contains(&ip) { peers.push(ip); }
                break;
            }
        }
        off += msglen;
    }
    peers
}

#[cfg(target_os = "linux")]
fn read_arp_peers(local: Ipv4Addr, gateway: Ipv4Addr) -> Vec<Ipv4Addr> {
    let o = local.octets();
    let subnet: Vec<Ipv4Addr> = (1..255)
        .map(|host| Ipv4Addr::new(o[0], o[1], o[2], host))
        .filter(|ip| *ip != local && *ip != gateway)
        .collect();
    read_arp_pairs(local, &subnet).into_iter().map(|(ip, _)| ip).collect()
}

#[cfg(all(test, any(windows, target_os = "macos", target_os = "linux")))]
mod tests {
    use super::*;

    #[test]
    fn test_read_arp_peers_smoke() {
        // Smoke test — no assertion on count (depends on machine state), just must not panic.
        let _ = read_arp_peers(
            Ipv4Addr::new(192, 168, 1, 100),
            Ipv4Addr::new(192, 168, 1, 1),
        );
    }
}
