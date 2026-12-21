// tcp_probe.rs
// AP-02: attivo anche su iOS/Android — il TCP connect in subnet è
// sandbox-safe (ECONNREFUSED = peer vivo). Failure mode sicuro: permesso
// Local Network negato → nessun ECONNREFUSED → peers_found=0, mai un
// falso NotIsolated.
use super::*;
use crate::network::snapshot::DetectionSignal;
use async_trait::async_trait;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};
use tracing::{debug, info};

pub struct TcpProbeDetector;

#[async_trait]
impl Detector for TcpProbeDetector {
    fn name(&self) -> &'static str { "tcp_probe" }

    async fn run(&self, ctx: &DetectionContext) -> Option<DetectionSignal> {
        let start = Instant::now();
        let timeout = if cfg!(windows) { Duration::from_millis(1000) } else { Duration::from_millis(500) };
        let ips = generate_probe_ips(ctx.local_ip, ctx.gateway_ip);
        let peers_probed = ips.len() as u32;
        let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(32));
        let (tx, mut rx) = tokio::sync::mpsc::channel::<bool>(1);

        for ip in ips {
            let tx = tx.clone();
            let sem = sem.clone();
            let cancel = ctx.cancel.clone();
            tokio::spawn(async move {
                if cancel.is_cancelled() { return; }
                let _permit = sem.acquire().await;
                let _ = tokio::task::spawn_blocking(move || {
                    if probe_peer(ip, timeout) {
                        debug!("[tcp_probe] peer alive: {}", ip);
                        let _ = tx.blocking_send(true);
                    }
                }).await;
            });
        }
        drop(tx);

        // AP-08: rispetta il budget complessivo della detection, non un
        // timeout proprio — il verdetto deve arrivare entro ctx.deadline.
        let budget = ctx.deadline.saturating_duration_since(Instant::now());
        let found = tokio::select! {
            res = tokio::time::timeout(budget, rx.recv()) => {
                matches!(res, Ok(Some(true)))
            }
            _ = ctx.cancel.cancelled() => false,
        };

        let elapsed_ms = start.elapsed().as_millis() as u32;
        info!("[tcp_probe] peers_found={}, probed={}, elapsed_ms={}",
              if found { 1 } else { 0 }, peers_probed, elapsed_ms);
        Some(DetectionSignal::TcpProbeScan {
            peers_found: if found { 1 } else { 0 },
            peers_probed,
            elapsed_ms,
        })
    }
}

fn probe_host_port(ip: Ipv4Addr, port: u16, timeout: Duration) -> bool {
    let addr = SocketAddr::new(ip.into(), port);
    match TcpStream::connect_timeout(&addr, timeout) {
        Ok(_) => true,
        Err(e) => {
            if let Some(errno) = e.raw_os_error() {
                #[cfg(unix)]   { errno == libc::ECONNREFUSED }
                #[cfg(windows)] { errno == 10061 }
            } else { false }
        }
    }
}

fn probe_peer(ip: Ipv4Addr, timeout: Duration) -> bool {
    #[cfg(windows)]  { probe_host_port(ip, 7878, timeout) }
    #[cfg(not(windows))] { probe_host_port(ip, 1, timeout) }
}

fn generate_probe_ips(local: Ipv4Addr, gateway: Ipv4Addr) -> Vec<Ipv4Addr> {
    let o = local.octets();
    (1..255u8)
        .map(|last| Ipv4Addr::new(o[0], o[1], o[2], last))
        .filter(|ip| *ip != local && *ip != gateway)
        .collect()
}

#[cfg(all(test, not(target_os = "ios")))]
mod tests {
    use super::*;
    use tokio_util::sync::CancellationToken;

    #[test]
    fn test_generate_probe_ips_excludes_self_and_gateway() {
        let ips = generate_probe_ips(
            Ipv4Addr::new(192, 168, 1, 100),
            Ipv4Addr::new(192, 168, 1, 1),
        );
        assert_eq!(ips.len(), 252);
        assert!(!ips.contains(&Ipv4Addr::new(192, 168, 1, 100)));
        assert!(!ips.contains(&Ipv4Addr::new(192, 168, 1, 1)));
    }

    #[tokio::test]
    async fn test_run_respects_expired_deadline() {
        // AP-08: con deadline già scaduta il run deve terminare subito
        // (budget=0) invece di attendere il vecchio timeout fisso di 3s.
        let ctx = DetectionContext {
            local_ip: Ipv4Addr::new(192, 168, 77, 100),
            local_ipv6: None,
            gateway_ip: Ipv4Addr::new(192, 168, 77, 1),
            gateway_mac: None,
            subnet_prefix: 24,
            internet_reachable: true,
            deadline: Instant::now(),
            cancel: CancellationToken::new(),
            arp_probe: tokio::sync::OnceCell::new(),
        };
        let start = Instant::now();
        let sig = TcpProbeDetector.run(&ctx).await;
        assert!(start.elapsed() < Duration::from_secs(1), "run must return within the deadline budget");
        assert!(matches!(sig, Some(DetectionSignal::TcpProbeScan { .. })));
    }
}
