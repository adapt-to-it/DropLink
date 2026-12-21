//! Test end-to-end del router: segnalazione WebSocket, DERP, pagina di condivisione
//! e download dal mittente via iroh. Usa `crate::router` come nel server reale.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Once;
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::http::{header, Request, StatusCode};
use axum::response::Response;
use axum::Router;
use droplink_proto::{hello_message, VERSION};
use futures_util::{SinkExt, StreamExt};
use iroh::SecretKey;
use serde_json::{json, Value};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};
use tower::ServiceExt;

use crate::relay::{self, RelayParams};

const WEB: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/web");
const FILE_ID: &str = "abc123";
const FILE_NAME: &str = "segreto.txt";
const FILE_SIZE: usize = 1000;

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

static INIT: Once = Once::new();

fn init_assets() {
    INIT.call_once(|| {
        let web = Path::new(WEB);
        crate::templates::init(web).expect("template");
        // Altri test possono averlo già inizializzato.
        let _ = crate::i18n::init(web);
    });
}

struct Harness {
    addr: SocketAddr,
    app: Router,
    host: String,
    gateway: SecretKey,
}

/// Server reale su 127.0.0.1 porta libera, con lo stesso router di produzione.
async fn harness() -> Harness {
    harness_with(&[]).await
}

async fn harness_with(args: &[&str]) -> Harness {
    init_assets();
    let state = crate::state::test_state(args).await;
    let host = state.host.clone();
    let gateway = state.gateway_endpoint.secret_key().clone();
    let app = crate::router(state, Path::new(WEB));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = app.clone();
    tokio::spawn(async move {
        axum::serve(listener, served.into_make_service_with_connect_info::<SocketAddr>())
            .await
            .unwrap();
    });
    Harness { addr, app, host, gateway }
}

fn new_key() -> SecretKey {
    SecretKey::generate()
}

async fn connect(addr: SocketAddr) -> Ws {
    let (ws, _) = connect_async(format!("ws://{addr}/ws")).await.unwrap();
    ws
}

async fn send(ws: &mut Ws, value: Value) {
    ws.send(Message::Text(value.to_string())).await.unwrap();
}

/// Prossimo messaggio JSON; ignora ping e pong.
async fn recv(ws: &mut Ws) -> Value {
    loop {
        let next = timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("timeout in attesa del messaggio")
            .expect("connessione chiusa")
            .expect("errore WebSocket");
        match next {
            Message::Text(text) => return serde_json::from_str(&text).unwrap(),
            Message::Ping(_) | Message::Pong(_) => continue,
            other => panic!("messaggio inatteso: {other:?}"),
        }
    }
}

/// Verifica che il server chiuda la connessione dopo l'ultimo messaggio.
async fn expect_closed(ws: &mut Ws) {
    loop {
        match timeout(Duration::from_secs(5), ws.next()).await.expect("timeout") {
            None | Some(Err(_)) | Some(Ok(Message::Close(_))) => return,
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            Some(Ok(other)) => panic!("attesa chiusura, arrivato {other:?}"),
        }
    }
}

fn sign_hello(key: &SecretKey, host: &str, nonce: &str) -> String {
    let sig = key.sign(hello_message(host, nonce).as_bytes());
    hex::encode(sig.to_bytes())
}

/// Legge la sfida e risponde con `hello` firmato dalla chiave; ritorna la risposta.
async fn authenticate(ws: &mut Ws, key: &SecretKey, host: &str) -> Value {
    let challenge = recv(ws).await;
    assert_eq!(challenge["type"], "challenge");
    let nonce = challenge["nonce"].as_str().unwrap().to_string();
    let sig = sign_hello(key, host, &nonce);
    send(
        ws,
        json!({"type": "hello", "v": VERSION, "node_id": key.public().to_string(), "sig": sig}),
    )
    .await;
    recv(ws).await
}

/// Connessione autenticata con una condivisione registrata; ritorna il codice.
async fn share(h: &Harness, key: &SecretKey, share_id: Value, addresses: Vec<String>, password: Value) -> (Ws, String) {
    let mut ws = connect(h.addr).await;
    assert_eq!(authenticate(&mut ws, key, &h.host).await["type"], "welcome");
    send(
        &mut ws,
        json!({
            "type": "register",
            "share_id": share_id,
            "addresses": addresses,
            "files": [{"id": FILE_ID, "name": FILE_NAME, "size": FILE_SIZE}],
            "password": password,
        }),
    )
    .await;
    let reply = recv(&mut ws).await;
    assert_eq!(reply["type"], "registered", "risposta: {reply}");
    let code = reply["share_id"].as_str().unwrap().to_string();
    (ws, code)
}

