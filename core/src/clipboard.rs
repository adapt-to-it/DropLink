//! Appunti condivisi tra dispositivi abbinati: abbinamento, elenco dei dispositivi, invio e ricezione.
//! Il contenuto degli appunti non va mai nei log. Lettura e scrittura degli appunti stanno nelle app.
//!
//! Abbinamento, su un solo stream (A avvia, B riceve):
//!   A→B `{name, commit}`, B→A `{name, nonce}`, A→B `{nonce}`, poi i due `{accept}`.
//! `commit` è lo sha256 del nonce di A: chi si mette in mezzo sceglie i suoi nonce prima di conoscere
//! quelli veri. Può però scoprire il codice e interrompere: per questo ogni apertura della modalità
//! abbinamento vale un solo tentativo in arrivo (`take_pairing`). Il codice copre le impronte viste
//! dal TLS, mai quelle dichiarate nei messaggi.

use std::future::Future;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use quinn::{Connection, RecvStream, SendStream};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::oneshot;
use tokio::time::timeout;

use crate::cert::client_fingerprint;
use crate::event_bus::{emit, DropLinkEvent};
use crate::quic::{read_metadata, read_response, write_frame, write_header, write_response, OP_CLIPBOARD, OP_PAIR};
use crate::state::{get_quic_transport, get_runtime, get_state};

/// Oltre questa dimensione il contenuto non parte e non si accetta.
pub const MAX_BYTES: usize = 10 * 1024 * 1024;

const STEP: Duration = Duration::from_secs(10);
const ANSWER: Duration = Duration::from_secs(60);
const BODY: Duration = Duration::from_secs(30);
const CLOSING: Duration = Duration::from_secs(2);
/// Per quanto l'ultima copia resta disponibile a un telefono che era sospeso quando è partita.
const KEEP: Duration = Duration::from_secs(120);
/// Per quanto `pull` aspetta che i dispositivi abbinati ricompaiano in rete, in secondi.
const PULL_WAIT: u32 = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Clip {
    Text(String),
    Png(Vec<u8>),
}

impl Clip {
    fn parts(&self) -> (&'static str, &[u8]) {
        match self {
            Clip::Text(t) => ("text", t.as_bytes()),
            Clip::Png(b) => ("png", b),
        }
    }

    fn hash(&self) -> [u8; 32] {
        let (kind, bytes) = self.parts();
        Sha256::new().chain_update(kind).chain_update([0]).chain_update(bytes).finalize().into()
    }
}

// ─── Stato ─────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Device {
    id: String,
    name: String,
    enabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Store {
    enabled: bool,
    devices: Vec<Device>,
}

impl Store {
    fn load(path: &Path) -> Self {
        std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(self)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    fn add(&mut self, id: &str, name: &str) {
        self.devices.retain(|d| d.id != id);
        self.devices.push(Device { id: id.into(), name: name.into(), enabled: true });
    }
}

type Handler = Box<dyn Fn(Clip) + Send + Sync>;

/// Abbinamento in corso. `view` c'è da quando il codice è visibile.
struct Slot {
    view: Option<(String, String)>,
    answer: Option<oneshot::Sender<bool>>,
}

static HANDLER: OnceLock<Handler> = OnceLock::new();
static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
static PAIRING_MODE: AtomicBool = AtomicBool::new(false);
static SLOT: Mutex<Option<Slot>> = Mutex::new(None);
static LAST_RECEIVED: Mutex<Option<[u8; 32]>> = Mutex::new(None);
static LAST_COPY: Mutex<Option<(Instant, Arc<Clip>)>> = Mutex::new(None);
static SENDING: Mutex<Vec<tokio::task::JoinHandle<()>>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn store_path() -> std::path::PathBuf {
    crate::remote::droplink_data_dir().join("clipboard.json")
}

fn store() -> MutexGuard<'static, Store> {
    lock(STORE.get_or_init(|| Mutex::new(Store::load(&store_path()))))
}

fn update(change: impl FnOnce(&mut Store)) {
    let mut s = store();
    change(&mut s);
    if let Err(e) = s.save(&store_path()) {
        tracing::warn!("[CLIPBOARD] Salvataggio non riuscito: {}", e);
    }
}

/// Registra chi scrive negli appunti di sistema. Senza, il dispositivo non si abbina e non riceve.
pub fn on_receive(handler: impl Fn(Clip) + Send + Sync + 'static) {
    let _ = HANDLER.set(Box::new(handler));
}

