use super::*;
use crate::network::snapshot::DetectionSignal;
use async_trait::async_trait;

pub struct DhcpHintDetector;

#[async_trait]
impl Detector for DhcpHintDetector {
    fn name(&self) -> &'static str { "dhcp_hint" }

    async fn run(&self, ctx: &DetectionContext) -> Option<DetectionSignal> {
        let octet = ctx.local_ip.octets()[3];
        Some(DetectionSignal::DhcpPoolHint {
            assigned_octet: octet,
            pool_size_estimate: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    use std::time::Instant;
    use tokio_util::sync::CancellationToken;

    #[tokio::test]
    async fn test_dhcp_hint_reports_octet() {
        let ctx = DetectionContext {
            local_ip: Ipv4Addr::new(192, 168, 1, 47),
            local_ipv6: None,
            gateway_ip: Ipv4Addr::new(192, 168, 1, 1),
            gateway_mac: None,
            subnet_prefix: 24,
            internet_reachable: true,
            deadline: Instant::now() + std::time::Duration::from_secs(3),
            cancel: CancellationToken::new(),
            arp_probe: tokio::sync::OnceCell::new(),
        };
        let d = DhcpHintDetector;
        match d.run(&ctx).await {
            Some(DetectionSignal::DhcpPoolHint { assigned_octet, .. }) => {
                assert_eq!(assigned_octet, 47);
            }
            _ => panic!("wrong signal"),
        }
    }
}