async fn get(app: &Router, uri: &str, headers: &[(&str, String)]) -> Response {
    let mut req = Request::builder().uri(uri);
    for (name, value) in headers {
        req = req.header(*name, value);
    }
    app.clone().oneshot(req.body(Body::empty()).unwrap()).await.unwrap()
}

async fn post_auth(app: &Router, code: &str, password: &str) -> Response {
    let req = Request::builder()
        .method("POST")
        .uri(format!("/t/{code}/auth"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({"password": password}).to_string()))
        .unwrap();
    app.clone().oneshot(req).await.unwrap()
}

async fn body_text(resp: Response) -> String {
    let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// Cookie `dl=...` ricevuto con l'autenticazione riuscita, nella forma da inviare.
async fn login(app: &Router, code: &str, password: &str) -> String {
    let resp = post_auth(app, code, password).await;
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    let cookie = resp.headers()[header::SET_COOKIE].to_str().unwrap();
    cookie.split(';').next().unwrap().to_string()
}

// ---------------------------------------------------------------- @hello / @prova

#[tokio::test]
async fn hello_buono_ottiene_welcome_e_firma_sbagliata_chiude() {
    let h = harness().await;
    let key = new_key();

    let mut ws = connect(h.addr).await;
    let welcome = authenticate(&mut ws, &key, &h.host).await;
    assert_eq!(welcome["type"], "welcome");
    let token = welcome["derp_token"].as_str().unwrap();
    assert!(crate::token::token_born(&h.gateway.public(), &key.public(), token).is_some());

    // Firma calcolata con un'altra chiave: il server deve rifiutare.
    let mut ws = connect(h.addr).await;
    let other = new_key();
    let challenge = recv(&mut ws).await;
    let nonce = challenge["nonce"].as_str().unwrap().to_string();
    let sig = sign_hello(&other, &h.host, &nonce);
    send(
        &mut ws,
        json!({"type": "hello", "v": VERSION, "node_id": key.public().to_string(), "sig": sig}),
    )
    .await;
    let err = recv(&mut ws).await;
    assert_eq!(err["type"], "error");
    assert_eq!(err["code"], "auth_failed");
    expect_closed(&mut ws).await;
}

#[tokio::test]
async fn hello_versione_sbagliata_chiude_con_unsupported_version() {
    let h = harness().await;
    let key = new_key();
    let mut ws = connect(h.addr).await;
    let challenge = recv(&mut ws).await;
    let nonce = challenge["nonce"].as_str().unwrap().to_string();
    let sig = sign_hello(&key, &h.host, &nonce);
    send(
        &mut ws,
        json!({"type": "hello", "v": 1, "node_id": key.public().to_string(), "sig": sig}),
    )
    .await;
    let err = recv(&mut ws).await;
    assert_eq!(err["type"], "error");
    assert_eq!(err["code"], "unsupported_version");
    expect_closed(&mut ws).await;
}

#[tokio::test]
async fn json_ignoto_dopo_welcome_risponde_invalid_message() {
    let h = harness().await;
    let key = new_key();
    let mut ws = connect(h.addr).await;
    assert_eq!(authenticate(&mut ws, &key, &h.host).await["type"], "welcome");

    send(&mut ws, json!({"type": "non_esiste"})).await;
    let err = recv(&mut ws).await;
    assert_eq!(err["type"], "error");
    assert_eq!(err["code"], "invalid_message");

    // La connessione resta viva: `unregister` senza condivisione risponde no_share.
    send(&mut ws, json!({"type": "unregister"})).await;
    let reply = recv(&mut ws).await;
    assert_eq!(reply["code"], "no_share");
}

#[tokio::test]
async fn ping_prima_di_hello_non_impedisce_welcome() {
    let h = harness().await;
    let key = new_key();
    let mut ws = connect(h.addr).await;
    let challenge = recv(&mut ws).await;
    assert_eq!(challenge["type"], "challenge");
    ws.send(Message::Ping(Vec::new())).await.unwrap();
    let nonce = challenge["nonce"].as_str().unwrap().to_string();
    let sig = sign_hello(&key, &h.host, &nonce);
    send(
        &mut ws,
        json!({"type": "hello", "v": VERSION, "node_id": key.public().to_string(), "sig": sig}),
    )
    .await;
    assert_eq!(recv(&mut ws).await["type"], "welcome");
}

// ---------------------------------------------------------------- @rotte / sessioni

#[tokio::test]
async fn register_e_resolve_tra_connessioni_e_codice_stabile() {
    let h = harness().await;
    let sender = new_key();
    let reader = new_key();
    let (mut sender_ws, code) = share(&h, &sender, Value::Null, vec![], Value::Null).await;

    // Risoluzione da un'altra connessione con chiave diversa.
    let mut reader_ws = connect(h.addr).await;
    assert_eq!(authenticate(&mut reader_ws, &reader, &h.host).await["type"], "welcome");
    send(&mut reader_ws, json!({"type": "resolve", "share_id": code, "password": null})).await;
    let session = recv(&mut reader_ws).await;
    assert_eq!(session["type"], "resolved", "risposta: {session}");
    assert_eq!(session["share_id"], code);
    assert_eq!(session["node_id"], sender.public().to_string());

    // Il mittente cade: la sessione resta risolvibile.
    let _ = sender_ws.close(None).await;
    drop(sender_ws);
    tokio::time::sleep(Duration::from_millis(100)).await;
    send(&mut reader_ws, json!({"type": "resolve", "share_id": code, "password": null})).await;
    assert_eq!(recv(&mut reader_ws).await["type"], "resolved");

    // Stessa chiave e stesso share_id: stesso codice.
    let (_ws, again) = share(&h, &sender, json!(code), vec![], Value::Null).await;
    assert_eq!(again, code);

    // Register senza share_id: codice nuovo, quello vecchio non vale più.
    let (_ws, fresh) = share(&h, &sender, Value::Null, vec![], Value::Null).await;
    assert_ne!(fresh, code);
    send(&mut reader_ws, json!({"type": "resolve", "share_id": code, "password": null})).await;
    let gone = recv(&mut reader_ws).await;
    assert_eq!(gone["type"], "error");
    assert_eq!(gone["code"], "gone");
}

#[tokio::test]
async fn undicesima_apertura_di_fila_dallo_stesso_ip_e_429() {
    let h = harness().await;
    // Chiudere subito non libera il limite: conta l'apertura.
    for _ in 0..10 {
        drop(connect(h.addr).await);
    }
    match connect_async(format!("ws://{}/ws", h.addr)).await {
        Err(tungstenite::Error::Http(resp)) => assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS),
        other => panic!("attesa HTTP 429, ottenuto {:?}", other.map(|_| ())),
    }
}

