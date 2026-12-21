// snapshot.rs
use serde::{Deserialize, Serialize};
use std::net::{Ipv4Addr, Ipv6Addr};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionType {
    Wifi,
    Ethernet,
    Cellular,
    Loopback,
    Other,
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum InterfaceType {
    Wifi,
    WiredEthernet,
    Cellular,
    Loopback,
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum TriState { Yes, No, Unknown }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum APisolationStatus { Isolated, NotIsolated, Unknown }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Confidence { High, Medium, Low }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ChangeReason {
    InitialBoot,
    IpChanged,
    SsidChanged,
    BssidChanged,
    InterfaceUp,
    Manual,
    /// TT-03: ≥2 peer visti via mDNS ma irraggiungibili via ping HTTP.
    PeerUnreachable,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DetectionSignal {
    ArpProxyFingerprint { distinct_macs: u32, total_replies: u32, gateway_mac: String },
    DhcpPoolHint        { assigned_octet: u8, pool_size_estimate: Option<u32> },
    /// `arp_checked = false` quando `probe_arp_subnet` non è disponibile
    /// (iOS/Android): ipv4_peers==0 non è attendibile e la fusion rule 3
    /// non deve scattare (AP-01). `#[serde(default)]` per compat snapshot.
    Ipv6NdpAsymmetry    { ipv4_peers: u32, ipv6_peers: u32, #[serde(default)] arp_checked: bool },
    BeaconVendorIE      { vendor: String, isolation_flag: Option<bool>, raw_ie_hex: String },
    TcpProbeScan        { peers_found: u32, peers_probed: u32, elapsed_ms: u32 },
    ArpTablePeers       { peer_count: u32 },
    /// TT-03: peer visti via mDNS ma irraggiungibili via ping HTTP diretto.
    MdnsPeersUnreachable { peers: u32 },
    /// Vicini confermati da un ping HTTP diretto sulla rete corrente.
    MdnsPeersReachable { peers: u32 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct APisolationVerdict {
    pub status:     APisolationStatus,
    pub confidence: Confidence,
    pub signals:    Vec<DetectionSignal>,
    pub elapsed_ms: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkSnapshot {
    pub schema_version: u8,
    pub local_ip:         Option<Ipv4Addr>,
    pub local_ipv6:       Option<Ipv6Addr>,
    pub gateway_ip:       Option<Ipv4Addr>,
    pub gateway_ipv6:     Option<Ipv6Addr>,
    pub gateway_mac:      Option<String>,
    pub subnet_prefix:    Option<u8>,
    pub ssid:             Option<String>,
    pub bssid:            Option<String>,
    pub hostname:         String,
    pub service_name:     Option<String>,
    pub connection_type:  ConnectionType,
    pub interface_name:   Option<String>,
    pub interface_types:  Vec<InterfaceType>,
    pub internet_reachable: TriState,
    pub gateway_reachable:  TriState,
    pub ap_isolation:     APisolationVerdict,
    pub timestamp_ms:     u64,
    pub change_reason:    ChangeReason,
    pub requires_ui_reset: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum NetworkEvent {
    SnapshotChanged(Box<NetworkSnapshot>),
    SnapshotComputing { reason: ChangeReason },
    SnapshotError     { reason: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_serde_roundtrip_snapshot() {
        let snap = NetworkSnapshot {
            schema_version: 1,
            local_ip: Some("192.168.1.10".parse().unwrap()),
            local_ipv6: None,
            gateway_ip: Some("192.168.1.1".parse().unwrap()),
            gateway_ipv6: None,
            gateway_mac: Some("aa:bb:cc:dd:ee:ff".into()),
            subnet_prefix: Some(24),
            ssid: Some("TestNet".into()),
            bssid: None,
            hostname: "host".into(),
            service_name: None,
            connection_type: ConnectionType::Wifi,
            interface_name: Some("en0".into()),
            interface_types: vec![InterfaceType::Wifi],
            internet_reachable: TriState::Yes,
            gateway_reachable: TriState::Yes,
            ap_isolation: APisolationVerdict {
                status: APisolationStatus::NotIsolated,
                confidence: Confidence::High,
                signals: vec![DetectionSignal::ArpTablePeers { peer_count: 3 }],
                elapsed_ms: 42,
            },
            timestamp_ms: 1_700_000_000_000,
            change_reason: ChangeReason::InitialBoot,
            requires_ui_reset: false,
        };
        let json = serde_json::to_string(&snap).unwrap();
        let parsed: NetworkSnapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.local_ip, snap.local_ip);
        assert_eq!(parsed.ap_isolation.signals.len(), 1);
    }
}