/// `{enabled, pairing: null | {code, name}, devices: [{id, name, enabled}], nearby: [{ip, port, name}]}`.
/// `id` è l'impronta del certificato; `nearby` sono i vicini non ancora abbinati.
pub fn state() -> Value {
    let s = store().clone();
    let pairing = lock(&SLOT).as_ref().and_then(|p| p.view.clone()).map(|(code, name)| json!({ "code": code, "name": name }));
    let mut near = crate::peer_manager::peers();
    near.retain(|p| !p.cert_fingerprint.is_empty() && !s.devices.iter().any(|d| d.id == p.cert_fingerprint));
    near.sort_by(|a, b| (&a.display_name, &a.ip).cmp(&(&b.display_name, &b.ip)));
    let nearby: Vec<Value> = near.iter().map(|p| json!({ "ip": p.ip, "port": p.port, "name": p.display_name })).collect();
    json!({ "enabled": s.enabled, "pairing": pairing, "devices": s.devices, "nearby": nearby })
}

pub fn set_enabled(on: bool) {
    *lock(&LAST_COPY) = None;
    update(|s| s.enabled = on);
}

pub fn set_device_enabled(id: &str, on: bool) {
    update(|s| s.devices.iter_mut().filter(|d| d.id == id).for_each(|d| d.enabled = on));
}

pub fn unpair(id: &str) {
    update(|s| s.devices.retain(|d| d.id != id));
}

/// Acceso con la scheda Appunti aperta: fuori di lì un vicino non può proporre l'abbinamento.
/// Vale un solo tentativo in arrivo, poi va riacceso da un gesto dell'utente.
/// Spegnerlo rifiuta l'abbinamento in corso a cui non si è ancora risposto.
pub fn set_pairing_mode(on: bool) {
    PAIRING_MODE.store(on, Ordering::Relaxed);
    if !on {
        if let Some(tx) = lock(&SLOT).as_mut().and_then(|s| s.answer.take()) {
            let _ = tx.send(false);
        }
    }
}

// ─── Abbinamento ───────────────────────────────────────────────

/// Occupa l'unico posto per l'abbinamento e lo libera con Drop.
struct PairGuard;

impl PairGuard {
    fn acquire() -> Option<(Self, oneshot::Receiver<bool>)> {
        let mut slot = lock(&SLOT);
        if slot.is_some() {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        *slot = Some(Slot { view: None, answer: Some(tx) });
        Some((PairGuard, rx))
    }
}

impl Drop for PairGuard {
    fn drop(&mut self) {
        *lock(&SLOT) = None;
    }
}

/// Posto per un tentativo in arrivo. Consuma la modalità abbinamento prima di rispondere: chi
/// interrompe dopo aver visto il nostro nonce non può riprovare finché i codici non coincidono.
fn take_pairing() -> Result<(PairGuard, oneshot::Receiver<bool>), &'static str> {
    let place = PairGuard::acquire().ok_or("busy")?;
    if PAIRING_MODE.swap(false, Ordering::Relaxed) { Ok(place) } else { Err("not_ready") }
}

fn emit_pair(phase: &str, peer_name: &str, code: Option<&str>, error: Option<&str>) {
    emit(DropLinkEvent::ClipboardPairState {
        phase: phase.into(),
        peer_name: peer_name.into(),
        code: code.map(Into::into),
        error: error.map(Into::into),
    });
}

fn show_code(name: &str, code: &str) {
    if let Some(slot) = lock(&SLOT).as_mut() {
        slot.view = Some((code.into(), name.into()));
    }
    emit_pair("code", name, Some(code), None);
}

/// Salva l'esito, libera il posto e avvisa la UI.
fn finish_pair(guard: PairGuard, id: &str, result: Result<String, &'static str>) {
    let shown = lock(&SLOT).as_ref().and_then(|s| s.view.clone()).map(|(_, name)| name);
    if let Ok(name) = &result {
        update(|s| s.add(id, name));
    }
    drop(guard);
    match result {
        Ok(name) => emit_pair("done", &name, None, None),
        Err(e) => emit_pair("error", &shown.unwrap_or_default(), None, Some(e)),
    }
}

async fn local_name() -> String {
    get_state().read().await.config.display_name.clone()
}

fn clean_name(v: &Value) -> String {
    let name: String = v.as_str().unwrap_or_default().chars().filter(|c| !c.is_control()).take(64).collect();
    if name.trim().is_empty() { "DropLink".into() } else { name }
}

fn new_nonce() -> String {
    hex::encode(rand::random::<[u8; 32]>())
}

fn nonce_of(v: &Value) -> Option<String> {
    v["nonce"].as_str().filter(|n| n.len() == 64 && n.bytes().all(|b| b.is_ascii_hexdigit())).map(Into::into)
}