#[tokio::test]
async fn hello_conserva_la_nascita_del_token_e_rifiuta_un_nodo_bloccato() {
    async fn hello(h: &Harness, key: &SecretKey, token: Value) -> Value {
        let mut ws = connect(h.addr).await;
        let nonce = recv(&mut ws).await["nonce"].as_str().unwrap().to_string();
        let sig = sign_hello(key, &h.host, &nonce);
        send(&mut ws, json!({"type": "hello", "v": VERSION, "node_id": key.public().to_string(), "sig": sig, "token": token})).await;
        recv(&mut ws).await
    }
    let blocked = std::env::temp_dir().join(format!("dl-blocked-{}", new_key().public()));
    let h = harness_with(&["--blocked-file", blocked.to_str().unwrap()]).await;
    let key = new_key();

    // Il token ripresentato torna uguale: la nascita resta quella.
    let old = relay::derp_token(&h.gateway, &key.public(), 1000);
    assert_eq!(hello(&h, &key, json!(old)).await["derp_token"], old);
    // Quello di un altro nodo non vale: la nascita è adesso.
    let foreign = relay::derp_token(&h.gateway, &new_key().public(), 1000);
    let fresh = hello(&h, &key, json!(foreign)).await;
    let fresh = crate::token::token_born(&h.gateway.public(), &key.public(), fresh["derp_token"].as_str().unwrap());
    assert!(fresh.is_some_and(|born| born > 1000));

    std::fs::write(&blocked, format!("{}\n{}\n", new_key().public(), key.public())).unwrap();
    let refused = hello(&h, &key, Value::Null).await;
    assert_eq!((refused["type"].as_str(), refused["code"].as_str()), (Some("error"), Some("auth_failed")));
    assert_eq!(hello(&h, &new_key(), Value::Null).await["type"], "welcome");
    let _ = std::fs::remove_file(&blocked);
}

