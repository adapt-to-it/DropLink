//! Endpoint interni di management. Esposti su un listener separato
//! (`ServerConfig::internal_addr`), raggiungibile solo dalla rete Docker
//! interna o da loopback — **mai** pubblicato via NPM.
//!
//! `/_internal/reload-cert` è protetto da `Authorization: Bearer
//! <RELOAD_CERT_TOKEN>`. Se il token è vuoto, il router viene montato
//! comunque ma risponde 503 — così un errore di deploy è esplicito invece
//! che silenziosamente esposto.
//!
//! `/metrics` non richiede token: l'isolamento di rete del listener
//! interno è il controllo scelto, Prometheus scrapa senza credenziali.

use std::sync::Arc;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::Router;
use tracing::{info, warn};

use crate::metrics::metrics_handler;
use crate::relay::{CertResolver, RelayHandle};
use crate::state::AppState;

#[derive(Clone)]
pub struct InternalState {
    pub token: String,
    pub cert_resolver: Option<Arc<CertResolver>>,
}

pub fn router(state: InternalState, app_state: AppState) -> Router {
    let reload_cert_router = Router::new()
        .route("/_internal/reload-cert", post(reload_cert))
        .with_state(state);
    let metrics_router = Router::new()
        .route("/metrics", get(metrics_handler))
        .with_state(app_state);
    reload_cert_router.merge(metrics_router)
}

async fn reload_cert(
    State(state): State<InternalState>,
    headers: HeaderMap,
) -> Result<&'static str, (StatusCode, &'static str)> {
    if state.token.is_empty() {
        warn!("reload-cert chiamato ma RELOAD_CERT_TOKEN non è configurato");
        return Err((StatusCode::SERVICE_UNAVAILABLE, "reload disabled"));
    }

    let auth = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or_default();

    // Confronto constant-time per evitare timing leak sul token.
    if !constant_time_eq(auth.as_bytes(), state.token.as_bytes()) {
        return Err((StatusCode::UNAUTHORIZED, "invalid token"));
    }

    match state.cert_resolver {
        Some(resolver) => {
            resolver.reload().await.map_err(|e| {
                warn!("reload-cert fallito: {e}");
                (StatusCode::INTERNAL_SERVER_ERROR, "reload failed")
            })?;
            info!("TLS cert reloaded via /_internal/reload-cert");
            Ok("reloaded\n")
        }
        None => Err((StatusCode::CONFLICT, "QUIC/TLS not enabled")),
    }
}

impl From<&RelayHandle> for Option<Arc<CertResolver>> {
    fn from(h: &RelayHandle) -> Self {
        h.cert_resolver.clone()
    }
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