fn commit_of(nonce: &str) -> String {
    hex::encode(Sha256::digest(nonce))
}

/// 6 cifre dalle impronte e dai nonce: `a` è chi ha avviato.
fn pair_code(fp_a: &str, fp_b: &str, nonce_a: &str, nonce_b: &str) -> String {
    let h = Sha256::digest(format!("{fp_a}|{fp_b}|{nonce_a}|{nonce_b}"));
    let n = u64::from_be_bytes(h[..8].try_into().expect("8 byte"));
    format!("{:06}", n % 1_000_000)
}

/// Lato A. Ritorna il nome dell'altro dispositivo se entrambi confermano.
async fn initiate(
    send: &mut SendStream,
    recv: &mut RecvStream,
    (my_fp, peer_fp): (&str, &str),
    name: &str,
    on_code: impl FnOnce(&str, &str),
    answer: impl Future<Output = bool>,
) -> Result<String, &'static str> {
    let nonce = new_nonce();
    let hello = json!({ "name": name, "commit": commit_of(&nonce) });
    timeout(STEP, write_header(send, OP_PAIR, &hello)).await.map_err(|_| "timeout")?.map_err(|_| "unreachable")?;
    // Le app senza appunti condivisi chiudono lo stream senza rispondere.
    let reply = timeout(STEP, read_response(recv)).await.map_err(|_| "timeout")?.map_err(|_| "unsupported")?;
    match reply["error"].as_str() {
        Some("not_ready") => return Err("not_ready"),
        Some("busy") => return Err("busy"),
        Some(_) => return Err("rejected"),
        None => {}
    }
    let peer_nonce = nonce_of(&reply).ok_or("rejected")?;
    timeout(STEP, write_frame(send, &json!({ "nonce": nonce }))).await.map_err(|_| "timeout")?.map_err(|_| "rejected")?;
    let peer = clean_name(&reply["name"]);
    on_code(&peer, &pair_code(my_fp, peer_fp, &nonce, &peer_nonce));
    confirm(send, recv, answer).await?;
    Ok(peer)
}

/// Lato B, dopo aver letto `hello`. Ritorna il nome dell'altro dispositivo se entrambi confermano.
async fn respond(
    send: &mut SendStream,
    recv: &mut RecvStream,
    hello: &Value,
    (my_fp, peer_fp): (&str, &str),
    name: &str,
    on_code: impl FnOnce(&str, &str),
    answer: impl Future<Output = bool>,
) -> Result<String, &'static str> {
    let nonce = new_nonce();
    let reply = json!({ "name": name, "nonce": nonce });
    timeout(STEP, write_frame(send, &reply)).await.map_err(|_| "timeout")?.map_err(|_| "rejected")?;
    let reveal = timeout(STEP, read_response(recv)).await.map_err(|_| "timeout")?.map_err(|_| "rejected")?;
    let peer_nonce = nonce_of(&reveal).ok_or("rejected")?;
    if hello["commit"].as_str() != Some(commit_of(&peer_nonce).as_str()) {
        return Err("rejected");
    }
    let peer = clean_name(&hello["name"]);
    on_code(&peer, &pair_code(peer_fp, my_fp, &peer_nonce, &nonce));
    confirm(send, recv, answer).await?;
    Ok(peer)
}

/// Scambia le due risposte. Ok solo se entrambe sono sì. Se la rete cade tra le due può restare
/// abbinato un solo lato: al primo invio riceve "unpaired" e si toglie da solo.
async fn confirm(send: &mut SendStream, recv: &mut RecvStream, answer: impl Future<Output = bool>) -> Result<(), &'static str> {
    let both = async {
        let theirs = read_response(recv);
        tokio::pin!(answer, theirs);
        let (mut me, mut other) = (false, false);
        while !(me && other) {
            tokio::select! {
                yes = &mut answer, if !me => {
                    write_frame(send, &json!({ "accept": yes })).await.map_err(|_| "rejected")?;
                    if !yes { return Err("cancelled"); }
                    me = true;
                }
                r = &mut theirs, if !other => {
                    if !r.is_ok_and(|v| v["accept"] == true) { return Err("rejected"); }
                    other = true;
                }
            }
        }
        Ok(())
    };
    let result = timeout(ANSWER, both).await.unwrap_or(Err("timeout"));
    // Chi chiude la connessione aspetta che l'altro abbia letto la risposta.
    let _ = send.finish();
    let _ = timeout(CLOSING, recv.read_to_end(1024)).await;
    result
}