// ---------------------------------------------------------------- @derp

#[tokio::test]
async fn derp_ammette_solo_chi_ha_il_token_e_il_gateway() {
    let gateway = new_key();
    let blocked = std::env::temp_dir().join(format!("dl-blocked-{}", gateway.public()));
    let server = relay::start_relay(RelayParams {
        http_port: 0,
        dev_mode: true,
        accept_conn_limit: 100,
        client_rx_bytes: 0,
        quic_enabled: false,
        quic_port: 0,
        tls_cert: None,
        tls_key: None,
        gateway: gateway.public(),
        blocked: blocked.clone(),
    })
    .await
    .unwrap();
    let addr = server.server.http_addr().expect("indirizzo HTTP del relay");
    let url: iroh::RelayUrl = format!("http://127.0.0.1:{}", addr.port()).parse().unwrap();

    async fn connect_as(url: iroh::RelayUrl, key: SecretKey, token: Option<String>) -> bool {
        // L'URL è http, ma dalla 1.x il client vuole comunque una configurazione TLS.
        let provider = iroh_relay::tls::default_provider();
        let tls = iroh_relay::tls::CaTlsConfig::embedded().client_config(provider).unwrap();
        let builder = iroh_relay::client::ClientBuilder::new(url, key, iroh::dns::DnsResolver::new());
        let builder = match token {
            Some(token) => builder.auth_token(token),
            None => builder,
        };
        builder.tls_client_config(tls).connect().await.is_ok()
    }

    let user = new_key();
    let token = relay::derp_token(&gateway, &user.public(), 0);
    assert!(!connect_as(url.clone(), user.clone(), None).await, "senza token");
    assert!(!connect_as(url.clone(), user.clone(), Some("zz".into())).await, "token malformato");
    let stolen = relay::derp_token(&gateway, &new_key().public(), 0);
    assert!(!connect_as(url.clone(), user.clone(), Some(stolen)).await, "token di un altro nodo");
    let forged = relay::derp_token(&user, &user.public(), 0);
    assert!(!connect_as(url.clone(), user.clone(), Some(forged)).await, "token firmato da un'altra chiave");
    assert!(connect_as(url.clone(), user.clone(), Some(token.clone())).await, "token giusto");
    std::fs::write(&blocked, user.public().to_string()).unwrap();
    assert!(!connect_as(url.clone(), user, Some(token)).await, "nodo bloccato");
    let _ = std::fs::remove_file(&blocked);

    assert!(connect_as(url, gateway, None).await, "chiave del gateway");
}

// ---------------------------------------------------------------- @tipi / browser

