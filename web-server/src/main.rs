mod bootstrap;
mod client_ip;
mod config;
#[cfg(test)]
mod e2e;
mod gateway;
mod i18n;
mod internal;
mod metrics;
mod relay;
mod shares;
mod signaling;
mod state;
mod templates;
mod token;

use std::path::Path;
use std::time::Duration;

use axum::routing::{get, post};
use axum::Router;
use clap::Parser;
use iroh::dns::{DnsResolver, FallbackMode};
use iroh::endpoint::{presets, RelayMode};
use iroh::{Endpoint, RelayMap, SecretKey};
use iroh::{RelayConfig as ClientRelayConfig};
use iroh_relay::RelayQuicConfig;
use tower_http::compression::CompressionLayer;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

use crate::config::Cli;
use crate::state::AppState;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Logging
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();
    let config = config::ServerConfig::from(&cli);

    // Load HTML templates + shared CSS from disk (fail-fast at boot).
    templates::init(&cli.web_root)?;
    info!("Web templates loaded from {}", cli.web_root.display());

    // Load i18n bundles (one JSON per supported language).
    i18n::init(&cli.web_root)?;
    info!("i18n bundles loaded for {} languages", i18n::SUPPORTED_LANGS.len());

    info!("DropLink Relay Server v{}", env!("CARGO_PKG_VERSION"));
    info!("Mode: {}", if config.dev_mode { "DEV" } else { "PRODUCTION" });
    info!("HTTP: {}", config.http_addr);
    info!("Relay DERP port: {}", config.relay_port);
    info!("Domain: {}", config.domain);

    let gateway_secret = load_or_generate_gateway_key()?;

    // Start iroh-relay (DERP + opzionale QUIC address discovery)
    let relay_handle = relay::start_relay(relay::RelayParams {
        http_port: config.relay_port,
        dev_mode: config.dev_mode,
        accept_conn_limit: config.relay_accept_conn_limit,
        client_rx_bytes: config.relay_client_rx_bytes,
        quic_enabled: config.relay_quic_enabled,
        quic_port: config.relay_quic_port,
        tls_cert: config.tls_cert.clone().map(std::path::PathBuf::from),
        tls_key: config.tls_key.clone().map(std::path::PathBuf::from),
        gateway: gateway_secret.public(),
        blocked: config.blocked_file.clone(),
    })
    .await?;

    // Create gateway iroh endpoint (for downloading blobs from senders)
    let relay_url: iroh::RelayUrl = config.relay_url().parse()?;

    // Se QUIC è acceso, il RelayMap client-side include `quic: Some(...)` così il
    // gateway endpoint (che scarica blob dai sender) fa anche QUIC address discovery.
    let quic = config.relay_quic_enabled.then(|| RelayQuicConfig::new(config.relay_quic_port));
    let relay_map = RelayMap::from(ClientRelayConfig::new(relay_url, quic));
    // `Minimal`: niente servizi di n0 (il preset `N0` pubblica e risolve su dns.iroh.link).
    let gateway_endpoint = Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Custom(relay_map))
        // Solo i DNS di sistema: niente ripiego su Cloudflare e Google.
        .dns_resolver(DnsResolver::builder().with_system_defaults().with_fallback_mode(FallbackMode::Never).build())
        .secret_key(gateway_secret)
        .bind()
        .await?;
    info!(
        "Gateway iroh endpoint created, NodeID: {}",
        gateway_endpoint.addr().id
    );

    // App state (prom_handle set below after axum-prometheus init)
    // We need a placeholder — will be set after building the layer
    let prom_handle: metrics_exporter_prometheus::PrometheusHandle;

    // axum-prometheus layer for automatic HTTP metrics
    // Uses with_metrics_from_fn to share a single PrometheusBuilder (with custom buckets)
    let (prom_layer, prom_layer_handle) = axum_prometheus::PrometheusMetricLayerBuilder::new()
        .with_prefix("axum")
        // Le richieste senza route corrispondente (scansioni bot: /.env, /wp-admin, ...)
        // collassano in una sola label invece di creare una serie per ogni URI sondato.
        .with_endpoint_label_type(axum_prometheus::EndpointLabel::MatchedPathWithFallbackFn(
            |_| "unmatched".to_string(),
        ))
        .with_metrics_from_fn(|| {
            metrics::prometheus_builder()
                .install_recorder()
                .expect("failed to install Prometheus recorder")
        })
        .build_pair();

    prom_handle = prom_layer_handle;

    // Set constant server info gauges (once, at startup)
    metrics::set_server_info(&config);

    // App state
    let state = AppState::new(config.clone(), gateway_endpoint, prom_handle);

    let reaper_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(10));
        loop {
            interval.tick().await;
            reaper_state.purge();
        }
    });

    let app = router(state.clone(), &cli.web_root).layer(prom_layer);

    // Internal management listener (reload-cert). Mai esporre via NPM.
    {
        let internal_state = internal::InternalState {
            token: config.reload_cert_token.clone(),
            cert_resolver: relay_handle.cert_resolver.clone(),
        };
        let internal_app = internal::router(internal_state, state.clone());
        let internal_addr = config.internal_addr;
        tokio::spawn(async move {
            match tokio::net::TcpListener::bind(internal_addr).await {
                Ok(l) => {
                    info!("Internal management listener on {}", internal_addr);
                    if let Err(e) = axum::serve(l, internal_app).await {
                        warn!("internal listener errored: {e}");
                    }
                }
                Err(e) => warn!("failed to bind internal listener on {}: {e}", internal_addr),
            }
        });
    }

    info!("HTTP server listening on {}", config.http_addr);

    let listener = tokio::net::TcpListener::bind(config.http_addr).await?;
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await?;

    // Keep the relay alive until main returns.
    drop(relay_handle);
    Ok(())
}