/// Avvia l'abbinamento con un vicino. Ritorna subito; l'esito arriva con `ClipboardPairState`.
pub fn pair_start(ip: &str, port: u16) {
    if HANDLER.get().is_none() || !store().enabled {
        return emit_pair("error", "", None, Some("not_ready"));
    }
    let Some((guard, rx)) = PairGuard::acquire() else {
        return emit_pair("error", "", None, Some("busy"));
    };
    let fp = crate::peer_manager::get_peer_fingerprint(ip, port).unwrap_or_default();
    let ip = ip.to_string();
    get_runtime().spawn(async move {
        let result = async {
            let (conn, my_fp) = connect(&ip, port, &fp).await.map_err(|_| "unreachable")?;
            let (mut send, mut recv) = timeout(STEP, conn.open_bi()).await.map_err(|_| "timeout")?.map_err(|_| "unreachable")?;
            let answer = async { rx.await.unwrap_or(false) };
            let r = initiate(&mut send, &mut recv, (&my_fp, &fp), &local_name().await, show_code, answer).await;
            conn.close(0u32.into(), b"pair");
            r
        }
        .await;
        finish_pair(guard, &fp, result);
    });
}

/// Risposta dell'utente al codice mostrato. Senza abbinamento in corso non fa nulla.
pub fn pair_answer(accept: bool) {
    let tx = lock(&SLOT).as_mut().filter(|s| s.view.is_some()).and_then(|s| s.answer.take());
    if let Some(tx) = tx {
        let _ = tx.send(accept);
    }
}

pub(crate) async fn handle_pair(mut send: SendStream, mut recv: RecvStream, conn: Connection) -> Result<()> {
    let hello = read_metadata(&mut recv).await?;
    let ready = HANDLER.get().is_some() && store().enabled;
    let transport = get_quic_transport().filter(|_| ready);
    let (Some(transport), Some(fp)) = (transport, client_fingerprint(&conn)) else {
        return write_response(&mut send, &json!({ "error": "not_ready" })).await;
    };
    let (guard, rx) = match take_pairing() {
        Ok(place) => place,
        Err(error) => return write_response(&mut send, &json!({ "error": error })).await,
    };
    let answer = async { rx.await.unwrap_or(false) };
    let fps = (transport.fingerprint(), fp.as_str());
    let result = respond(&mut send, &mut recv, &hello, fps, &local_name().await, show_code, answer).await;
    finish_pair(guard, &fp, result);
    Ok(())
}

// ─── Appunti ───────────────────────────────────────────────────

/// Connessione nuova, verificata con l'impronta `fp`. Non usa la cache di `QuicTransport`: è per
/// indirizzo, non per impronta, e la condividono i trasferimenti. Ritorna anche la nostra impronta.
async fn connect(ip: &str, port: u16, fp: &str) -> Result<(Connection, String)> {
    let transport = get_quic_transport().context("QUIC non avviato")?;
    let addr = format!("{}:{}", ip, port.checked_add(1).context("porta")?).parse()?;
    let conn = timeout(STEP, transport.connect(addr, fp)).await??;
    Ok((conn, transport.fingerprint().to_string()))
}

/// Vero se il contenuto è l'ultimo ricevuto, cioè un'eco. Una copia diversa azzera il ricordo:
/// ricopiare più tardi lo stesso contenuto deve farlo ripartire.
fn is_echo(last: &mut Option<[u8; 32]>, hash: [u8; 32]) -> bool {
    let echo = *last == Some(hash);
    if !echo {
        *last = None;
    }
    echo
}

/// Invia ai dispositivi abbinati e attivi che sono in rete. Ritorna subito.
/// Una copia nuova annulla gli invii della precedente: sull'altro dispositivo vince l'ultima.
pub fn send(clip: Clip) {
    let s = store().clone();
    let len = clip.parts().1.len();
    if is_echo(&mut lock(&LAST_RECEIVED), clip.hash()) || !s.enabled {
        return;
    }
    if len == 0 || len > MAX_BYTES {
        return emit_sent("", false);
    }
    let clip = Arc::new(clip);
    *lock(&LAST_COPY) = Some((Instant::now(), clip.clone()));
    let mut sending = lock(&SENDING);
    sending.drain(..).for_each(|t| t.abort());
    for peer in crate::peer_manager::peers() {
        if !s.devices.iter().any(|d| d.enabled && d.id == peer.cert_fingerprint) {
            continue;
        }
        let clip = clip.clone();
        sending.push(get_runtime().spawn(async move {
            let sent = async {
                let (conn, _) = connect(&peer.ip, peer.port, &peer.cert_fingerprint).await?;
                let status = transmit(&conn, &clip).await;
                conn.close(0u32.into(), b"clip");
                status
            }
            .await;
            emit_sent(&peer.display_name, sent.as_deref().is_ok_and(|status| status == "ok"));
            match sent.as_deref() {
                Ok("unpaired") => unpair(&peer.cert_fingerprint),
                Ok(_) => {}
                Err(e) => tracing::debug!("[CLIPBOARD] Invio a {} non riuscito: {}", peer.ip, e),
            }
        }));
    }
    if sending.is_empty() {
        emit_sent("", false);
    }
}

