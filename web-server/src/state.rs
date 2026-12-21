use std::net::IpAddr;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicI64, AtomicU64};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use dashmap::DashMap;
use governor::{DefaultKeyedRateLimiter, Quota, RateLimiter};
use iroh::Endpoint;
use metrics_exporter_prometheus::PrometheusHandle;
use tokio::sync::Semaphore;

use crate::config::ServerConfig;
use crate::shares::Shares;

/// Limiti per IP (§11). La chiave è quella di `client_ip::Client`.
pub struct Limiters {
    /// Aperture di `/ws`.
    pub ws: DefaultKeyedRateLimiter<IpAddr>,
    /// `resolve` senza password.
    pub resolve: DefaultKeyedRateLimiter<IpAddr>,
    /// `resolve` con password e `POST /t/<CODICE>/auth`, insieme.
    pub password: DefaultKeyedRateLimiter<IpAddr>,
    pub page: DefaultKeyedRateLimiter<IpAddr>,
    pub download: DefaultKeyedRateLimiter<IpAddr>,
}

impl Limiters {
    fn new() -> Self {
        let keyed = |period_ms, burst| {
            RateLimiter::keyed(
                Quota::with_period(Duration::from_millis(period_ms))
                    .expect("periodo non nullo")
                    .allow_burst(NonZeroU32::new(burst).expect("raffica non nulla")),
            )
        };
        Self {
            ws: keyed(1_000, 10),
            resolve: keyed(1_000, 10),
            password: keyed(12_000, 3),
            page: keyed(1_000, 10),
            download: keyed(500, 30),
        }
    }

    /// `governor` non elimina da solo le chiavi inattive.
    fn purge(&self) {
        for limiter in [&self.ws, &self.resolve, &self.password, &self.page, &self.download] {
            limiter.retain_recent();
        }
    }
}

/// Global application state shared across all handlers.
#[derive(Clone)]
pub struct AppState {
    pub config: ServerConfig,
    /// Host di questo relay, come entra nella firma di `hello` (§3).
    pub host: String,
    shares: Arc<Mutex<Shares>>,
    pub limiters: Arc<Limiters>,
    pub started_at: Instant,
    pub gateway_endpoint: Endpoint,
    /// Prometheus metrics handle for rendering /metrics endpoint.
    pub prom_handle: PrometheusHandle,
    /// Lightweight counters for /health (read-side cache).
    /// Canonical source of truth is Prometheus; these exist because the
    /// `metrics` crate API is write-only.
    pub total_sessions: Arc<AtomicU64>,
    pub active_ws_connections: Arc<AtomicU64>,
    pub total_downloads: Arc<AtomicU64>,
    /// Current in-progress downloads (gauge: incremented on start, decremented on end).
    pub downloads_active: Arc<AtomicI64>,
    /// Semaphore limiting concurrent downloads (capacity = config.max_concurrent_downloads).
    pub download_semaphore: Arc<Semaphore>,
    /// Connessioni WebSocket aperte per client (chiave di `client_ip::Client`).
    pub ws_per_client: Arc<DashMap<IpAddr, u32>>,
    /// Identificativo della prossima connessione `/ws`.
    pub next_conn: Arc<AtomicU64>,
}

impl AppState {
    pub fn new(
        config: ServerConfig,
        gateway_endpoint: Endpoint,
        prom_handle: PrometheusHandle,
    ) -> Self {
        Self {
            host: droplink_proto::relay_host(&config.share_base_url()).expect("--domain non valido"),
            shares: Arc::new(Mutex::new(Shares::new(config.max_sessions))),
            limiters: Arc::new(Limiters::new()),
            started_at: Instant::now(),
            gateway_endpoint,
            prom_handle,
            total_sessions: Arc::new(AtomicU64::new(0)),
            active_ws_connections: Arc::new(AtomicU64::new(0)),
            total_downloads: Arc::new(AtomicU64::new(0)),
            downloads_active: Arc::new(AtomicI64::new(0)),
            download_semaphore: Arc::new(Semaphore::new(config.max_concurrent_downloads)),
            ws_per_client: Arc::new(DashMap::new()),
            next_conn: Arc::new(AtomicU64::new(0)),
            config,
        }
    }

    pub fn shares(&self) -> MutexGuard<'_, Shares> {
        self.shares.lock().expect("lock degli share")
    }

    /// Elimina ciò che è scaduto. La chiama il ciclo periodico di `main`.
    pub fn purge(&self) {
        self.shares().purge();
        self.limiters.purge();
    }

    pub fn uptime_secs(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }
}

/// Stato di un relay in `--dev`, per i test.
#[cfg(test)]
pub async fn test_state(args: &[&str]) -> AppState {
    use clap::Parser;
    let cli = crate::config::Cli::parse_from(["droplink-relay", "--dev"].iter().chain(args));
    let gateway = Endpoint::bind(iroh::endpoint::presets::Minimal).await.expect("endpoint");
    let prom = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder().handle();
    AppState::new(ServerConfig::from(&cli), gateway, prom)
}
