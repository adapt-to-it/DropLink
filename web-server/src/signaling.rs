//! Canale 1, WebSocket `/ws` (§5): ammissione, pubblicazione, risoluzione.

use std::net::IpAddr;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use axum::extract::{State, WebSocketUpgrade};
use axum::response::Response;
use droplink_proto::limits::{HELLO_TIMEOUT, IDLE_TIMEOUT, MAX_MESSAGE_BYTES, NODE_ID_LEN, PING_INTERVAL};
use droplink_proto::{hello_message, normalize_code, ClientMsg, ErrorCode, RelayMsg, VERSION};
use iroh::EndpointId;
use rand::RngCore;
use tokio::time::{self, Instant};

use crate::client_ip::Client;
use crate::gateway;
use crate::metrics::record_brute_force;
use crate::state::AppState;

/// Connessioni `/ws` aperte insieme dallo stesso IP (§11).
const MAX_WS_PER_CLIENT: u32 = 16;

/// Una connessione ammessa: da `welcome` in poi appartiene a `node_id`.
struct Conn {
    id: u64,
    node_id: EndpointId,
    client: IpAddr,
}

/// Conta una connessione `/ws` nei due contatori fino a quando viene scartata.
struct WsSlot {
    state: AppState,
    client: IpAddr,
}

impl WsSlot {
    /// Prenota una connessione: prima il limite per IP (§11), poi quello globale.
    fn reserve(state: &AppState, client: IpAddr) -> Result<Self, ErrorCode> {
        {
            let mut open = state.ws_per_client.entry(client).or_insert(0);
            if *open >= MAX_WS_PER_CLIENT {
                return Err(ErrorCode::RateLimited);
            }
            *open += 1;
        }
        if state.active_ws_connections.fetch_add(1, Ordering::SeqCst) >= state.config.max_ws_connections {
            state.active_ws_connections.fetch_sub(1, Ordering::SeqCst);
            release_client(state, client);
            return Err(ErrorCode::RelayBusy);
        }
        Ok(Self { state: state.clone(), client })
    }
}

impl Drop for WsSlot {
    fn drop(&mut self) {
        self.state.active_ws_connections.fetch_sub(1, Ordering::SeqCst);
        release_client(&self.state, self.client);
    }
}

/// Toglie una connessione di `client` dal conteggio; la voce arrivata a 0 esce dalla mappa.
fn release_client(state: &AppState, client: IpAddr) {
    let empty = match state.ws_per_client.get_mut(&client) {
        Some(mut open) => {
            *open = open.saturating_sub(1);
            *open == 0
        }
        None => false,
    };
    if empty {
        state.ws_per_client.remove_if(&client, |_, open| *open == 0);
    }
}

/// Verifica il primo messaggio del client (§5.1): ritorna il nodo che lo ha firmato e il token
/// che ha presentato.
fn verify_hello(host: &str, nonce: &str, text: &str) -> Result<(EndpointId, Option<String>), ErrorCode> {
    let Ok(ClientMsg::Hello { v, node_id, sig, token }) = serde_json::from_str::<ClientMsg>(text) else {
        return Err(ErrorCode::AuthFailed);
    };
    if v != VERSION {
        return Err(ErrorCode::UnsupportedVersion);
    }
    let node = parse_node_id(&node_id).ok_or(ErrorCode::AuthFailed)?;
    if !crate::token::signed(&node, &hello_message(host, nonce), &sig) {
        return Err(ErrorCode::AuthFailed);
    }
    Ok((node, token))
}

/// `node_id` (§3): 64 caratteri esadecimali minuscoli, cioè 32 byte di chiave pubblica.
fn parse_node_id(text: &str) -> Option<EndpointId> {
    let lowercase_hex = text.len() == NODE_ID_LEN
        && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !lowercase_hex {
        return None;
    }
    let bytes: [u8; 32] = hex::decode(text).ok()?.try_into().ok()?;
    EndpointId::from_bytes(&bytes).ok()
}