fn emit_sent(peer_name: &str, ok: bool) {
    emit(DropLinkEvent::ClipboardSent { peer_name: peer_name.into(), ok });
}

/// Chiede ai dispositivi abbinati l'ultima copia, se ha meno di `KEEP`: un telefono sospeso non l'ha
/// ricevuta. Aspetta che ricompaiano in rete e consegna la più recente. Ritorna subito.
pub fn pull() {
    get_runtime().spawn(async {
        let mut asked: Vec<String> = Vec::new();
        let mut best = u64::MAX;
        for _ in 0..PULL_WAIT {
            let s = store().clone();
            for peer in crate::peer_manager::peers() {
                let fp = peer.cert_fingerprint;
                if !s.enabled || asked.contains(&fp) || !s.devices.iter().any(|d| d.enabled && d.id == fp) {
                    continue;
                }
                let got = async {
                    let (conn, _) = connect(&peer.ip, peer.port, &fp).await?;
                    let got = fetch(&conn).await;
                    conn.close(0u32.into(), b"clip");
                    got
                }
                .await;
                match got {
                    Ok(Some((age, clip))) if age < best => {
                        best = age;
                        if *lock(&LAST_RECEIVED) != Some(clip.hash()) {
                            let _ = deliver(clip).await;
                        }
                    }
                    Ok(_) => {}
                    Err(e) => {
                        tracing::debug!("[CLIPBOARD] Richiesta a {} non riuscita: {}", peer.ip, e);
                        continue;
                    }
                }
                asked.push(fp);
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
}

/// Lato di chi chiede l'ultima copia. Ritorna anche da quanti millisecondi è stata fatta.
async fn fetch(conn: &Connection) -> Result<Option<(u64, Clip)>> {
    let (mut send, mut recv) = conn.open_bi().await?;
    write_header(&mut send, OP_CLIPBOARD, &json!({ "kind": "pull" })).await?;
    let meta = timeout(STEP, read_response(&mut recv)).await??;
    if meta["status"] != "ok" {
        return Ok(None);
    }
    let len = clip_len(&meta).map_err(anyhow::Error::msg)?;
    Ok(Some((meta["age"].as_u64().unwrap_or(u64::MAX - 1), read_body(&mut recv, &meta, len).await?)))
}

/// Risponde a `fetch` con l'ultima copia fatta qui.
async fn serve(send: &mut SendStream, last: Option<(Instant, Arc<Clip>)>) -> Result<()> {
    let Some((at, clip)) = last.filter(|(at, _)| at.elapsed() < KEEP) else {
        return write_response(send, &json!({ "status": "none" })).await;
    };
    let (kind, bytes) = clip.parts();
    let age = at.elapsed().as_millis() as u64;
    write_frame(send, &json!({ "status": "ok", "kind": kind, "len": bytes.len(), "age": age })).await?;
    timeout(BODY, send.write_all(bytes)).await??;
    send.finish()?;
    Ok(())
}

/// Propone il contenuto e lo invia solo se l'altro risponde "ok". Ritorna la risposta.
async fn transmit(conn: &Connection, clip: &Clip) -> Result<String> {
    let (kind, bytes) = clip.parts();
    let (mut send, mut recv) = conn.open_bi().await?;
    write_header(&mut send, OP_CLIPBOARD, &json!({ "kind": kind, "len": bytes.len() })).await?;
    let reply = timeout(STEP, read_response(&mut recv)).await??;
    let status = reply["status"].as_str().unwrap_or_default().to_string();
    if status == "ok" {
        timeout(BODY, async {
            send.write_all(bytes).await?;
            send.finish()?;
            // L'altro chiude il suo lato quando ha letto tutto.
            recv.read_to_end(1024).await?;
            anyhow::Ok(())
        })
        .await??;
    }
    Ok(status)
}

/// Ok se il dispositivo `fp` può scambiare appunti con noi, altrimenti la risposta di rifiuto.
fn allowed(s: &Store, has_handler: bool, fp: Option<&str>) -> Result<(), &'static str> {
    let device = s.devices.iter().find(|d| Some(d.id.as_str()) == fp).ok_or("unpaired")?;
    if !s.enabled || !device.enabled || !has_handler {
        return Err("off");
    }
    Ok(())
}

/// Byte da leggere, o la risposta di rifiuto.
fn clip_len(meta: &Value) -> Result<usize, &'static str> {
    let len = meta["len"].as_u64().unwrap_or(0) as usize;
    if len == 0 || len > MAX_BYTES || !matches!(meta["kind"].as_str(), Some("text" | "png")) {
        return Err("invalid");
    }
    Ok(len)
}

async fn read_body(recv: &mut RecvStream, meta: &Value, len: usize) -> Result<Clip> {
    let mut body = vec![0u8; len];
    timeout(BODY, recv.read_exact(&mut body)).await??;
    Ok(if meta["kind"] == "text" { Clip::Text(String::from_utf8(body)?) } else { Clip::Png(body) })
}

/// Consegna all'app un contenuto ricevuto.
async fn deliver(clip: Clip) -> Result<()> {
    // La copia fatta qui è superata: un `pull` non deve più riportarla in giro.
    *lock(&LAST_COPY) = None;
    *lock(&LAST_RECEIVED) = Some(clip.hash());
    tokio::task::spawn_blocking(move || {
        if let Some(handler) = HANDLER.get() {
            handler(clip);
        }
    })
    .await?;
    Ok(())
}

pub(crate) async fn handle_clip(mut send: SendStream, mut recv: RecvStream, conn: Connection) -> Result<()> {
    let meta = read_metadata(&mut recv).await?;
    let fp = client_fingerprint(&conn);
    let access = allowed(&store(), HANDLER.get().is_some(), fp.as_deref());
    if access.is_ok() && meta["kind"] == "pull" {
        let last = lock(&LAST_COPY).clone();
        return serve(&mut send, last).await;
    }
    let len = match access.and_then(|_| clip_len(&meta)) {
        Ok(len) => len,
        Err(status) => return write_response(&mut send, &json!({ "status": status })).await,
    };
    write_frame(&mut send, &json!({ "status": "ok" })).await?;
    let clip = read_body(&mut recv, &meta, len).await?;
    let _ = send.finish();
    deliver(clip).await
}

// ─── App mobili ────────────────────────────────────────────────

/// Unico punto d'ingresso di iOS e Android: esegue `cmd` e ritorna `state()` come JSON.
///   `listen {dir}`: chi riceve scrive il contenuto in un file di `dir` ed emette `ClipboardReceived`;
///   `enable {on}`, `device {id, on}`, `unpair {id}`, `pairing {on}`, `pair {ip, port}`, `answer {on}`;
///   `send {text}` o `send {path}` (PNG, il file viene cancellato); `pull`; `state`.
pub fn command(request: &str) -> String {
    let r: Value = serde_json::from_str(request).unwrap_or_default();
    let text = |key: &str| r[key].as_str().unwrap_or_default();
    let on = r["on"] == true;
    match text("cmd") {
        "listen" => {
            let dir = std::path::PathBuf::from(text("dir"));
            on_receive(move |clip| receive_to_file(&dir, clip));
        }
        "enable" => set_enabled(on),
        "device" => set_device_enabled(text("id"), on),
        "unpair" => unpair(text("id")),
        "pairing" => set_pairing_mode(on),
        "pair" => pair_start(text("ip"), r["port"].as_u64().unwrap_or(0) as u16),
        "answer" => pair_answer(on),
        "send" => {
            // Qui l'invio è un gesto dell'utente: vale anche per un contenuto appena ricevuto.
            *lock(&LAST_RECEIVED) = None;
            let path = text("path");
            let clip = if path.is_empty() { Clip::Text(text("text").into()) } else { Clip::Png(std::fs::read(path).unwrap_or_default()) };
            let _ = std::fs::remove_file(path);
            get_runtime().spawn(async {
                // App appena aperta: i dispositivi abbinati possono non essere ancora ricomparsi in rete.
                for _ in 0..PULL_WAIT {
                    let s = store().clone();
                    if crate::peer_manager::peers().iter().any(|p| s.devices.iter().any(|d| d.enabled && d.id == p.cert_fingerprint)) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                send(clip);
            });
        }
        "pull" => pull(),
        _ => {}
    }
    state().to_string()
}

fn receive_to_file(dir: &Path, clip: Clip) {
    let (kind, bytes) = clip.parts();
    let path = dir.join(format!("{}.{kind}", uuid::Uuid::new_v4()));
    match std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&path, bytes)) {
        Ok(()) => emit(DropLinkEvent::ClipboardReceived { kind: kind.into(), path: path.to_string_lossy().into() }),
        Err(e) => tracing::warn!("[CLIPBOARD] Scrittura non riuscita: {}", e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cert;
    use quinn::Endpoint;

    #[test]
    fn archivio_andata_e_ritorno() {
        let path = std::env::temp_dir().join(format!("droplink_clip_{}", uuid::Uuid::new_v4())).join("clipboard.json");
        assert_eq!(Store::load(&path), Store::default());
        let mut s = Store { enabled: true, ..Default::default() };
        s.add("aa", "Vecchio");
        s.add("aa", "PC");
        s.save(&path).unwrap();
        assert_eq!(Store::load(&path), s);
        assert_eq!(s.devices, [Device { id: "aa".into(), name: "PC".into(), enabled: true }]);
        std::fs::write(&path, b"rotto").unwrap();
        assert!(!Store::load(&path).enabled);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn codice_dipende_da_impronte_e_nonce() {
        let code = pair_code("a", "b", "1", "2");
        assert_eq!(code.len(), 6);
        assert_eq!(code, pair_code("a", "b", "1", "2"));
        assert_ne!(code, pair_code("x", "b", "1", "2"));
        assert_ne!(code, pair_code("a", "b", "1", "3"));
    }

    #[test]
    fn nome_ricevuto_ripulito() {
        assert_eq!(clean_name(&json!("P\nC\u{7}")), "PC");
        assert_eq!(clean_name(&json!("x".repeat(100))).len(), 64);
        assert_eq!(clean_name(&Value::Null), "DropLink");
    }

    #[test]
    fn un_solo_tentativo_in_arrivo_per_apertura() {
        assert_eq!(take_pairing().err(), Some("not_ready"));
        set_pairing_mode(true);
        let place = take_pairing().ok().unwrap();
        assert_eq!(take_pairing().err(), Some("busy"));
        drop(place);
        assert_eq!(take_pairing().err(), Some("not_ready"));
        set_pairing_mode(true);
        assert!(take_pairing().is_ok());
    }

    #[test]
    fn eco_ignorata_ma_non_la_ricopia() {
        let (x, y) = (Clip::Text("x".into()).hash(), Clip::Text("y".into()).hash());
        let mut last = Some(x);
        assert!(is_echo(&mut last, x));
        assert!(!is_echo(&mut last, y));
        assert!(!is_echo(&mut last, x));
    }

    #[test]
    fn decide_prima_di_leggere() {
        let mut s = Store { enabled: true, ..Default::default() };
        s.add("aa", "PC");
        assert_eq!(allowed(&s, true, Some("aa")), Ok(()));
        assert_eq!(allowed(&s, true, Some("bb")), Err("unpaired"));
        assert_eq!(allowed(&s, true, None), Err("unpaired"));
        assert_eq!(allowed(&s, false, Some("aa")), Err("off"));
        s.devices[0].enabled = false;
        assert_eq!(allowed(&s, true, Some("aa")), Err("off"));
        s.devices[0].enabled = true;
        s.enabled = false;
        assert_eq!(allowed(&s, true, Some("aa")), Err("off"));
        assert_eq!(clip_len(&json!({ "kind": "text", "len": 3 })), Ok(3));
        for bad in [json!({ "kind": "text", "len": 0 }), json!({ "kind": "text", "len": MAX_BYTES + 1 }), json!({ "kind": "exe", "len": 3 })] {
            assert_eq!(clip_len(&bad), Err("invalid"));
        }
    }

    #[tokio::test]
    async fn ultima_copia_a_chi_la_chiede() {
        let (a, b, ..) = &link().await;
        let clip = Arc::new(Clip::Text("ciao".into()));
        let old = Instant::now().checked_sub(KEEP).unwrap();
        for (last, expected) in [(None, None), (Some((old, clip.clone())), None), (Some((Instant::now(), clip.clone())), Some(&*clip))] {
            let side_b = async {
                let (mut send, mut recv) = b.accept_bi().await.unwrap();
                recv.read_exact(&mut [0u8; 1]).await.unwrap();
                assert_eq!(read_metadata(&mut recv).await.unwrap()["kind"], "pull");
                serve(&mut send, last).await.unwrap();
            };
            let (got, _) = tokio::join!(fetch(a), side_b);
            assert_eq!(got.unwrap().map(|(_, c)| c).as_ref(), expected);
        }
    }

    /// Connessione di loopback con certificato sui due lati: (lato A, lato B, impronta A, impronta B, endpoint).
    async fn link() -> (Connection, Connection, String, String, [Endpoint; 2]) {
        let (cert_b, key_b) = cert::generate_self_signed().unwrap();
        let (cert_a, key_a) = cert::generate_self_signed().unwrap();
        let (fp_a, fp_b) = (cert::fingerprint(&cert_a), cert::fingerprint(&cert_b));
        let srv = Endpoint::server(cert::make_server_config(cert_b, key_b).unwrap(), "127.0.0.1:0".parse().unwrap()).unwrap();
        let cli = Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
        let cfg = cert::make_client_config(&fp_b, Some((cert_a, key_a))).unwrap();
        let connecting = cli.connect_with(cfg, srv.local_addr().unwrap(), "droplink.local").unwrap();
        let (a, b) = tokio::join!(connecting, async { srv.accept().await.unwrap().await });
        (a.unwrap(), b.unwrap(), fp_a, fp_b, [srv, cli])
    }

    type Outcome = (Result<String, &'static str>, Option<String>);

    async fn pair(yes_a: bool, yes_b: bool) -> (Outcome, Outcome) {
        let (a, b, fp_a, fp_b, _eps) = link().await;
        assert_eq!(client_fingerprint(&b).as_deref(), Some(fp_a.as_str()));
        let side_a = async {
            let (mut send, mut recv) = a.open_bi().await.unwrap();
            let mut code = None;
            let r = initiate(&mut send, &mut recv, (&fp_a, &fp_b), "Mac", |_, c| code = Some(c.to_string()), async { yes_a }).await;
            a.close(0u32.into(), b"pair");
            (r, code)
        };
        let side_b = async {
            let (mut send, mut recv) = b.accept_bi().await.unwrap();
            let mut op = [0u8; 1];
            recv.read_exact(&mut op).await.unwrap();
            assert_eq!(op[0], OP_PAIR);
            let hello = read_metadata(&mut recv).await.unwrap();
            let mut code = None;
            let fp = client_fingerprint(&b).unwrap();
            let r = respond(&mut send, &mut recv, &hello, (&fp_b, &fp), "PC", |_, c| code = Some(c.to_string()), async { yes_b }).await;
            (r, code)
        };
        tokio::join!(side_a, side_b)
    }

    #[tokio::test]
    async fn abbinamento_completo() {
        let ((a, code_a), (b, code_b)) = pair(true, true).await;
        assert_eq!((a, b), (Ok("PC".into()), Ok("Mac".into())));
        assert!(code_a.is_some());
        assert_eq!(code_a, code_b);
    }

    #[tokio::test]
    async fn rifiuto_di_un_lato_vale_per_entrambi() {
        for (yes_a, yes_b, errors) in [(true, false, ("rejected", "cancelled")), (false, true, ("cancelled", "rejected"))] {
            let ((a, _), (b, _)) = pair(yes_a, yes_b).await;
            assert_eq!((a, b), (Err(errors.0), Err(errors.1)));
        }
    }

    #[tokio::test]
    async fn commit_falso_rifiutato_senza_codice() {
        let (a, b, fp_a, fp_b, _eps) = link().await;
        let attacker = async {
            let (mut send, mut recv) = a.open_bi().await.unwrap();
            write_header(&mut send, OP_PAIR, &json!({ "name": "X", "commit": commit_of(&new_nonce()) })).await.unwrap();
            read_response(&mut recv).await.unwrap();
            write_frame(&mut send, &json!({ "nonce": new_nonce() })).await.unwrap();
        };
        let victim = async {
            let (mut send, mut recv) = b.accept_bi().await.unwrap();
            recv.read_exact(&mut [0u8; 1]).await.unwrap();
            let hello = read_metadata(&mut recv).await.unwrap();
            let mut shown = false;
            let r = respond(&mut send, &mut recv, &hello, (&fp_b, &fp_a), "PC", |_, _| shown = true, async { true }).await;
            (r, shown)
        };
        let (_, (r, shown)) = tokio::join!(attacker, victim);
        assert_eq!((r, shown), (Err("rejected"), false));
    }

    #[tokio::test]
    async fn app_senza_appunti_condivisi() {
        let (a, b, fp_a, fp_b, _eps) = link().await;
        let old = async { drop(b.accept_bi().await.unwrap()) };
        let new = async {
            let (mut send, mut recv) = a.open_bi().await.unwrap();
            initiate(&mut send, &mut recv, (&fp_a, &fp_b), "Mac", |_, _| (), async { true }).await
        };
        assert_eq!(tokio::join!(old, new).1, Err("unsupported"));
    }
}
