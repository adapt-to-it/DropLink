use std::sync::atomic::Ordering;

use axum::extract::State;
use axum::response::IntoResponse;
use metrics_exporter_prometheus::PrometheusBuilder;

use crate::config::ServerConfig;
use crate::state::AppState;

/// Shared bucket arrays for metrics with identical distributions.
const BYTES_SIZE_BUCKETS: &[f64] = &[
    1_024.0,
    10_240.0,
    102_400.0,
    1_048_576.0,
    10_485_760.0,
    104_857_600.0,
    1_073_741_824.0,
];

const CONNECTION_DURATION_BUCKETS: &[f64] = &[0.01, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0];

/// Build a PrometheusBuilder with all custom histogram buckets configured.
/// The caller is responsible for calling `.install_recorder()`.
pub fn prometheus_builder() -> PrometheusBuilder {
    PrometheusBuilder::new()
        // Auth duration
        .set_buckets_for_metric(
            metrics_exporter_prometheus::Matcher::Suffix("auth_duration_seconds".to_string()),
            &[0.001, 0.005, 0.01, 0.05, 0.1, 0.5, 1.0, 2.0, 5.0, 10.0],
        )
        .unwrap()
        // Download duration
        .set_buckets_for_metric(
            metrics_exporter_prometheus::Matcher::Suffix("download_duration_seconds".to_string()),
            &[0.1, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0, 120.0, 300.0, 600.0],
        )
        .unwrap()
        // Connection setup duration
        .set_buckets_for_metric(
            metrics_exporter_prometheus::Matcher::Suffix("connection_duration_seconds".to_string()),
            CONNECTION_DURATION_BUCKETS,
        )
        .unwrap()
        // FSM setup duration
        .set_buckets_for_metric(
            metrics_exporter_prometheus::Matcher::Suffix("fsm_setup_duration_seconds".to_string()),
            CONNECTION_DURATION_BUCKETS,
        )
        .unwrap()
        // File size (bytes)
        .set_buckets_for_metric(
            metrics_exporter_prometheus::Matcher::Suffix("file_size_bytes".to_string()),
            BYTES_SIZE_BUCKETS,
        )
        .unwrap()
        // Throughput (bytes/sec)
        .set_buckets_for_metric(
            metrics_exporter_prometheus::Matcher::Suffix("throughput_bytes_per_second".to_string()),
            &[
                10_240.0,
                102_400.0,
                524_288.0,
                1_048_576.0,
                5_242_880.0,
                10_485_760.0,
                52_428_800.0,
                104_857_600.0,
            ],
        )
        .unwrap()
        // Session age (seconds)
        .set_buckets_for_metric(
            metrics_exporter_prometheus::Matcher::Suffix("age_at_removal_seconds".to_string()),
            &[
                1.0, 10.0, 60.0, 300.0, 600.0, 1800.0, 3600.0, 7200.0, 14400.0, 86400.0,
            ],
        )
        .unwrap()
        // WS connection duration (seconds)
        .set_buckets_for_metric(
            metrics_exporter_prometheus::Matcher::Suffix("ws_connection_duration_seconds".to_string()),
            &[
                1.0, 10.0, 60.0, 300.0, 600.0, 1800.0, 3600.0, 7200.0, 28800.0, 86400.0,
            ],
        )
        .unwrap()
        // Files per share
        .set_buckets_for_metric(
            metrics_exporter_prometheus::Matcher::Suffix("files_count".to_string()),
            &[1.0, 2.0, 3.0, 5.0, 10.0, 20.0, 50.0, 100.0],
        )
        .unwrap()
        // Total size per share
        .set_buckets_for_metric(
            metrics_exporter_prometheus::Matcher::Suffix("total_size_bytes".to_string()),
            BYTES_SIZE_BUCKETS,
        )
        .unwrap()
        // Transport detection duration
        .set_buckets_for_metric(
            metrics_exporter_prometheus::Matcher::Suffix("transport_detection_duration_seconds".to_string()),
            &[0.001, 0.005, 0.01, 0.05, 0.1, 0.25, 0.5, 1.0],
        )
        .unwrap()
}

/// Set constant server info gauge — call once at startup after recorder is installed.
pub fn set_server_info(config: &ServerConfig) {
    metrics::gauge!(
        "droplink_server_info",
        "version" => env!("CARGO_PKG_VERSION"),
        "domain" => config.domain.clone(),
        "mode" => if config.dev_mode { "dev" } else { "production" },
    )
    .set(1.0);

    metrics::gauge!("droplink_relay_running").set(1.0);
}

/// Record a brute-force password attempt metric.
pub fn record_brute_force(share_id: &str) {
    // Find a safe char boundary at or before byte 4 to avoid panicking on multi-byte UTF-8.
    let end = (0..=share_id.len().min(4))
        .rev()
        .find(|&i| share_id.is_char_boundary(i))
        .unwrap_or(0);
    let prefix = &share_id[..end];
    metrics::counter!("droplink_password_brute_force_attempts", "share_id_prefix" => prefix.to_string()).increment(1);
}

/// Record a download failure and decrement active gauge (both Prometheus and read-side AtomicI64).
pub fn record_download_failure(
    download_start: std::time::Instant,
    transport: &'static str,
    result: &'static str,
    downloads_active: &std::sync::atomic::AtomicI64,
) {
    metrics::counter!("droplink_downloads_total", "transport" => transport, "result" => result).increment(1);
    metrics::gauge!("droplink_downloads_active").decrement(1.0);
    downloads_active.fetch_add(-1, std::sync::atomic::Ordering::Relaxed);
    metrics::histogram!("droplink_download_duration_seconds", "transport" => transport, "result" => result)
        .record(download_start.elapsed().as_secs_f64());
}

/// GET /metrics — Prometheus scrape endpoint.
/// Updates snapshot gauges then renders all metrics.
pub async fn metrics_handler(State(state): State<AppState>) -> impl IntoResponse {
    // Snapshot gauges
    let (mut active, mut protected, mut tokens) = (0, 0, 0);
    for share in state.shares().iter() {
        active += 1;
        protected += usize::from(share.has_password());
        tokens += share.token_count();
    }
    metrics::gauge!("droplink_sessions_active").set(active as f64);
    metrics::gauge!("droplink_sessions_password_protected_active").set(protected as f64);
    metrics::gauge!("droplink_auth_tokens_active").set(tokens as f64);
    metrics::gauge!("droplink_server_uptime_seconds").set(state.started_at.elapsed().as_secs_f64());

    // ws_connections_active is maintained via increment/decrement in signaling.rs — read from atomic
    let ws_active = state.active_ws_connections.load(Ordering::Relaxed) as f64;
    metrics::gauge!("droplink_ws_connections_active").set(ws_active);

    state.prom_handle.render()
}