/// Esegue un messaggio di una connessione ammessa. `None`: nessuna risposta.
fn handle(state: &AppState, conn: &Conn, msg: ClientMsg) -> Option<RelayMsg> {
    match msg {
        ClientMsg::Hello { .. } => Some(error_msg(ErrorCode::InvalidMessage)),
        ClientMsg::Register { share_id, addresses, files, password } => {
            let requested = share_id.as_deref().and_then(normalize_code);
            let count = files.len();
            let size = files.iter().fold(0u64, |sum, f| sum.saturating_add(f.size));
            let result = state.shares().register(
                conn.id,
                conn.node_id,
                share_id.as_deref(),
                addresses,
                files,
                password.as_deref(),
            );
            match result {
                Ok(code) => {
                    metrics::counter!("droplink_ws_register_total", "result" => "success").increment(1);
                    if requested.as_deref() != Some(code.as_str()) {
                        metrics::counter!("droplink_sessions_total").increment(1);
                        state.total_sessions.fetch_add(1, Ordering::Relaxed);
                        metrics::histogram!("droplink_session_files_count").record(count as f64);
                        metrics::histogram!("droplink_session_total_size_bytes").record(size as f64);
                    }
                    let share_url = format!("{}/t/{code}", state.config.share_base_url());
                    Some(RelayMsg::Registered { share_id: code, share_url })
                }
                Err(code) => {
                    metrics::counter!("droplink_ws_register_total", "result" => "error").increment(1);
                    Some(error_msg(code))
                }
            }
        }
        ClientMsg::Unregister => {
            let result = state.shares().unregister(conn.id);
            match result {
                Ok(()) => {
                    metrics::counter!("droplink_ws_unregister_total", "result" => "success").increment(1);
                    None
                }
                Err(code) => {
                    metrics::counter!("droplink_ws_unregister_total", "result" => "error").increment(1);
                    Some(error_msg(code))
                }
            }
        }
        ClientMsg::Resolve { share_id, password } => {
            let limiter = if password.is_some() { &state.limiters.password } else { &state.limiters.resolve };
            if limiter.check_key(&conn.client).is_err() {
                metrics::counter!("droplink_ws_resolve_total", "result" => "rate_limited").increment(1);
                return Some(error_msg(ErrorCode::RateLimited));
            }
            if share_id.len() > 64 {
                metrics::counter!("droplink_ws_resolve_total", "result" => "error").increment(1);
                return Some(error_msg(ErrorCode::InvalidRequest));
            }
            let result = state.shares().resolve(&share_id, password.as_deref());
            match result {
                Ok(session) => {
                    metrics::counter!("droplink_ws_resolve_total", "result" => "success").increment(1);
                    Some(RelayMsg::Resolved(session))
                }
                Err(code) => {
                    if code == ErrorCode::WrongPassword {
                        record_brute_force(&normalize_code(&share_id).unwrap_or_default());
                    }
                    metrics::counter!("droplink_ws_resolve_total", "result" => "error").increment(1);
                    Some(error_msg(code))
                }
            }
        }
    }
}

/// GET /ws
pub async fn ws_handler(Client(client): Client, State(state): State<AppState>, ws: WebSocketUpgrade) -> Response {
    let allowed = state.limiters.ws.check_key(&client).map_err(|_| ErrorCode::RateLimited);
    let slot = match allowed.and_then(|()| WsSlot::reserve(&state, client)) {
        Ok(slot) => slot,
        Err(code) => {
            let result = if code == ErrorCode::RateLimited { "rejected_per_client" } else { "rejected_capacity" };
            metrics::counter!("droplink_ws_connections_total", "result" => result).increment(1);
            return gateway::error(code);
        }
    };
    ws.max_message_size(MAX_MESSAGE_BYTES)
        .max_frame_size(MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| run(socket, state, client, slot))
}

