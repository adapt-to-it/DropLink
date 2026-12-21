// fusion.rs
use crate::network::snapshot::{
    APisolationStatus, APisolationVerdict, Confidence, DetectionSignal,
};

pub fn fuse(signals: Vec<DetectionSignal>, internet_reachable: bool, elapsed_ms: u32) -> APisolationVerdict {
    use DetectionSignal::*;

    // Un vicino che risponde al ping diretto prova che l'unicast LAN passa.
    if signals.iter().any(|s| matches!(s, MdnsPeersReachable { peers } if *peers > 0)) {
        return verdict(APisolationStatus::NotIsolated, Confidence::High, signals, elapsed_ms);
    }
    for s in &signals {
        if let BeaconVendorIE { isolation_flag: Some(true), .. } = s {
            return verdict(APisolationStatus::Isolated, Confidence::High, signals.clone(), elapsed_ms);
        }
    }
    for s in &signals {
        if let ArpProxyFingerprint { distinct_macs, total_replies, .. } = s {
            if *distinct_macs == 1 && *total_replies >= 3 {
                return verdict(APisolationStatus::Isolated, Confidence::High, signals.clone(), elapsed_ms);
            }
        }
    }
    for s in &signals {
        if let Ipv6NdpAsymmetry { ipv4_peers, ipv6_peers, arp_checked } = s {
            // AP-01: senza ARP probe reale (mobile) ipv4_peers==0 è strutturale,
            // non un'asimmetria — la rule non è applicabile.
            if *arp_checked && *ipv6_peers >= 2 && *ipv4_peers == 0 {
                return verdict(APisolationStatus::Isolated, Confidence::High, signals.clone(), elapsed_ms);
            }
        }
    }
    for s in &signals {
        if let ArpTablePeers { peer_count } = s {
            if *peer_count >= 2 {
                return verdict(APisolationStatus::NotIsolated, Confidence::High, signals.clone(), elapsed_ms);
            }
        }
    }
    for s in &signals {
        if let TcpProbeScan { peers_found, .. } = s {
            if *peers_found >= 1 {
                return verdict(APisolationStatus::NotIsolated, Confidence::Medium, signals.clone(), elapsed_ms);
            }
        }
    }
    if internet_reachable {
        // TT-03: ≥2 peer distinti visti via mDNS ma irraggiungibili via ping
        // HTTP — il multicast passa (AP relay) ma l'unicast è bloccato.
        for s in &signals {
            if let MdnsPeersUnreachable { peers } = s {
                if *peers >= 2 {
                    return verdict(APisolationStatus::Isolated, Confidence::Medium, signals.clone(), elapsed_ms);
                }
            }
        }
        for s in &signals {
            if let ArpProxyFingerprint { total_replies, .. } = s {
                if *total_replies == 0 {
                    return verdict(APisolationStatus::Isolated, Confidence::Medium, signals.clone(), elapsed_ms);
                }
            }
        }
        let has_big_pool = signals.iter().any(|s| matches!(s, DhcpPoolHint { assigned_octet, .. } if *assigned_octet > 30));
        let others_empty = !signals.iter().any(|s| matches!(s,
            ArpTablePeers { peer_count } if *peer_count > 0
        ) || matches!(s, TcpProbeScan { peers_found, .. } if *peers_found > 0));
        if has_big_pool && others_empty {
            return verdict(APisolationStatus::Isolated, Confidence::Medium, signals.clone(), elapsed_ms);
        }
        if others_empty {
            return verdict(APisolationStatus::Isolated, Confidence::Low, signals.clone(), elapsed_ms);
        }
    }
    if !internet_reachable {
        return verdict(APisolationStatus::Unknown, Confidence::Low, signals, elapsed_ms);
    }
    verdict(APisolationStatus::Unknown, Confidence::Low, signals, elapsed_ms)
}

fn verdict(status: APisolationStatus, confidence: Confidence, signals: Vec<DetectionSignal>, elapsed_ms: u32) -> APisolationVerdict {
    APisolationVerdict { status, confidence, signals, elapsed_ms }
}

#[cfg(test)]
mod tests {
    use super::*;
    use DetectionSignal::*;

    #[test]
    fn un_vicino_confermato_batte_il_pool_dhcp() {
        // BUG-39: i segnali dell'iPhone all'avvio, più i vicini già pingati.
        let mut sigs = vec![
            Ipv6NdpAsymmetry { ipv4_peers: 0, ipv6_peers: 1, arp_checked: false },
            DhcpPoolHint { assigned_octet: 171, pool_size_estimate: None },
            TcpProbeScan { peers_found: 0, peers_probed: 253, elapsed_ms: 3001 },
        ];
        assert_eq!(fuse(sigs.clone(), true, 100).status, APisolationStatus::Isolated);
        sigs.push(MdnsPeersReachable { peers: 1 });
        let v = fuse(sigs, true, 100);
        assert_eq!(v.status, APisolationStatus::NotIsolated);
        assert_eq!(v.confidence, Confidence::High);
    }

    #[test]
    fn test_rule1_beacon_isolated_high() {
        let sigs = vec![BeaconVendorIE { vendor: "Ubiquiti".into(), isolation_flag: Some(true), raw_ie_hex: "".into() }];
        let v = fuse(sigs, true, 100);
        assert_eq!(v.status, APisolationStatus::Isolated);
        assert_eq!(v.confidence, Confidence::High);
    }

    #[test]
    fn test_rule2_arp_fingerprint_same_mac_three_replies() {
        let sigs = vec![ArpProxyFingerprint { distinct_macs: 1, total_replies: 4, gateway_mac: "aa:bb".into() }];
        let v = fuse(sigs, true, 100);
        assert_eq!(v.status, APisolationStatus::Isolated);
        assert_eq!(v.confidence, Confidence::High);
    }