/// Le rotte pubbliche. I limiti per IP stanno nei gestori.
fn router(state: AppState, web_root: &Path) -> Router {
    // Router con timeout request: route brevi e non-streaming.
    let timed_router = Router::new()
        .route("/", get(gateway::root_redirect))
        .route("/health", get(gateway::health))
        .route("/t/:code", get(gateway::share_landing))
        .route("/t/:code/auth", post(gateway::share_auth))
        .layer(axum::middleware::from_fn_with_state(
            Duration::from_secs(state.config.request_timeout_secs),
            |axum::extract::State(timeout): axum::extract::State<Duration>,
             req: axum::http::Request<axum::body::Body>,
             next: axum::middleware::Next| async move {
                match tokio::time::timeout(timeout, next.run(req)).await {
                    Ok(response) => response,
                    Err(_) => axum::http::Response::builder()
                        .status(axum::http::StatusCode::REQUEST_TIMEOUT)
                        .body(axum::body::Body::empty())
                        .unwrap(),
                }
            },
        ));

    // Router senza timeout: streaming (download) e WebSocket (long-lived).
    let streaming_router = Router::new()
        .route("/t/:code/f/:id", get(gateway::download_proxy))
        .route("/ws", get(signaling::ws_handler));

    // Static assets (fonts, future images) served from {WEB_ROOT}/static with 1y cache.
    let static_router = Router::new()
        .nest_service("/static", ServeDir::new(web_root.join("static")))
        .layer(SetResponseHeaderLayer::if_not_present(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("public, max-age=31536000, immutable"),
        ));

    // La compressione resta fuori dallo streaming: gzip sui download occupa le
    // 2 vCPU e toglie il Content-Length al browser.
    Router::new()
        .merge(timed_router)
        .merge(static_router)
        .layer(CompressionLayer::new())
        .merge(streaming_router)
        .layer(RequestBodyLimitLayer::new(16 * 1024))
        .with_state(state)
}

/// Load or generate a persistent SecretKey for the gateway endpoint.
/// Stored at $HOME/.droplink-relay/secret_key (32 bytes).
fn load_or_generate_gateway_key() -> anyhow::Result<SecretKey> {
    let key_path = crate::config::data_dir().join("secret_key");

    if key_path.exists() {
        let bytes = std::fs::read(&key_path)?;
        if bytes.len() == 32 {
            let mut arr = [0u8; 32];
            arr.copy_from_slice(&bytes);
            let key = SecretKey::from_bytes(&arr);
            info!("Loaded persistent gateway key from {}", key_path.display());
            return Ok(key);
        }
        warn!(
            "Gateway key file has wrong size ({}), regenerating",
            bytes.len()
        );
    }

    let key = SecretKey::generate();
    if let Some(parent) = key_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&key_path, key.to_bytes())?;
    info!(
        "Generated and saved new gateway key to {}",
        key_path.display()
    );
    Ok(key)
}