/// Ammissione, poi il ciclo della connessione. Alla fine lo share, se è ancora suo, va in attesa.
async fn run(mut socket: WebSocket, state: AppState, client: IpAddr, _slot: WsSlot) {
    let id = state.next_conn.fetch_add(1, Ordering::SeqCst);
    let Some(node_id) = authenticate(&mut socket, &state).await else {
        return;
    };
    let conn = Conn { id, node_id, client };
    session(&mut socket, &state, &conn).await;
    state.shares().release(conn.id);
    let _ = socket.send(Message::Close(None)).await;
}

/// Manda `challenge` e attende `hello` entro `HELLO_TIMEOUT`. `Some`: la connessione è ammessa.
async fn authenticate(socket: &mut WebSocket, state: &AppState) -> Option<EndpointId> {
    let started = Instant::now();
    let nonce = new_nonce();
    let challenge = RelayMsg::Challenge { v: VERSION, nonce: nonce.clone() };
    if !send(socket, &challenge).await {
        return None;
    }

    // I ping del client possono precedere `hello`.
    let first = async {
        loop {
            match socket.recv().await {
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                other => break other,
            }
        }
    };
    let text = match time::timeout(Duration::from_secs(HELLO_TIMEOUT), first).await {
        Err(_) => {
            reject(socket, started, "auth_timeout", ErrorCode::AuthFailed).await;
            return None;
        }
        Ok(Some(Ok(Message::Text(text)))) => text,
        Ok(Some(Ok(_))) => {
            reject(socket, started, "auth_failed", ErrorCode::AuthFailed).await;
            return None;
        }
        Ok(Some(Err(_))) | Ok(None) => {
            metrics::counter!("droplink_ws_connections_total", "result" => "error").increment(1);
            return None;
        }
    };

    match verify_hello(&state.host, &nonce, text.as_str()) {
        Ok((node_id, _)) if crate::relay::is_blocked(&state.config.blocked_file, &node_id) => {
            reject(socket, started, "blocked", ErrorCode::AuthFailed).await;
            None
        }
        Ok((node_id, token)) => {
            metrics::counter!("droplink_ws_connections_total", "result" => "success").increment(1);
            metrics::histogram!("droplink_ws_auth_duration_seconds", "result" => "success")
                .record(started.elapsed().as_secs_f64());
            // Chi ripresenta un token di questo relay conserva la sua data di nascita (§6).
            let gateway = state.gateway_endpoint.secret_key();
            let born = token
                .and_then(|t| crate::token::token_born(&gateway.public(), &node_id, &t))
                .unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()));
            let derp_token = crate::relay::derp_token(gateway, &node_id, born);
            send(socket, &RelayMsg::Welcome { derp_token }).await.then_some(node_id)
        }
        Err(ErrorCode::UnsupportedVersion) => {
            reject(socket, started, "unsupported_version", ErrorCode::UnsupportedVersion).await;
            None
        }
        Err(code) => {
            reject(socket, started, "auth_failed", code).await;
            None
        }
    }
}

/// Rifiuto dell'ammissione: `error`, poi chiusura.
async fn reject(socket: &mut WebSocket, started: Instant, result: &'static str, code: ErrorCode) {
    metrics::counter!("droplink_ws_connections_total", "result" => result).increment(1);
    metrics::histogram!("droplink_ws_auth_duration_seconds", "result" => "failed")
        .record(started.elapsed().as_secs_f64());
    send(socket, &error_msg(code)).await;
    let _ = socket.send(Message::Close(None)).await;
}

