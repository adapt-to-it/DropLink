use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{anyhow, Context, Result};
use iroh::{EndpointId, SecretKey};
use iroh_relay::server::{
    Access, AccessControl, ClientRateLimit, ClientRequest, Limits, QuicConfig, RelayConfig, Server,
    ServerConfig, DEFAULT_CERT_RELOAD_INTERVAL,
};
use rustls_cert_file_reader::{FileReader, Format};
use rustls_cert_reloadable_resolver::{key_provider::Dyn, CertifiedKeyLoader, ReloadableResolver};
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use tracing::{info, warn};

use crate::token::{derp_message, token_born};

/// Token di ammissione al DERP (§6): `<nato>.<firma>`. `born` è il momento della prima
/// ammissione del nodo, in secondi Unix; la firma del relay copre `node_id` e `born`. Non scade:
/// iroh legge il token una volta sola per endpoint, quindi uno rinnovato non arriverebbe a un
/// endpoint vivo.
pub fn derp_token(key: &SecretKey, node_id: &EndpointId, born: u64) -> String {
    format!("{born}.{}", hex::encode(key.sign(derp_message(node_id, born).as_bytes()).to_bytes()))
}

/// `true` se `node_id` è in `file`, un `node_id` per riga (§6). Il file è riletto a ogni
/// ammissione: una modifica vale subito. Se manca, nessuno è bloccato.
pub fn is_blocked(file: &Path, node_id: &EndpointId) -> bool {
    let id = node_id.to_string();
    std::fs::read_to_string(file).is_ok_and(|list| list.lines().any(|line| line.trim() == id))
}

/// Accesso al DERP (§6): il gateway e chi presenta il token emesso con la sua chiave, se non
/// è bloccato.
#[derive(Debug)]
struct Gate {
    gateway: EndpointId,
    blocked: PathBuf,
}

impl AccessControl for Gate {
    async fn on_connect(&self, request: &ClientRequest) -> Access {
        // Arriva qui solo chi ha già provato di possedere la chiave di `id`.
        let id = request.endpoint_id();
        let admitted = !is_blocked(&self.blocked, &id)
            && request.auth_token().is_some_and(|t| token_born(&self.gateway, &id, &t).is_some());
        if id == self.gateway || admitted {
            Access::Allow
        } else {
            Access::Deny { reason: None }
        }
    }
}

/// Legge cert+key da due file PEM.
pub type FileLoader = CertifiedKeyLoader<
    Dyn,
    FileReader<PrivateKeyDer<'static>>,
    FileReader<Vec<CertificateDer<'static>>>,
>;

/// Resolver del certificato QUIC, ricaricabile con `reload()`.
pub type CertResolver = ReloadableResolver<FileLoader>;

/// Handle esposto al resto dell'app per:
/// - tenere vivo l'iroh-relay Server (drop = stop)
/// - chiamare `resolver.reload()` in risposta al trigger POST /_internal/reload-cert
pub struct RelayHandle {
    pub server: Server,
    /// `Some` solo se QUIC/TLS è abilitato — altrimenti nessun cert da ricaricare.
    pub cert_resolver: Option<Arc<CertResolver>>,
}

/// Parametri di avvio del relay, raccolti per evitare la signature a 7 argomenti.
pub struct RelayParams {
    pub http_port: u16,
    pub dev_mode: bool,
    pub accept_conn_limit: u64,
    pub client_rx_bytes: u64,
    pub quic_enabled: bool,
    pub quic_port: u16,
    pub tls_cert: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
    pub gateway: EndpointId,
    /// File dei `node_id` bloccati (`is_blocked`).
    pub blocked: PathBuf,
}

