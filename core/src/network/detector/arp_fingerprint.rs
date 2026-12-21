use super::*;
use crate::network::snapshot::DetectionSignal;
use async_trait::async_trait;

pub struct ArpFingerprintDetector;

#[async_trait]
impl Detector for ArpFingerprintDetector {
    fn name(&self) -> &'static str { "arp_fingerprint" }

    #[cfg(any(target_os = "ios", target_os = "android"))]
    fn platform_supported(&self) -> bool { false }

    #[cfg(any(target_os = "ios", target_os = "android"))]
    async fn run(&self, _ctx: &DetectionContext) -> Option<DetectionSignal> { None }

    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    async fn run(&self, ctx: &DetectionContext) -> Option<DetectionSignal> {
        use tracing::info;

        // AP-08: probe ARP condiviso via DetectionContext (una sola esecuzione).
        let (_peers, macs) = ctx.arp_probe().await;
        if ctx.cancel.is_cancelled() { return None; }

        let total_replies = macs.len() as u32;
        let gw_str = ctx.gateway_mac.map(|m| super::format_mac(&m)).unwrap_or_default();
        let distinct = {
            let mut set = std::collections::HashSet::new();
            for m in macs { set.insert(*m); }
            set.len() as u32
        };
        info!("[arp_fp] replies={} distinct_macs={}", total_replies, distinct);
        Some(DetectionSignal::ArpProxyFingerprint {
            distinct_macs: distinct,
            total_replies,
            gateway_mac: gw_str,
        })
    }
}