#[tokio::test]
async fn pagina_di_condivisione_con_password_e_cookie() {
    let h = harness().await;
    let sender = new_key();
    let (_ws, code) = share(&h, &sender, Value::Null, vec![], json!("pw-giusta")).await;
    let page = format!("/t/{code}");

    // Senza cookie: modulo password, nessun nome del file.
    let resp = get(&h.app, &page, &[]).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let html = body_text(resp).await;
    assert!(html.contains("password"));
    assert!(!html.contains(FILE_NAME));

    // Password sbagliata.
    let resp = post_auth(&h.app, &code, "sbagliata").await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(body_text(resp).await, r#"{"code":"wrong_password"}"#);

    // Password giusta: cookie di sessione.
    let resp = post_auth(&h.app, &code, "pw-giusta").await;
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    let cookie = resp.headers()[header::SET_COOKIE].to_str().unwrap().to_string();
    assert!(cookie.starts_with("dl="));
    assert!(cookie.contains(&format!("Path=/t/{code}")));
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("Secure"));
    assert!(cookie.contains("SameSite=Lax"));
    assert!(cookie.contains("Max-Age=3600"));

    // Con cookie: la pagina elenca il file.
    let token = cookie.split(';').next().unwrap().to_string();
    let resp = get(&h.app, &page, &[("cookie", token)]).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let html = body_text(resp).await;
    assert!(html.contains(&format!("/t/{code}/f/{FILE_ID}")));

    // Codice in minuscolo: redirect al maiuscolo.
    let resp = get(&h.app, &format!("/t/{}", code.to_lowercase()), &[]).await;
    assert_eq!(resp.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(resp.headers()[header::LOCATION], format!("/t/{code}"));

    // Codice ignoto.
    let resp = get(&h.app, "/t/ZZZZZZ", &[]).await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

// ---------------------------------------------------------------- @stream / @download

/// Mittente di test: serve `FILE_SIZE` byte deterministici sull'ALPN dello stream.
/// Legge la richiesta nel formato di @stream: `[u8 len][id][u64 BE offset][u64 BE end]`.
async fn sender_endpoint(key: SecretKey) -> (iroh::Endpoint, Vec<u8>) {
    let data: Vec<u8> = (0..FILE_SIZE).map(|i| (i % 251) as u8).collect();
    let endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .secret_key(key)
        .alpns(vec![droplink_proto::stream::ALPN.to_vec()])
        .bind()
        .await
        .unwrap();
    let serving = endpoint.clone();
    let body = data.clone();
    tokio::spawn(async move {
        while let Some(incoming) = serving.accept().await {
            let body = body.clone();
            tokio::spawn(async move {
                let Ok(conn) = incoming.await else { return };
                let Ok((mut send, mut recv)) = conn.accept_bi().await else { return };
                let request = recv.read_to_end(4096).await.unwrap();
                let id_len = request[0] as usize;
                assert_eq!(&request[1..1 + id_len], FILE_ID.as_bytes());
                let fixed = 1 + id_len;
                let offset = u64::from_be_bytes(request[fixed..fixed + 8].try_into().unwrap()) as usize;
                let end = u64::from_be_bytes(request[fixed + 8..fixed + 16].try_into().unwrap());
                let end = if end == droplink_proto::stream::END_OPEN {
                    body.len()
                } else {
                    (end as usize).min(body.len())
                };
                // Intestazione: stato Ok (0) e dimensione del file.
                let mut header = [0u8; droplink_proto::stream::HEADER_LEN];
                header[1..].copy_from_slice(&(body.len() as u64).to_be_bytes());
                send.write_all(&header).await.unwrap();
                send.write_all(&body[offset..end]).await.unwrap();
                send.finish().unwrap();
                tokio::time::sleep(Duration::from_millis(500)).await;
            });
        }
    });
    (endpoint, data)
}

#[tokio::test]
async fn download_dal_mittente_con_password_range_e_revoca() {
    let h = harness().await;
    let sender_key = new_key();
    let (sender, data) = sender_endpoint(sender_key.clone()).await;
    let port = sender.bound_sockets()[0].port();
    let addresses = vec![format!("127.0.0.1:{port}")];

    let (mut ws, code) = share(&h, &sender_key, Value::Null, addresses, json!("pw")).await;
    let cookie = login(&h.app, &code, "pw").await;
    let file = format!("/t/{code}/f/{FILE_ID}");

    // Senza cookie: password richiesta.
    let resp = get(&h.app, &file, &[]).await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(body_text(resp).await, r#"{"code":"password_required"}"#);

    // Con cookie: file intero, byte uguali.
    let resp = get(&h.app, &file, &[("cookie", cookie.clone())]).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    assert_eq!(bytes.as_ref(), data.as_slice());

    // Range parziale.
    let resp = get(
        &h.app,
        &file,
        &[("cookie", cookie.clone()), ("range", "bytes=10-19".to_string())],
    )
    .await;
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(resp.headers()[header::CONTENT_RANGE], format!("bytes 10-19/{FILE_SIZE}"));
    let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    assert_eq!(bytes.as_ref(), &data[10..20]);

    // Range oltre la fine.
    let resp = get(
        &h.app,
        &file,
        &[("cookie", cookie.clone()), ("range", "bytes=5000-".to_string())],
    )
    .await;
    assert_eq!(resp.status(), StatusCode::RANGE_NOT_SATISFIABLE);

    // Id ignoto.
    let resp = get(&h.app, &format!("/t/{code}/f/nope"), &[("cookie", cookie.clone())]).await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    // Dopo unregister: gone.
    send(&mut ws, json!({"type": "unregister"})).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let resp = get(&h.app, &file, &[("cookie", cookie)]).await;
    assert_eq!(resp.status(), StatusCode::GONE);
}