/// Start the embedded iroh-relay (DERP) server, optionally con listener QUIC.
///
/// Se `quic_enabled` e i cert PEM sono forniti, monta un `CertResolver`
/// condiviso tra il listener HTTPS del relay e il QUIC server — così un solo
/// reload aggiorna entrambi.
pub async fn start_relay(p: RelayParams) -> Result<RelayHandle> {
    let http_bind: SocketAddr = ([0, 0, 0, 0], p.http_port).into();

    let mut limits = Limits::default();
    limits.accept_conn_limit = Some(p.accept_conn_limit as f64);
    limits.accept_conn_burst = Some((p.accept_conn_limit * 2) as usize);
    limits.client_rx = NonZeroU32::new(p.client_rx_bytes.min(u32::MAX as u64) as u32).map(ClientRateLimit::new);

    // QUIC address discovery — il relay HTTP resta sempre HTTP-only (tls: None) così
    // le route /relay, /ping, /generate_204 vivono in plain HTTP su `http_bind_addr`
    // (proxate da NPM su TCP/443). Il cert/TLS è dedicato esclusivamente al QUIC
    // endpoint, che non può fare a meno di TLS 1.3.
    let (quic, cert_resolver) = if p.quic_enabled {
        let cert_path = p
            .tls_cert
            .ok_or_else(|| anyhow!("--tls-cert richiesto con --relay-quic-enabled"))?;
        let key_path = p
            .tls_key
            .ok_or_else(|| anyhow!("--tls-key richiesto con --relay-quic-enabled"))?;

        let (resolver, server_config) = build_tls(cert_path, key_path).await?;

        let quic_bind: SocketAddr = ([0, 0, 0, 0], p.quic_port).into();
        let mut quic_cfg = QuicConfig::new(quic_bind);
        quic_cfg.server_config = Some((*server_config).clone());

        (Some(quic_cfg), Some(resolver))
    } else {
        (None, None)
    };

    let mut relay_config = RelayConfig::new(http_bind);
    relay_config.limits = limits;
    // Il default è 1M di chiavi: ogni handshake con chiave nuova ne aggiunge una.
    relay_config.key_cache_capacity = Some(16 * 1024);
    relay_config.access = Arc::new(Gate { gateway: p.gateway, blocked: p.blocked.clone() });

    let mut config = ServerConfig::default();
    config.relay = Some(relay_config);
    config.quic = quic;

    let server = Server::spawn(config).await?;

    let addr = server.http_addr().unwrap_or(http_bind);
    info!("iroh-relay DERP running on {} (dev={})", addr, p.dev_mode);
    if let Some(ref r) = cert_resolver {
        let _ = r; // silence unused warning sul tipo
        info!(
            "QUIC address discovery listening on UDP/{} (cert hot-reload enabled)",
            p.quic_port
        );
    }

    Ok(RelayHandle {
        server,
        cert_resolver,
    })
}

/// Costruisce un `rustls::ServerConfig` che usa un `CertResolver` su file PEM.
async fn build_tls(
    cert_path: PathBuf,
    key_path: PathBuf,
) -> Result<(Arc<CertResolver>, Arc<rustls::ServerConfig>)> {
    // rustls richiede un process-wide crypto provider installato almeno una volta.
    // `install_default` fallisce se già installato — ignoriamo l'errore idempotente.
    let _ = rustls::crypto::ring::default_provider().install_default();

    let base = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .context("protocols supported by ring")?
    .with_no_client_auth();

    let key_reader = FileReader::new(key_path, Format::PEM);
    let certs_reader = FileReader::new(cert_path, Format::PEM);

    let loader: FileLoader = CertifiedKeyLoader {
        key_provider: Dyn(base.crypto_provider().key_provider),
        key_reader,
        certs_reader,
    };

    let resolver: Arc<CertResolver> =
        Arc::new(ReloadableResolver::init(loader).await.map_err(|e| anyhow!("cert loading failed: {e}"))?);
    // Rete di sicurezza se il trigger di /_internal/reload-cert non arriva.
    let periodic = resolver.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(DEFAULT_CERT_RELOAD_INTERVAL);
        tick.tick().await;
        loop {
            tick.tick().await;
            if let Err(e) = periodic.reload().await {
                warn!("Ricarica periodica del certificato fallita: {e}");
            }
        }
    });

    // Hack: per ottenere un `rustls::ServerConfig` con un resolver `Arc<impl ResolvesServerCert>`
    // bisogna ricostruire la config (builder consuma `with_no_client_auth`).
    let server_config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .context("protocols supported by ring")?
    .with_no_client_auth()
    .with_cert_resolver(resolver.clone() as Arc<dyn rustls::server::ResolvesServerCert>);

    Ok((resolver, Arc::new(server_config)))
}