/// Ciclo di una connessione ammessa: ping, messaggi, tempi di inattività (§5.5).
async fn session(socket: &mut WebSocket, state: &AppState, conn: &Conn) {
    let idle = Duration::from_secs(IDLE_TIMEOUT);
    let period = Duration::from_secs(PING_INTERVAL);
    let mut ping = time::interval_at(Instant::now() + period, period);
    let mut last_seen = Instant::now();
    let mut last_text = last_seen;
    loop {
        let now = Instant::now();
        let has_share = state.shares().has_share(conn.id);
        if now >= last_seen + idle {
            break;
        }
        let mut deadline = last_seen + idle;
        if !has_share {
            let text_deadline = last_text + idle;
            if now >= text_deadline {
                break;
            }
            deadline = deadline.min(text_deadline);
        }

        tokio::select! {
            _ = ping.tick() => {
                if socket.send(Message::Ping(Default::default())).await.is_err() {
                    break;
                }
            }
            _ = time::sleep_until(deadline) => {}
            msg = socket.recv() => {
                let Some(Ok(msg)) = msg else {
                    break;
                };
                last_seen = Instant::now();
                match msg {
                    Message::Text(text) => {
                        last_text = last_seen;
                        let reply = match serde_json::from_str::<ClientMsg>(text.as_str()) {
                            Ok(msg) => {
                                metrics::counter!("droplink_ws_messages_total", "type" => msg_type(&msg))
                                    .increment(1);
                                handle(state, conn, msg)
                            }
                            Err(_) => {
                                metrics::counter!("droplink_ws_messages_total", "type" => "invalid").increment(1);
                                Some(error_msg(ErrorCode::InvalidMessage))
                            }
                        };
                        if let Some(reply) = reply {
                            if !send(socket, &reply).await {
                                break;
                            }
                        }
                    }
                    Message::Binary(_) => {
                        metrics::counter!("droplink_ws_messages_total", "type" => "invalid").increment(1);
                        if !send(socket, &error_msg(ErrorCode::InvalidMessage)).await {
                            break;
                        }
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
        }
    }
}

/// Nome del messaggio per la metrica `droplink_ws_messages_total`.
fn msg_type(msg: &ClientMsg) -> &'static str {
    match msg {
        ClientMsg::Hello { .. } => "hello",
        ClientMsg::Register { .. } => "register",
        ClientMsg::Unregister => "unregister",
        ClientMsg::Resolve { .. } => "resolve",
    }
}

fn error_msg(code: ErrorCode) -> RelayMsg {
    RelayMsg::Error { code, message: None }
}

/// Manda un messaggio come testo JSON. `false` se la connessione è caduta.
async fn send(socket: &mut WebSocket, msg: &RelayMsg) -> bool {
    let text = serde_json::to_string(msg).expect("messaggio serializzabile");
    socket.send(Message::Text(text)).await.is_ok()
}

/// Nonce di `challenge`: 32 byte casuali in esadecimale (§5.1).
fn new_nonce() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use droplink_proto::FileInfo;
    use crate::state::test_state;
    use iroh::SecretKey;

    const HOST: &str = "share.example.test";
    const NONCE: &str = "00ff";
    const IP: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 1));

    fn key() -> SecretKey {
        SecretKey::generate()
    }

    /// `hello` firmato da `signer` per il `node` indicato.
    fn hello_as(signer: &SecretKey, node: EndpointId, v: u32, host: &str, nonce: &str) -> String {
        let sig = signer.sign(hello_message(host, nonce).as_bytes());
        serde_json::json!({
            "type": "hello",
            "v": v,
            "node_id": node.to_string(),
            "sig": hex::encode(sig.to_bytes()),
        })
        .to_string()
    }

    fn hello(key: &SecretKey, v: u32, host: &str, nonce: &str) -> String {
        hello_as(key, key.public(), v, host, nonce)
    }

    fn conn(id: u64, node_id: EndpointId) -> Conn {
        Conn { id, node_id, client: IP }
    }

    fn register(share_id: Option<String>, password: Option<&str>) -> ClientMsg {
        ClientMsg::Register {
            share_id,
            addresses: vec!["192.0.2.1:4000".to_string()],
            files: vec![FileInfo { id: "ab".to_string(), name: "a.txt".to_string(), size: 1 }],
            password: password.map(str::to_string),
        }
    }

    fn code_of(reply: Option<RelayMsg>) -> String {
        match reply {
            Some(RelayMsg::Registered { share_id, .. }) => share_id,
            other => panic!("registrazione inattesa: {other:?}"),
        }
    }

    #[test]
    fn verify_hello_accepts_signature_of_the_node() {
        let k = key();
        let text = hello(&k, VERSION, HOST, NONCE);
        let (node, token) = verify_hello(HOST, NONCE, &text).expect("hello valido");
        assert!(node == k.public() && token.is_none());
    }

    #[test]
    fn verify_hello_rejects_foreign_key_host_and_nonce() {
        let k = key();
        let other = key();
        let forged = hello_as(&other, k.public(), VERSION, HOST, NONCE);
        assert!(matches!(verify_hello(HOST, NONCE, &forged), Err(ErrorCode::AuthFailed)));

        let text = hello(&k, VERSION, HOST, NONCE);
        assert!(matches!(verify_hello("altro.example.test", NONCE, &text), Err(ErrorCode::AuthFailed)));
        assert!(matches!(verify_hello(HOST, "ff00", &text), Err(ErrorCode::AuthFailed)));
    }

    #[test]
    fn verify_hello_version_one_is_unsupported_before_signature() {
        let k = key();
        let text = hello(&k, 1, HOST, NONCE);
        assert!(matches!(verify_hello(HOST, NONCE, &text), Err(ErrorCode::UnsupportedVersion)));
    }

    #[test]
    fn verify_hello_rejects_other_message_types() {
        let text = r#"{"type":"resolve","share_id":"AB"}"#;
        assert!(matches!(verify_hello(HOST, NONCE, text), Err(ErrorCode::AuthFailed)));
        assert!(matches!(verify_hello(HOST, NONCE, "ciao"), Err(ErrorCode::AuthFailed)));
    }

    #[tokio::test]
    async fn register_then_resume_keeps_the_code() {
        let state = test_state(&[]).await;
        let node = key().public();

        let reply = handle(&state, &conn(1, node), register(None, None));
        let code = code_of(reply.clone());
        assert_eq!(state.total_sessions.load(Ordering::Relaxed), 1);
        match reply {
            Some(RelayMsg::Registered { share_url, .. }) => {
                assert_eq!(share_url, format!("{}/t/{code}", state.config.share_base_url()));
            }
            other => panic!("registrazione inattesa: {other:?}"),
        }
        assert!(state.shares().has_share(1));

        state.shares().release(1);
        let resumed = code_of(handle(&state, &conn(2, node), register(Some(code.clone()), None)));
        assert_eq!(resumed, code);
        assert_eq!(state.total_sessions.load(Ordering::Relaxed), 1);
        assert!(state.shares().has_share(2));
    }

    #[tokio::test]
    async fn resolve_free_share_and_unknown_code() {
        let state = test_state(&[]).await;
        let code = code_of(handle(&state, &conn(1, key().public()), register(None, None)));

        match handle(
            &state,
            &conn(2, key().public()),
            ClientMsg::Resolve { share_id: code.to_lowercase(), password: None },
        ) {
            Some(RelayMsg::Resolved(session)) => assert_eq!(session.share_id, code),
            other => panic!("risoluzione inattesa: {other:?}"),
        }
        assert!(matches!(
            handle(&state, &conn(2, key().public()), ClientMsg::Resolve { share_id: "ZZZZZZ".into(), password: None }),
            Some(RelayMsg::Error { code: ErrorCode::NotFound, .. })
        ));
    }

    #[tokio::test]
    async fn resolve_with_password_absent_wrong_and_right() {
        let state = test_state(&[]).await;
        let code = code_of(handle(&state, &conn(1, key().public()), register(None, Some("segreto"))));
        let resolve = |password: Option<&str>| ClientMsg::Resolve {
            share_id: code.clone(),
            password: password.map(str::to_string),
        };
        let asker = conn(2, key().public());

        assert!(matches!(
            handle(&state, &asker, resolve(None)),
            Some(RelayMsg::Error { code: ErrorCode::PasswordRequired, .. })
        ));
        assert!(matches!(
            handle(&state, &asker, resolve(Some("sbagliata"))),
            Some(RelayMsg::Error { code: ErrorCode::WrongPassword, .. })
        ));
        assert!(matches!(handle(&state, &asker, resolve(Some("segreto"))), Some(RelayMsg::Resolved(_))));
    }

    #[tokio::test]
    async fn sixteen_connections_at_once_per_client() {
        let state = test_state(&[]).await;
        let ip = conn(1, key().public()).client;
        let mut open: Vec<_> = (0..16).map(|_| WsSlot::reserve(&state, ip).ok()).collect();
        assert!(open.iter().all(Option::is_some));
        assert!(matches!(WsSlot::reserve(&state, ip), Err(ErrorCode::RateLimited)));
        open.pop();
        assert!(WsSlot::reserve(&state, ip).is_ok());
    }

    #[tokio::test]
    async fn empty_password_is_invalid() {
        let state = test_state(&[]).await;
        let owner = conn(1, key().public());
        assert!(matches!(
            handle(&state, &owner, register(None, Some(""))),
            Some(RelayMsg::Error { code: ErrorCode::InvalidRequest, .. })
        ));
        let code = code_of(handle(&state, &owner, register(None, None)));
        assert!(matches!(
            handle(&state, &owner, ClientMsg::Resolve { share_id: code, password: Some(String::new()) }),
            Some(RelayMsg::Error { code: ErrorCode::InvalidRequest, .. })
        ));
    }

    #[tokio::test]
    async fn resolve_without_password_is_limited_to_ten_in_a_row() {
        let state = test_state(&[]).await;
        let asker = conn(1, key().public());
        for _ in 0..10 {
            assert!(matches!(
                handle(&state, &asker, ClientMsg::Resolve { share_id: "ZZZZZZ".into(), password: None }),
                Some(RelayMsg::Error { code: ErrorCode::NotFound, .. })
            ));
        }
        assert!(matches!(
            handle(&state, &asker, ClientMsg::Resolve { share_id: "ZZZZZZ".into(), password: None }),
            Some(RelayMsg::Error { code: ErrorCode::RateLimited, .. })
        ));
    }

    #[tokio::test]
    async fn resolve_with_password_is_limited_to_three_in_a_row() {
        let state = test_state(&[]).await;
        let code = code_of(handle(&state, &conn(1, key().public()), register(None, Some("segreto"))));
        let asker = conn(2, key().public());
        let wrong = || ClientMsg::Resolve { share_id: code.clone(), password: Some("sbagliata".into()) };

        for _ in 0..3 {
            assert!(matches!(
                handle(&state, &asker, wrong()),
                Some(RelayMsg::Error { code: ErrorCode::WrongPassword, .. })
            ));
        }
        assert!(matches!(
            handle(&state, &asker, wrong()),
            Some(RelayMsg::Error { code: ErrorCode::RateLimited, .. })
        ));
    }

    #[tokio::test]
    async fn unregister_with_and_without_share() {
        let state = test_state(&[]).await;
        let node = key().public();
        let owner = conn(1, node);

        assert!(matches!(
            handle(&state, &conn(9, node), ClientMsg::Unregister),
            Some(RelayMsg::Error { code: ErrorCode::NoShare, .. })
        ));

        let code = code_of(handle(&state, &owner, register(None, None)));
        assert!(handle(&state, &owner, ClientMsg::Unregister).is_none());
        assert!(matches!(state.shares().get(&code), Err(ErrorCode::Gone)));
    }
}
