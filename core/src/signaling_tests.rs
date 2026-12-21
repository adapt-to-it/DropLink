use super::*;

use std::path::PathBuf;

/// File del token che non esiste e non si può scrivere: il test non tocca il disco.
fn no_token() -> &'static Path {
    Path::new("")
}
use std::sync::{Arc, Mutex};
use std::time::Duration;

use droplink_proto::{hello_message, ClientMsg, ErrorCode, RelayMsg, Session, VERSION};
use futures_util::{SinkExt, StreamExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

use crate::remote::{RemoteClient, RemoteConnectionState};
use crate::state::{CoreState, SharedState};
use crate::types::CoreConfig;

/// Stato del relay finto, condiviso tra le connessioni.
#[derive(Default)]
struct Shared {
    /// Eventi in ordine: "derp" per una richiesta che non è `/ws`, "welcome" per ogni ammissione.
    log: Mutex<Vec<String>>,
    /// Tutti i messaggi del client dopo `hello`, in ordine.
    received: Mutex<Vec<ClientMsg>>,
    hello_error: Mutex<Option<ErrorCode>>,
    register_error: Mutex<Option<ErrorCode>>,
    /// Lo share corrente: il relay ne tiene uno solo.
    share: Mutex<Option<Share>>,
    codes: Mutex<u32>,
}

struct Share {
    code: String,
    node_id: String,
    password: Option<String>,
}

/// Relay finto su 127.0.0.1, con `/ws` e un percorso `derp` che non fa altro.
struct FakeRelay {
    base: String,
    host: String,
    shared: Arc<Shared>,
    drop_tx: broadcast::Sender<()>,
}

impl FakeRelay {
    async fn start(welcome_delay: Duration) -> FakeRelay {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let host = format!("127.0.0.1:{port}");
        let shared = Arc::new(Shared::default());
        let (drop_tx, _) = broadcast::channel(16);
        let relay = FakeRelay {
            base: format!("http://{host}"),
            host: host.clone(),
            shared: shared.clone(),
            drop_tx: drop_tx.clone(),
        };
        tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                tokio::spawn(serve(sock, host.clone(), welcome_delay, shared.clone(), drop_tx.subscribe()));
            }
        });
        relay
    }

    fn log(&self) -> Vec<String> {
        self.shared.log.lock().unwrap().clone()
    }

    fn received(&self) -> Vec<ClientMsg> {
        self.shared.received.lock().unwrap().clone()
    }

    fn set_hello_error(&self, code: Option<ErrorCode>) {
        *self.shared.hello_error.lock().unwrap() = code;
    }

    fn set_register_error(&self, code: Option<ErrorCode>) {
        *self.shared.register_error.lock().unwrap() = code;
    }

    /// Chiude tutte le connessioni `/ws` aperte.
    fn drop_connections(&self) {
        let _ = self.drop_tx.send(());
    }
}

/// Solo i `register` ricevuti, in ordine.
fn registers(relay: &FakeRelay) -> Vec<ClientMsg> {
    relay.received().into_iter().filter(|m| matches!(m, ClientMsg::Register { .. })).collect()
}

