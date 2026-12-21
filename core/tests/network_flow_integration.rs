use droplink_core::network::hint::NetworkHint;
use droplink_core::network::orchestrator::NetworkOrchestrator;
use std::time::Duration;

// Real compute_snapshot runs detectors + internet check.
// Using connection_type="loopback" skips the internet probe so tests complete
// quickly: debounce(500ms) + sysctl(fast) + detectors(fast, no gateway match).

#[tokio::test]
async fn test_hint_to_snapshot_stores_last() {
    let orch = NetworkOrchestrator::start();
    let hint = NetworkHint {
        local_ip: Some("192.168.99.10".into()),
        interface_name: Some("en0".into()),
        connection_type: Some("loopback".into()),
        source: "test".into(),
        ..Default::default()
    };
    orch.on_hint(hint).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    let snap = orch.last_snapshot().expect("snapshot not stored");
    assert_eq!(snap.local_ip.unwrap().to_string(), "192.168.99.10");
}

#[tokio::test]
async fn test_multiple_hints_debounced_single_snapshot() {
    let orch = NetworkOrchestrator::start();
    for i in 0..5u8 {
        let hint = NetworkHint {
            local_ip: Some(format!("10.0.0.{}", 10 + i)),
            connection_type: Some("loopback".into()),
            source: "test".into(),
            ..Default::default()
        };
        orch.on_hint(hint).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(800)).await;
    let snap = orch.last_snapshot().unwrap();
    // Should have the LAST ip (10.0.0.14), not the first
    assert_eq!(snap.local_ip.unwrap().to_string(), "10.0.0.14");
}
