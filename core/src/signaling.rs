//! Canale 1 del protocollo remoto (`docs/protocollo-remoto.md` §5), lato client:
//! ammissione, invio dei messaggi e `resolve` su `/ws`.

use std::path::Path;
use std::time::Duration;

use droplink_proto::{hello_message, limits, relay_host, ClientMsg, ErrorCode, RelayMsg, Session, VERSION};
use futures_util::{SinkExt, StreamExt};
use iroh::SecretKey;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

/// Connessione `/ws` verso il relay. Esce da `admit` già ammessa.
pub type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Tempo massimo per aprire `/ws` e per ogni risposta del relay.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(limits::HELLO_TIMEOUT);

#[derive(Debug)]
pub enum RelayError {
    /// Il relay ha risposto con un errore (§9), o con un messaggio fuori posto (`Unknown`).
    Refused(ErrorCode),
    /// Il `node_id` risolto non è quello del link (§4.2).
    SenderMismatch,
    /// Connessione fallita, caduta o scaduta.
    Transport(String),
}

impl RelayError {
    /// Codice stabile per le app (vedi error_code.rs).
    pub fn code(&self) -> &'static str {
        use ErrorCode::*;
        match self {
            RelayError::Transport(_) => "relay_unreachable",
            RelayError::SenderMismatch => "sender_mismatch",
            RelayError::Refused(code) => match code {
                UnsupportedVersion => "unsupported_version",
                TooManyFiles => "too_many_files",
                RelayBusy => "relay_busy",
                RateLimited => "rate_limited",
                NotFound => "not_found",
                Gone => "gone",
                PasswordRequired => "password_required",
                WrongPassword => "wrong_password",
                _ => "connection",
            },
        }
    }
}

impl From<tungstenite::Error> for RelayError {
    fn from(e: tungstenite::Error) -> Self {
        match &e {
            // Limiti all'apertura di `/ws` (§9).
            tungstenite::Error::Http(r) if r.status() == 429 => RelayError::Refused(ErrorCode::RateLimited),
            tungstenite::Error::Http(r) if r.status() == 503 => RelayError::Refused(ErrorCode::RelayBusy),
            _ => RelayError::Transport(e.to_string()),
        }
    }
}

/// Su iOS e Android i certificati radice sono quelli di Mozilla inclusi nel binario: quelli
/// del sistema non sono esposti a Rust.
async fn ws_connect(url: &str) -> Result<Ws, tungstenite::Error> {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        let mut root_store = rustls::RootCertStore::empty();
        root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = rustls::ClientConfig::builder()
            .with_root_certificates(root_store)
            .with_no_client_auth();
        let connector = tokio_tungstenite::Connector::Rustls(std::sync::Arc::new(config));
        let (ws, _) = tokio_tungstenite::connect_async_tls_with_config(url, None, false, Some(connector)).await?;
        Ok(ws)
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        Ok(tokio_tungstenite::connect_async(url).await?.0)
    }
}

/// Risposta a `challenge` (§5.1): il testo firmato con la chiave dell'installazione.
fn hello(host: &str, nonce: &str, key: &SecretKey, token: Option<String>) -> ClientMsg {
    ClientMsg::Hello {
        v: VERSION,
        node_id: key.public().to_string(),
        sig: hex::encode(key.sign(hello_message(host, nonce).as_bytes()).to_bytes()),
        token,
    }
}

/// Apre `/ws` sul relay (`schema://host[:porta]`) e supera l'ammissione (§5.1). Ritorna anche
/// il token per il DERP (§6). `token_file` tiene l'ultimo token di questo relay: lo ripresenta
/// e lo riscrive se il relay ne dà uno diverso.
pub async fn admit(relay: &str, key: &SecretKey, token_file: &Path) -> Result<(Ws, String), RelayError> {
    let host = relay_host(relay).ok_or_else(|| RelayError::Transport(format!("relay non valido: {relay}")))?;
    let mut ws = tokio::time::timeout(REQUEST_TIMEOUT, ws_connect(&format!("{}/ws", relay.replacen("http", "ws", 1))))
        .await
        .map_err(|_| RelayError::Transport("timeout".into()))??;
    let RelayMsg::Challenge { nonce, .. } = recv(&mut ws).await? else {
        return Err(RelayError::Refused(ErrorCode::Unknown));
    };
    let stored = std::fs::read_to_string(token_file).ok().filter(|t| t.len() <= limits::MAX_TOKEN_LEN);
    send(&mut ws, &hello(&host, &nonce, key, stored.clone())).await?;
    match recv(&mut ws).await? {
        RelayMsg::Welcome { derp_token } => {
            if stored.as_deref() != Some(derp_token.as_str()) && derp_token.len() <= limits::MAX_TOKEN_LEN {
                let _ = std::fs::write(token_file, &derp_token);
            }
            Ok((ws, derp_token))
        }
        _ => Err(RelayError::Refused(ErrorCode::Unknown)),
    }
}

/// Manda un messaggio come testo JSON.
pub async fn send(ws: &mut Ws, msg: &ClientMsg) -> Result<(), RelayError> {
    let text = serde_json::to_string(msg).map_err(|e| RelayError::Transport(e.to_string()))?;
    Ok(ws.send(Message::Text(text)).await?)
}

/// Prossimo messaggio del relay entro `REQUEST_TIMEOUT`; un `error` diventa `Refused`.
pub async fn recv(ws: &mut Ws) -> Result<RelayMsg, RelayError> {
    let next = async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Text(text))) => return Ok(text),
                Some(Ok(Message::Close(_))) | None => return Err(RelayError::Transport("connessione chiusa".into())),
                Some(Ok(_)) => {}
                Some(Err(e)) => return Err(e.into()),
            }
        }
    };
    let text = tokio::time::timeout(REQUEST_TIMEOUT, next)
        .await
        .map_err(|_| RelayError::Transport("timeout".into()))??;
    match serde_json::from_str(&text) {
        Ok(RelayMsg::Error { code, message }) => {
            tracing::warn!("[Remote] relay: {:?} {}", code, message.unwrap_or_default());
            Err(RelayError::Refused(code))
        }
        Ok(msg) => Ok(msg),
        Err(_) => Err(RelayError::Refused(ErrorCode::Unknown)),
    }
}

/// Sessione dello share `code` (§5.4). Usa `ws` se c'è, altrimenti si fa ammettere.
/// `node_id` è quello del link: se è diverso da quello risolto, `SenderMismatch`.
pub async fn resolve(
    ws: Option<Ws>,
    relay: &str,
    key: &SecretKey,
    token_file: &Path,
    code: &str,
    node_id: Option<&str>,
    password: Option<&str>,
) -> Result<Session, RelayError> {
    let mut ws = match ws {
        Some(ws) => ws,
        None => admit(relay, key, token_file).await?.0,
    };
    let msg = ClientMsg::Resolve { share_id: code.into(), password: password.map(str::to_string) };
    send(&mut ws, &msg).await?;
    let reply = recv(&mut ws).await;
    let _ = ws.close(None).await;
    match reply? {
        RelayMsg::Resolved(s) if node_id.is_some_and(|id| id != s.node_id) => Err(RelayError::SenderMismatch),
        RelayMsg::Resolved(s) => Ok(s),
        _ => Err(RelayError::Refused(ErrorCode::Unknown)),
    }
}

#[cfg(test)]
#[path = "signaling_tests.rs"]
mod tests;