    #[test]
    fn test_rule3_ipv6_ndp_asymmetry() {
        let sigs = vec![Ipv6NdpAsymmetry { ipv4_peers: 0, ipv6_peers: 3, arp_checked: true }];
        let v = fuse(sigs, true, 100);
        assert_eq!(v.status, APisolationStatus::Isolated);
        assert_eq!(v.confidence, Confidence::High);
    }

    #[test]
    fn test_rule3_skipped_when_arp_not_checked() {
        // AP-01: su mobile probe_arp_subnet è stub → ipv4_peers==0 strutturale.
        // Con arp_checked=false la rule 3 NON deve produrre Isolated/High.
        let sigs = vec![Ipv6NdpAsymmetry { ipv4_peers: 0, ipv6_peers: 3, arp_checked: false }];
        let v = fuse(sigs, true, 100);
        assert_ne!(
            (v.status.clone(), v.confidence.clone()),
            (APisolationStatus::Isolated, Confidence::High)
        );
    }

    #[test]
    fn test_rule3_skips_when_symmetric() {
        // ipv4 e ipv6 entrambi presenti → non è asimmetria IPv4-only isolation.
        // Rule 3 non matcha, il fusion cade sulle regole successive.
        // Con solo questo signal, internet_reachable=true → rule 8 (Isolated/Low).
        let sigs = vec![Ipv6NdpAsymmetry { ipv4_peers: 3, ipv6_peers: 3, arp_checked: true }];
        let v = fuse(sigs, true, 100);
        assert_ne!(v.confidence, Confidence::High);
    }

    #[test]
    fn test_rule3_skips_when_ipv6_below_threshold() {
        // ipv6_peers=1 < 2 → rule 3 non matcha (richiede >=2).
        let sigs = vec![Ipv6NdpAsymmetry { ipv4_peers: 0, ipv6_peers: 1, arp_checked: true }];
        let v = fuse(sigs, true, 100);
        assert_ne!(v.confidence, Confidence::High);
    }

    #[test]
    fn test_rule4_arp_table_peers_not_isolated() {
        let sigs = vec![ArpTablePeers { peer_count: 5 }];
        let v = fuse(sigs, true, 100);
        assert_eq!(v.status, APisolationStatus::NotIsolated);
        assert_eq!(v.confidence, Confidence::High);
    }

    #[test]
    fn test_rule5_tcp_probe_medium_not_isolated() {
        let sigs = vec![TcpProbeScan { peers_found: 1, peers_probed: 252, elapsed_ms: 500 }];
        let v = fuse(sigs, true, 100);
        assert_eq!(v.status, APisolationStatus::NotIsolated);
        assert_eq!(v.confidence, Confidence::Medium);
    }

    #[test]
    fn test_rule6_arp_silent_plus_internet_medium_isolated() {
        let sigs = vec![ArpProxyFingerprint { distinct_macs: 0, total_replies: 0, gateway_mac: "".into() }];
        let v = fuse(sigs, true, 100);
        assert_eq!(v.status, APisolationStatus::Isolated);
        assert_eq!(v.confidence, Confidence::Medium);
    }

    #[test]
    fn test_rule7_big_pool_hint_isolated_medium() {
        let sigs = vec![DhcpPoolHint { assigned_octet: 87, pool_size_estimate: None }];
        let v = fuse(sigs, true, 100);
        assert_eq!(v.status, APisolationStatus::Isolated);
        assert_eq!(v.confidence, Confidence::Medium);
    }

    #[test]
    fn test_rule8_empty_internet_ok_low_isolated() {
        let v = fuse(vec![], true, 100);
        assert_eq!(v.status, APisolationStatus::Isolated);
        assert_eq!(v.confidence, Confidence::Low);
    }

    #[test]
    fn test_rule9_no_internet_unknown() {
        let v = fuse(vec![], false, 100);
        assert_eq!(v.status, APisolationStatus::Unknown);
    }

    #[test]
    fn test_mdns_unreachable_isolated_medium() {
        // TT-03: ≥2 peer mDNS irraggiungibili + internet → Isolated/Medium.
        let sigs = vec![MdnsPeersUnreachable { peers: 2 }];
        let v = fuse(sigs, true, 100);
        assert_eq!(v.status, APisolationStatus::Isolated);
        assert_eq!(v.confidence, Confidence::Medium);
    }

    #[test]
    fn test_mdns_unreachable_below_threshold_not_isolated_medium() {
        // 1 solo peer irraggiungibile (record stale, peer sospeso, firewall):
        // la rule non scatta — fallback rule 8 (Isolated/Low).
        let sigs = vec![MdnsPeersUnreachable { peers: 1 }];
        let v = fuse(sigs, true, 100);
        assert_eq!(v.confidence, Confidence::Low);
    }

    #[test]
    fn test_mdns_unreachable_loses_to_arp_table_peers() {
        // ARP table con ≥2 peer = unicast funzionante → NotIsolated/High vince
        // sul segnale ping-fail (probabile causa app-level).
        let sigs = vec![
            ArpTablePeers { peer_count: 3 },
            MdnsPeersUnreachable { peers: 2 },
        ];
        let v = fuse(sigs, true, 100);
        assert_eq!(v.status, APisolationStatus::NotIsolated);
        assert_eq!(v.confidence, Confidence::High);
    }

    #[test]
    fn test_mdns_unreachable_without_internet_unknown() {
        // Senza internet la rule TT-03 non scatta (gating come da design).
        let sigs = vec![MdnsPeersUnreachable { peers: 2 }];
        let v = fuse(sigs, false, 100);
        assert_eq!(v.status, APisolationStatus::Unknown);
    }
}
