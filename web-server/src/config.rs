use std::net::SocketAddr;
use std::path::PathBuf;

use clap::Parser;
use serde::{Deserialize, Serialize};

/// CLI arguments for DropLink relay server.
#[derive(Parser, Debug)]
#[command(name = "droplink-relay", about = "DropLink relay & signaling server")]
pub struct Cli {
    /// Run in dev mode (HTTP only, localhost)
    #[arg(long)]
    pub dev: bool,

    /// HTTP bind address
    #[arg(long, default_value = "0.0.0.0:8080")]
    pub http_addr: SocketAddr,

    /// iroh-relay DERP port
    #[arg(long, default_value_t = 3340)]
    pub relay_port: u16,

    /// Public domain for share links (e.g. share.droplnk.app)
    #[arg(long, default_value = "localhost")]
    pub domain: String,

    /// TLS cert file path (PEM)
    #[arg(long)]
    pub tls_cert: Option<String>,

    /// TLS key file path (PEM)
    #[arg(long)]
    pub tls_key: Option<String>,

    /// Max concurrent in-flight downloads (default: 32)
    #[arg(long, env = "MAX_CONCURRENT_DOWNLOADS", default_value_t = 32)]
    pub max_concurrent_downloads: usize,

    /// Max concurrent WebSocket signaling connections (default: 100)
    #[arg(long, env = "MAX_WS_CONNECTIONS", default_value_t = 100)]
    pub max_ws_connections: u64,

    /// Max total active sessions across all connections (default: 1000)
    #[arg(long, env = "MAX_SESSIONS", default_value_t = 1000)]
    pub max_sessions: usize,

    /// HTTP request timeout in seconds for non-streaming routes (default: 30)
    #[arg(long, env = "REQUEST_TIMEOUT_SECS", default_value_t = 30)]
    pub request_timeout_secs: u64,

    /// iroh-relay: max new connections per second (default: 50)
    #[arg(long, env = "RELAY_ACCEPT_CONN_LIMIT", default_value_t = 50)]
    pub relay_accept_conn_limit: u64,

    /// iroh-relay: per-client receive bandwidth in bytes/sec (default: 5242880 = 5 MB/s)
    #[arg(long, env = "RELAY_CLIENT_RX_BYTES", default_value_t = 5242880)]
    pub relay_client_rx_bytes: u64,

    /// Abilita il listener QUIC (address discovery) del relay.
    /// Richiede --tls-cert e --tls-key (PEM).
    #[arg(long, env = "RELAY_QUIC_ENABLED", default_value_t = false)]
    pub relay_quic_enabled: bool,

    /// Porta UDP per QUIC address discovery (default 7842 = iroh::defaults::DEFAULT_RELAY_QUIC_PORT).
    #[arg(long, env = "RELAY_QUIC_PORT", default_value_t = 7842)]
    pub relay_quic_port: u16,

    /// Bind address per l'endpoint interno di management (/_internal/reload-cert).
    /// Deve essere raggiungibile solo dalla rete interna Docker o loopback.
    #[arg(long, env = "INTERNAL_ADDR", default_value = "0.0.0.0:8081")]
    pub internal_addr: SocketAddr,

    /// Bearer token richiesto per chiamare /_internal/reload-cert.
    /// Se vuoto l'endpoint è disabilitato (hot-reload manuale off).
    #[arg(long, env = "RELOAD_CERT_TOKEN", default_value = "")]
    pub reload_cert_token: String,

    /// Root directory for web templates and static assets (HTML + CSS).
    /// Must contain `css/style.css` and `templates/*.html`.
    #[arg(long, env = "WEB_ROOT", default_value = "./web")]
    pub web_root: PathBuf,

    /// File con i `node_id` bloccati, uno per riga. Default: `blocked` in `data_dir()`.
    #[arg(long, env = "BLOCKED_FILE")]
    pub blocked_file: Option<PathBuf>,
}

/// Cartella dei dati persistenti del relay: chiave del gateway ed elenco dei bloccati.
pub fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string())).join(".droplink-relay")
}

/// Runtime server configuration derived from CLI + environment.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    pub http_addr: SocketAddr,
    pub relay_port: u16,
    pub domain: String,
    pub dev_mode: bool,
    pub tls_cert: Option<String>,
    pub tls_key: Option<String>,
    pub max_concurrent_downloads: usize,
    pub max_ws_connections: u64,
    pub max_sessions: usize,
    pub request_timeout_secs: u64,
    pub relay_accept_conn_limit: u64,
    pub relay_client_rx_bytes: u64,
    pub relay_quic_enabled: bool,
    pub relay_quic_port: u16,
    pub internal_addr: SocketAddr,
    pub reload_cert_token: String,
    pub blocked_file: PathBuf,
}

impl From<&Cli> for ServerConfig {
    fn from(cli: &Cli) -> Self {
        Self {
            http_addr: cli.http_addr,
            relay_port: cli.relay_port,
            domain: cli.domain.clone(),
            dev_mode: cli.dev,
            tls_cert: cli.tls_cert.clone(),
            tls_key: cli.tls_key.clone(),
            max_concurrent_downloads: cli.max_concurrent_downloads,
            max_ws_connections: cli.max_ws_connections,
            max_sessions: cli.max_sessions,
            request_timeout_secs: cli.request_timeout_secs,
            relay_accept_conn_limit: cli.relay_accept_conn_limit,
            relay_client_rx_bytes: cli.relay_client_rx_bytes,
            relay_quic_enabled: cli.relay_quic_enabled,
            relay_quic_port: cli.relay_quic_port,
            internal_addr: cli.internal_addr,
            reload_cert_token: cli.reload_cert_token.clone(),
            blocked_file: cli.blocked_file.clone().unwrap_or_else(|| data_dir().join("blocked")),
        }
    }
}

impl ServerConfig {
    /// URL del relay iroh di questo server.
    pub fn relay_url(&self) -> String {
        if self.dev_mode {
            format!("http://{}:{}", self.domain, self.relay_port)
        } else {
            format!("https://{}", self.domain)
        }
    }

    /// Base URL for share links.
    pub fn share_base_url(&self) -> String {
        if self.dev_mode {
            format!("http://{}:{}", self.domain, self.http_addr.port())
        } else {
            format!("https://{}", self.domain)
        }
    }
}