/// Path della prima riga HTTP, senza consumare i byte.
async fn request_path(sock: &TcpStream) -> Option<String> {
    let mut buf = [0u8; 1024];
    for _ in 0..200 {
        let n = sock.peek(&mut buf).await.ok()?;
        if n == 0 {
            return None;
        }
        if let Some(end) = buf[..n].iter().position(|&b| b == b'\n') {
            let line = String::from_utf8_lossy(&buf[..end]).into_owned();
            return line.split_whitespace().nth(1).map(str::to_string);
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    None
}

async fn serve(
    sock: TcpStream,
    host: String,
    welcome_delay: Duration,
    shared: Arc<Shared>,
    mut kill: broadcast::Receiver<()>,
) {
    if request_path(&sock).await.as_deref() != Some("/ws") {
        shared.log.lock().unwrap().push("derp".into());
        return;
    }
    let Ok(mut ws) = tokio_tungstenite::accept_async(sock).await else {
        return;
    };
    tokio::select! {
        _ = kill.recv() => {}
        _ = session(&mut ws, &host, welcome_delay, &shared) => {}
    }
}

async fn session(ws: &mut WebSocketStream<TcpStream>, host: &str, welcome_delay: Duration, shared: &Shared) {
    let nonce = hex::encode(rand::random::<[u8; 32]>());
    reply(ws, &RelayMsg::Challenge { v: VERSION, nonce: nonce.clone() }).await;
    let Some(ClientMsg::Hello { v, node_id, sig, token }) = next_msg(ws).await else {
        return;
    };
    let hello_error = *shared.hello_error.lock().unwrap();
    if let Some(code) = hello_error {
        return reply(ws, &RelayMsg::Error { code, message: None }).await;
    }
    if v != VERSION {
        return reply(ws, &RelayMsg::Error { code: ErrorCode::UnsupportedVersion, message: None }).await;
    }
    if !verify_hello(host, &nonce, &node_id, &sig) {
        return reply(ws, &RelayMsg::Error { code: ErrorCode::AuthFailed, message: None }).await;
    }
    tokio::time::sleep(welcome_delay).await;
    if let Some(token) = token {
        shared.log.lock().unwrap().push(format!("token:{token}"));
    }
    shared.log.lock().unwrap().push("welcome".into());
    reply(ws, &RelayMsg::Welcome { derp_token: "t".into() }).await;

    while let Some(msg) = next_msg(ws).await {
        shared.received.lock().unwrap().push(msg.clone());
        match &msg {
            ClientMsg::Register { share_id, password, .. } => {
                let register_error = *shared.register_error.lock().unwrap();
                if let Some(code) = register_error {
                    reply(ws, &RelayMsg::Error { code, message: None }).await;
                    continue;
                }
                let code = {
                    let mut share = shared.share.lock().unwrap();
                    let code = match (share.as_ref(), share_id) {
                        (Some(s), Some(id)) if &s.code == id => s.code.clone(),
                        _ => new_code(shared),
                    };
                    *share = Some(Share { code: code.clone(), node_id: node_id.clone(), password: password.clone() });
                    code
                };
                let share_url = format!("http://{host}/t/{code}");
                reply(ws, &RelayMsg::Registered { share_id: code, share_url }).await;
            }
            ClientMsg::Resolve { share_id, password } => {
                let answer = {
                    let share = shared.share.lock().unwrap();
                    match share.as_ref() {
                        Some(s) if &s.code == share_id => match (&s.password, password) {
                            (Some(_), None) => RelayMsg::Error { code: ErrorCode::PasswordRequired, message: None },
                            (Some(want), Some(given)) if want != given => {
                                RelayMsg::Error { code: ErrorCode::WrongPassword, message: None }
                            }
                            _ => RelayMsg::Resolved(Session {
                                share_id: s.code.clone(),
                                node_id: s.node_id.clone(),
                                addresses: vec![],
                                files: vec![],
                            }),
                        },
                        _ => RelayMsg::Error { code: ErrorCode::NotFound, message: None },
                    }
                };
                reply(ws, &answer).await;
            }
            ClientMsg::Unregister => {
                *shared.share.lock().unwrap() = None;
            }
            ClientMsg::Hello { .. } => {}
        }
    }
}

/// Prossimo messaggio del client; `None` se chiude o non è un messaggio valido.
async fn next_msg(ws: &mut WebSocketStream<TcpStream>) -> Option<ClientMsg> {
    loop {
        match ws.next().await? {
            Ok(Message::Text(text)) => return serde_json::from_str(&text).ok(),
            Ok(Message::Close(_)) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

async fn reply(ws: &mut WebSocketStream<TcpStream>, msg: &RelayMsg) {
    let text = serde_json::to_string(msg).unwrap();
    let _ = ws.send(Message::Text(text)).await;
}

/// Codice nuovo: AAAAA1, AAAAA2, ...
fn new_code(shared: &Shared) -> String {
    let mut n = shared.codes.lock().unwrap();
    *n += 1;
    format!("AAAAA{}", *n)
}

fn verify_hello(host: &str, nonce: &str, node_id: &str, sig: &str) -> bool {
    let Ok(key) = node_id.parse::<iroh::PublicKey>() else {
        return false;
    };
    let Ok(bytes) = hex::decode(sig) else {
        return false;
    };
    let Ok(bytes) = <[u8; 64]>::try_from(bytes.as_slice()) else {
        return false;
    };
    let sig = iroh::Signature::from_bytes(&bytes);
    key.verify(hello_message(host, nonce).as_bytes(), &sig).is_ok()
}

/// Aspetta che `cond` sia vera, al massimo `secs` secondi.
async fn wait_for(secs: u64, cond: impl Fn() -> bool) -> bool {
    tokio::time::timeout(Duration::from_secs(secs), async {
        while !cond() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .is_ok()
}

/// Pubblica uno share con una connessione a mano, per i test di `resolve`.
async fn publish(base: &str, key: &SecretKey, password: Option<&str>) -> (Ws, String) {
    let (mut ws, _) = admit(base, key, no_token()).await.unwrap();
    let register = ClientMsg::Register {
        share_id: None,
        addresses: vec![],
        files: vec![],
        password: password.map(str::to_string),
    };
    send(&mut ws, &register).await.unwrap();
    match recv(&mut ws).await.unwrap() {
        RelayMsg::Registered { share_id, .. } => (ws, share_id),
        other => panic!("risposta inattesa: {other:?}"),
    }
}

fn code_of<T>(r: Result<T, RelayError>) -> &'static str {
    match r {
        Ok(_) => panic!("doveva fallire"),
        Err(e) => e.code(),
    }
}

fn new_key() -> SecretKey {
    SecretKey::generate()
}

fn new_state() -> SharedState {
    Arc::new(tokio::sync::RwLock::new(CoreState::new(CoreConfig::default())))
}

#[test]
fn hello_matches_vector() {
    let case: serde_json::Value =
        serde_json::from_str(include_str!("../../web-server/proto/vectors/hello.json")).unwrap();
    let seed = hex::decode(case["seed"].as_str().unwrap()).unwrap();
    let key = SecretKey::from_bytes(&<[u8; 32]>::try_from(seed.as_slice()).unwrap());
    let expected = ClientMsg::Hello {
        v: VERSION,
        node_id: case["node_id"].as_str().unwrap().into(),
        sig: case["sig"].as_str().unwrap().into(),
        token: None,
    };
    let got = hello(case["host"].as_str().unwrap(), case["nonce"].as_str().unwrap(), &key, None);
    assert_eq!(got, expected);
}

#[tokio::test(flavor = "multi_thread")]
async fn admit_checks_relay_verdict() {
    let relay = FakeRelay::start(Duration::ZERO).await;
    let key = new_key();
    assert!(admit(&relay.base, &key, no_token()).await.is_ok());

    relay.set_hello_error(Some(ErrorCode::AuthFailed));
    assert_eq!(code_of(admit(&relay.base, &key, no_token()).await), "connection");
    relay.set_hello_error(Some(ErrorCode::UnsupportedVersion));
    assert_eq!(code_of(admit(&relay.base, &key, no_token()).await), "unsupported_version");
    relay.set_hello_error(None);

    // Hello firmato per un altro host: il relay lo rifiuta.
    let mut ws: Ws = tokio_tungstenite::connect_async(format!("ws://{}/ws", relay.host))
        .await
        .unwrap()
        .0;
    let RelayMsg::Challenge { nonce, .. } = recv(&mut ws).await.unwrap() else {
        panic!("challenge atteso");
    };
    send(&mut ws, &hello("other.example:1", &nonce, &key, None)).await.unwrap();
    assert!(matches!(recv(&mut ws).await, Err(RelayError::Refused(ErrorCode::AuthFailed))));
}

#[tokio::test(flavor = "multi_thread")]
async fn resolve_checks_code_password_and_node() {
    let relay = FakeRelay::start(Duration::ZERO).await;
    let owner = new_key();
    let owner_id = owner.public().to_string();
    let guest = new_key();
    let guest_id = guest.public().to_string();

    let (_open_ws, open) = publish(&relay.base, &owner, None).await;
    assert_eq!(code_of(resolve(None, &relay.base, &guest, no_token(), "ZZZZZ9", None, None).await), "not_found");
    assert_eq!(
        code_of(resolve(None, &relay.base, &guest, no_token(), &open, Some(&guest_id), None).await),
        "sender_mismatch"
    );
    assert!(resolve(None, &relay.base, &guest, no_token(), &open, Some(&owner_id), None).await.is_ok());

    // Il relay tiene un solo share: il secondo sostituisce il primo.
    let (_locked_ws, locked) = publish(&relay.base, &owner, Some("pw")).await;
    assert_eq!(
        code_of(resolve(None, &relay.base, &guest, no_token(), &locked, Some(&owner_id), None).await),
        "password_required"
    );
    assert_eq!(
        code_of(resolve(None, &relay.base, &guest, no_token(), &locked, Some(&owner_id), Some("nope")).await),
        "wrong_password"
    );
    assert!(resolve(None, &relay.base, &guest, no_token(), &locked, Some(&owner_id), Some("pw")).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn admit_saves_the_token_and_presents_it_again() {
    let relay = FakeRelay::start(Duration::ZERO).await;
    let file = std::env::temp_dir().join(format!("dl-token-{}", new_key().public()));
    admit(&relay.base, &new_key(), &file).await.unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "t");
    assert!(!relay.log().iter().any(|e| e == "token:t"));
    admit(&relay.base, &new_key(), &file).await.unwrap();
    assert!(relay.log().iter().any(|e| e == "token:t"));
    let _ = std::fs::remove_file(&file);
}

#[test]
fn relay_token_path_keeps_separators_out_of_the_name() {
    let path = crate::remote::relay_token_path(std::path::Path::new("d"), "http://a\\..\\x:8080/t/ABC");
    assert_eq!(path, std::path::Path::new("d/relay_token_a_.._x_8080"));
}

#[tokio::test(flavor = "multi_thread")]
async fn new_waits_for_welcome_before_derp() {
    let relay = FakeRelay::start(Duration::from_millis(400)).await;
    let mut client = RemoteClient::new(&relay.base, new_key(), no_token().into()).await.unwrap();
    assert!(wait_for(15, || relay.log().iter().any(|e| e == "derp")).await);
    assert_eq!(relay.log()[0].as_str(), "welcome");
    client.stop_sharing().await.unwrap();

    let relay = FakeRelay::start(Duration::ZERO).await;
    relay.set_hello_error(Some(ErrorCode::AuthFailed));
    assert_eq!(RemoteClient::new(&relay.base, new_key(), no_token().into()).await.err(), Some("connection"));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!relay.log().iter().any(|e| e == "derp"));
}

#[tokio::test(flavor = "multi_thread")]
async fn register_and_republish() {
    let relay = FakeRelay::start(Duration::ZERO).await;
    let state = new_state();
    let mut client = RemoteClient::new(&relay.base, new_key(), no_token().into()).await.unwrap();
    client.start_sharing(&[(PathBuf::from("/nonexistent/droplink-test.bin"), "test.bin".into(), 3, None)], None);

    let (code, url) = client.register(state.clone()).await.unwrap();
    assert_eq!(url, format!("{}/t/{code}#{}", relay.base, client.node_id()));
    assert!(matches!(registers(&relay).first(), Some(ClientMsg::Register { share_id: None, .. })));

    let rx = client.republish().await.unwrap();
    assert!(tokio::time::timeout(Duration::from_secs(5), rx).await.unwrap().unwrap());
    assert!(matches!(
        registers(&relay).last(),
        Some(ClientMsg::Register { share_id: Some(id), .. }) if *id == code
    ));

    let rx = client.publish_password(Some("pw".into())).await.unwrap();
    assert!(tokio::time::timeout(Duration::from_secs(5), rx).await.unwrap().unwrap());
    assert!(matches!(
        registers(&relay).last(),
        Some(ClientMsg::Register { password: Some(p), .. }) if p == "pw"
    ));

    relay.set_register_error(Some(ErrorCode::RelayBusy));
    let rx = client.republish().await.unwrap();
    assert!(!tokio::time::timeout(Duration::from_secs(5), rx).await.unwrap().unwrap());
    relay.set_register_error(None);

    client.stop_sharing().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn reconnects_with_same_share_id() {
    let relay = FakeRelay::start(Duration::ZERO).await;
    let state = new_state();
    let mut client = RemoteClient::new(&relay.base, new_key(), no_token().into()).await.unwrap();
    client.start_sharing(&[(PathBuf::from("/nonexistent/droplink-test.bin"), "test.bin".into(), 3, None)], None);
    let (code, _) = client.register(state.clone()).await.unwrap();
    state.write().await.remote = Some(client);

    relay.drop_connections();
    assert!(wait_for(15, || registers(&relay).len() >= 2).await);
    assert!(matches!(
        registers(&relay).last(),
        Some(ClientMsg::Register { share_id: Some(id), .. }) if *id == code
    ));

    let active = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Some(c) = state.read().await.remote.as_ref() {
                if *c.connection_state().lock().unwrap() == RemoteConnectionState::Active {
                    return;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(active.is_ok());

    let mut client = state.write().await.remote.take().unwrap();
    client.stop_sharing().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_sharing_unregisters() {
    let relay = FakeRelay::start(Duration::ZERO).await;
    let state = new_state();
    let mut client = RemoteClient::new(&relay.base, new_key(), no_token().into()).await.unwrap();
    client.start_sharing(&[(PathBuf::from("/nonexistent/droplink-test.bin"), "test.bin".into(), 3, None)], None);
    client.register(state).await.unwrap();

    client.stop_sharing().await.unwrap();
    assert!(
        wait_for(5, || relay.received().iter().any(|m| matches!(m, ClientMsg::Unregister))).await
    );
}
