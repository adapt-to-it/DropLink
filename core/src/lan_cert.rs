// core/src/lan_cert.rs
// Certificato LAN valido per il browser (`*.<slot>.<zone>`), emesso dal relay via CSR.
// Contratto: docs/certificati-lan-via-relay.md. Senza certificato resta solo HTTP.

use anyhow::{anyhow, bail, Context};
use arc_swap::ArcSwapOption;
use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use tokio::sync::Notify;

use crate::cert::{lan_csr, lan_hostname, load_key_pair, optimized_crypto_provider, spki_base64};
use crate::event_bus::{self, DropLinkEvent};
use crate::state::get_state;

/// Intervallo del controllo periodico, anche dopo un errore.
pub const CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(3600);
/// Tra due rinnovi forzati (alert TLS) passano almeno questi secondi.
const FORCE_MIN_INTERVAL: std::time::Duration = std::time::Duration::from_secs(600);
/// File accanto a `quic_cert.der`: il certificato salvato, con slot.
pub const LAN_CERT_FILENAME: &str = "lan_cert.json";

/// Certificato salvato in `LAN_CERT_FILENAME`: il body 200 di `POST /api/cert` più lo slot.
/// Le date di validità si leggono dalla catena, non da questi campi.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LanCert {
    pub chain_pem: String,
    pub not_after: String,
    pub zone: String,
    pub slot: String,
}

/// Body 200 di `POST /api/cert`: il certificato, senza slot.
#[derive(serde::Deserialize)]
struct Issued {
    chain_pem: String,
    not_after: String,
    zone: String,
}

/// Body di `POST /api/cert/handshake` e della risposta 409 di `POST /api/cert`.
#[derive(serde::Deserialize)]
struct Assignment {
    zone: String,
    slot: String,
}

/// Certificato installato: slot e zona servono a `https_base` e al controllo DNS.
struct Installed {
    slot: String,
    zone: String,
    not_after: time::OffsetDateTime,
    tls: Arc<rustls::ServerConfig>,
}

static INSTALLED: OnceLock<ArcSwapOption<Installed>> = OnceLock::new();

fn slot() -> &'static ArcSwapOption<Installed> {
    INSTALLED.get_or_init(|| ArcSwapOption::from(None))
}

/// Sveglia il task di rinnovo forzato dopo un alert TLS.
fn wake() -> &'static Notify {
    static WAKE: OnceLock<Notify> = OnceLock::new();
    WAKE.get_or_init(Notify::new)
}

/// Configurazione TLS per HTTPS su TCP (ALPN h2, http/1.1), se il certificato è installato.
pub fn tls_config() -> Option<Arc<rustls::ServerConfig>> {
    slot().load_full().map(|i| i.tls.clone())
}

/// `https://<ip>.<slot>.<zone>:<port>` se il certificato è installato.
pub fn https_base(ip: &str, port: u16) -> Option<String> {
    if ip.is_empty() {
        return None;
    }
    let installed = slot().load_full()?;
    Some(format!("https://{}:{port}", lan_hostname(ip, &installed.slot, &installed.zone)))
}

/// `https_base` sull'IPv6 globale di questo host, se esiste. Serve quando il router
/// del client scarta i record `A` privati ma lascia passare gli `AAAA`.
pub fn https_base_v6(local_ip: &str, port: u16) -> Option<String> {
    https_base(&global_ipv6(local_ip)?.to_string(), port)
}

/// IPv6 globale unicast (`2000::/3`) dell'interfaccia che possiede `local_ip`.
/// Non usa la route verso Internet: con una VPN quella passa dal tunnel.
#[cfg(feature = "local-network")]
fn global_ipv6(local_ip: &str) -> Option<std::net::Ipv6Addr> {
    let v4: std::net::IpAddr = local_ip.parse().ok()?;
    let ifas = local_ip_address::list_afinet_netifas().ok()?;
    let (iface, _) = ifas.iter().find(|(_, ip)| *ip == v4)?;
    ifas.iter().find_map(|(name, ip)| match ip {
        std::net::IpAddr::V6(ip) if name == iface && ip.segments()[0] & 0xe000 == 0x2000 => Some(*ip),
        _ => None,
    })
}

#[cfg(not(feature = "local-network"))]
fn global_ipv6(_local_ip: &str) -> Option<std::net::Ipv6Addr> {
    None
}

/// Alert TLS ricevuto da un client durante l'handshake. I quattro alert di certificato
/// rifiutato sveglian il task di rinnovo per un `ensure` forzato; il certificato resta installato.
pub fn on_alert(alert: rustls::AlertDescription) {
    if matches!(
        alert,
        rustls::AlertDescription::BadCertificate
            | rustls::AlertDescription::UnknownCA
            | rustls::AlertDescription::CertificateExpired
            | rustls::AlertDescription::CertificateUnknown
    ) {
        tracing::warn!("[LAN] alert TLS di certificato rifiutato: rinnovo richiesto");
        wake().notify_one();
    }
}

/// `host` è `<etichetta>.<slot>.<zone>` del certificato installato (maiuscole ignorate).
pub fn covers_host(host: &str) -> bool {
    let Some(installed) = slot().load_full() else { return false };
    let suffix = format!(
        ".{}.{}",
        installed.slot.to_ascii_lowercase(),
        installed.zone.to_ascii_lowercase()
    );
    match host.to_ascii_lowercase().strip_suffix(&suffix) {
        Some(label) => !label.is_empty() && !label.contains('.'),
        None => false,
    }
}

/// Toglie il certificato installato.
fn clear_installed(motivo: &str) {
    slot().store(None);
    tracing::warn!("[LAN] certificato rimosso: {motivo}");
}

/// Toglie il certificato installato se è oltre la sua scadenza.
fn drop_if_expired() {
    let expired = slot()
        .load_full()
        .is_some_and(|i| i.not_after <= time::OffsetDateTime::now_utc());
    if expired {
        clear_installed("certificato scaduto");
    }
}

/// Installa il certificato salvato se non è scaduto, poi, senza `force` e fuori metà vita, si ferma.
/// Altrimenti chiede slot e certificato al relay (`force` lo fa sempre).
/// Se il rinnovo fallisce, il certificato salvato resta installato, a meno che il relay non abbia
/// assegnato uno slot o una zona diversi: in quel caso viene tolto.
/// Installa il risultato per HTTPS e HTTP/3.
pub async fn ensure(data_dir: &Path, relay: &str, port: u16, force: bool) -> anyhow::Result<()> {
    let key = load_key_pair(data_dir)?;
    let path = data_dir.join(LAN_CERT_FILENAME);
    let relay = relay.trim_end_matches('/');

    let mut kept: Option<LanCert> = None;
    if let Some((cert, due)) = read_stored(&path) {
        match install(&cert, &key, port) {
            Ok(()) => {
                if !force && !due {
                    return Ok(());
                }
                kept = Some(cert);
            }
            Err(e) => tracing::warn!("[LAN] certificato salvato non utilizzabile: {e:#}"),
        }
    }

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .build()?;
    // Senza risposta del relay il certificato salvato resta come è.
    let (auth, mut assigned) = handshake(&client, data_dir, relay, &key).await?;

    let renewed = async {
        let issued = issue(&client, relay, &auth, &key, &mut assigned).await?;
        let cert = LanCert {
            chain_pem: issued.chain_pem,
            not_after: issued.not_after,
            zone: issued.zone,
            slot: assigned.slot.clone(),
        };
        install(&cert, &key, port)?;
        Ok::<LanCert, anyhow::Error>(cert)
    }
    .await;

    match renewed {
        Ok(cert) => {
            std::fs::write(&path, serde_json::to_string(&cert)?)?;
            tracing::info!("[LAN] certificato ricevuto dal relay, scadenza={}", cert.not_after);
            Ok(())
        }
        Err(e) => {
            if let Some(old) = kept {
                if old.slot != assigned.slot || old.zone != assigned.zone {
                    clear_installed("il relay ha assegnato un altro slot o un'altra zona");
                }
            }
            Err(e)
        }
    }
}

/// Task di fondo: `ensure` all'avvio e ogni `CHECK_INTERVAL`, poi controllo scadenza e DNS.
/// Un alert TLS lo sveglia per un `ensure` forzato, al massimo una volta ogni `FORCE_MIN_INTERVAL`.
/// Gli errori finiscono nel log e non fermano niente.
pub fn spawn_renewal(port: u16) {
    // `server::start` può ripartire dopo un restart del core: un solo task per processo.
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let relay = std::env::var("DROPLINK_LAN_CERT_RELAY").unwrap_or_else(|_| droplink_proto::DEFAULT_RELAY.to_string());
    let data_dir = crate::remote::droplink_data_dir();

    tokio::spawn(async move {
        let mut force = false;
        let mut last_forced: Option<tokio::time::Instant> = None;
        loop {
            if force {
                if let Some(last) = last_forced {
                    tokio::time::sleep_until(last + FORCE_MIN_INTERVAL).await;
                }
                last_forced = Some(tokio::time::Instant::now());
            }
            if let Err(e) = ensure(&data_dir, &relay, port, force).await {
                tracing::error!("[LAN] certificato: {e:#}");
            }
            drop_if_expired();
            check_dns(&data_dir, &relay, port).await;
            force = tokio::select! {
                _ = tokio::time::sleep(CHECK_INTERVAL) => false,
                _ = wake().notified() => true,
            };
        }
    });
}

/// Se il certificato è installato, verifica che l'host LAN risolva all'IP locale.
/// Se no e il relay conferma zona e slot, emette `LanDnsBlocked`; se li ha cambiati, sveglia il rinnovo.
async fn check_dns(data_dir: &Path, relay: &str, port: u16) {
    let Some(installed) = slot().load_full() else { return };
    let ip = get_state().read().await.local_ip.clone();
    if ip.is_empty() {
        return;
    }
    let host = lan_hostname(&ip, &installed.slot, &installed.zone);
    let found = match tokio::time::timeout(
        std::time::Duration::from_secs(5),
        tokio::net::lookup_host((host.as_str(), port)),
    )
    .await
    {
        Ok(Ok(mut addrs)) => addrs.any(|a| ip.parse() == Ok(a.ip())),
        _ => false,
    };
    if !found {
        // Prima di dare la colpa al router: il relay può aver ritirato la zona o lo slot
        // del certificato salvato (es. lan.droplnk.app → lan.droplnk.net). Allora serve un rinnovo.
        let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(10)).build();
        let assigned = match (client, load_key_pair(data_dir)) {
            (Ok(client), Ok(key)) => handshake(&client, data_dir, relay, &key).await.ok().map(|(_, a)| a),
            _ => None,
        };
        if assigned.is_some_and(|a| a.zone != installed.zone || a.slot != installed.slot) {
            tracing::warn!("[LAN] {host} non risolve: il relay ha cambiato zona o slot, rinnovo");
            wake().notify_one();
            return;
        }
        tracing::warn!("[LAN] {host} non risolve a {ip}: DNS bloccato");
        event_bus::emit(DropLinkEvent::LanDnsBlocked { host });
    }
}

/// Risposta del relay a `POST /api/cert`: stato, Retry-After se presente, body.
struct Reply {
    status: reqwest::StatusCode,
    retry_after: Option<String>,
    body: String,
}

/// `POST {relay}/api/cert/handshake`: il relay assegna zona e slot alla chiave SPKI.
/// Ritorna anche l'`Authorization` da ripetere in `POST /api/cert`: il token di ammissione al
/// relay (quello salvato, o uno nuovo) e la firma dell'installazione sulla chiave del certificato.
/// Un 401 dice che il token salvato non vale più: lo toglie, e il prossimo tentativo si fa
/// riammettere.
async fn handshake(
    client: &reqwest::Client,
    data_dir: &Path,
    relay: &str,
    key: &rcgen::KeyPair,
) -> anyhow::Result<(String, Assignment)> {
    let node = crate::remote::load_or_generate_secret_key(&data_dir.join("secret_key"))?;
    let token_file = crate::remote::relay_token_path(data_dir, relay);
    let token = match std::fs::read_to_string(&token_file) {
        Ok(token) => token,
        Err(_) => crate::signaling::admit(relay, &node, &token_file)
            .await
            .map_err(|e| anyhow!("ammissione al relay: {e:?}"))?
            .1,
    };
    let fp = hex::encode(Sha256::digest(key.public_key_der()));
    let sig = hex::encode(node.sign(droplink_proto::lan_cert_message(&fp).as_bytes()).to_bytes());
    let auth = format!("DropLink {} {token} {sig}", node.public());

    let resp = client
        .post(format!("{relay}/api/cert/handshake"))
        .header(reqwest::header::AUTHORIZATION, &auth)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(serde_json::json!({ "spki": spki_base64(key) }).to_string())
        .send()
        .await
        .context("relay LAN non raggiungibile")?;
    let status = resp.status();
    if status == reqwest::StatusCode::UNAUTHORIZED {
        let _ = std::fs::remove_file(&token_file);
    }
    if status != reqwest::StatusCode::OK {
        bail!("relay LAN handshake: HTTP {status}");
    }
    let body = resp.text().await.context("lettura handshake relay LAN")?;
    Ok((auth, parse_assignment(&body)?))
}

/// `POST {relay}/api/cert` con la CSR per zona e slot assegnati. Su 409 usa zona e slot del body
/// e riprova una volta sola: il secondo 409 è errore.
async fn issue(
    client: &reqwest::Client,
    relay: &str,
    auth: &str,
    key: &rcgen::KeyPair,
    assigned: &mut Assignment,
) -> anyhow::Result<Issued> {
    let mut reply = post_csr(client, relay, auth, key, assigned).await?;
    if reply.status == reqwest::StatusCode::CONFLICT {
        *assigned = parse_assignment(&reply.body).context("relay LAN: 409 senza zona o slot")?;
        reply = post_csr(client, relay, auth, key, assigned).await?;
        if reply.status == reqwest::StatusCode::CONFLICT {
            bail!("relay LAN: assegnazione in conflitto (zona {}, slot {})", assigned.zone, assigned.slot);
        }
    }

    if reply.status != reqwest::StatusCode::OK {
        return Err(match (reply.status.as_u16(), reply.retry_after) {
            (429, Some(r)) => anyhow!("relay LAN: HTTP 429, Retry-After: {r}"),
            _ => anyhow!("relay LAN: HTTP {}", reply.status),
        });
    }
    serde_json::from_str(&reply.body).context("risposta relay LAN non valida")
}

/// `POST {relay}/api/cert` con la CSR per zona e slot assegnati.
async fn post_csr(
    client: &reqwest::Client,
    relay: &str,
    auth: &str,
    key: &rcgen::KeyPair,
    assigned: &Assignment,
) -> anyhow::Result<Reply> {
    let csr = lan_csr(key, &assigned.slot, &assigned.zone)?;
    let resp = client
        .post(format!("{relay}/api/cert"))
        .header(reqwest::header::AUTHORIZATION, auth)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(serde_json::json!({ "csr": csr }).to_string())
        .send()
        .await
        .context("relay LAN non raggiungibile")?;
    let status = resp.status();
    let retry_after = resp
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let body = resp.text().await.context("lettura risposta relay LAN")?;
    Ok(Reply { status, retry_after, body })
}

/// Legge `{"zone", "slot"}`; zona e slot non possono essere vuoti.
fn parse_assignment(text: &str) -> anyhow::Result<Assignment> {
    let a: Assignment = serde_json::from_str(text).context("risposta relay LAN non valida")?;
    if a.zone.is_empty() || a.slot.is_empty() {
        bail!("relay LAN: zona o slot vuoti");
    }
    Ok(a)
}

/// Legge il certificato salvato se la catena non è scaduta.
/// Il bool dice se è a metà vita: `now >= not_before + (not_after - not_before) / 2`,
/// con le date del primo certificato della catena.
fn read_stored(path: &Path) -> Option<(LanCert, bool)> {
    let text = std::fs::read_to_string(path).ok()?;
    let cert: LanCert = serde_json::from_str(&text).ok()?;
    let chain = parse_chain(&cert.chain_pem).ok()?;
    let (not_before, not_after) = chain_validity(&chain).ok()?;
    let now = time::OffsetDateTime::now_utc();
    if not_after <= now {
        return None;
    }
    let due = now >= not_before + (not_after - not_before) / 2;
    Some((cert, due))
}

/// Catena PEM (leaf prima) in DER.
fn parse_chain(pem: &str) -> anyhow::Result<Vec<CertificateDer<'static>>> {
    let chain = CertificateDer::pem_slice_iter(pem.as_bytes())
        .collect::<Result<Vec<_>, _>>()
        .context("chain_pem non valida")?;
    if chain.is_empty() {
        bail!("chain_pem vuota");
    }
    Ok(chain)
}

/// `(not_before, not_after)` del primo certificato della catena.
fn chain_validity(chain: &[CertificateDer<'_>]) -> anyhow::Result<(time::OffsetDateTime, time::OffsetDateTime)> {
    let leaf = chain.first().ok_or_else(|| anyhow!("catena vuota"))?;
    let (_, cert) = x509_parser::parse_x509_certificate(leaf.as_ref())
        .map_err(|e| anyhow!("certificato non valido: {e:?}"))?;
    let v = cert.validity();
    Ok((
        time::OffsetDateTime::from_unix_timestamp(v.not_before.timestamp())?,
        time::OffsetDateTime::from_unix_timestamp(v.not_after.timestamp())?,
    ))
}

/// Installa catena e chiave: TLS per HTTPS su TCP, poi HTTP/3 (errore solo nel log).
/// Rifiuta una catena il cui SAN non è `*.<slot>.<zone>`: dopo un cambio di zona il relay
/// o il file salvato possono avere ancora il certificato della zona vecchia.
fn install(cert: &LanCert, key: &rcgen::KeyPair, port: u16) -> anyhow::Result<()> {
    let chain = parse_chain(&cert.chain_pem)?;
    let (_, not_after) = chain_validity(&chain)?;
    let wanted = format!("*.{}.{}", cert.slot, cert.zone);
    let (_, leaf) = x509_parser::parse_x509_certificate(chain[0].as_ref())
        .map_err(|e| anyhow!("certificato non valido: {e:?}"))?;
    let covered = leaf.subject_alternative_name().ok().flatten().is_some_and(|san| {
        san.value.general_names.iter().any(|n| {
            matches!(n, x509_parser::extensions::GeneralName::DNSName(d) if d.eq_ignore_ascii_case(&wanted))
        })
    });
    if !covered {
        bail!("il certificato non copre {wanted}");
    }
    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));

    let mut tls = rustls::ServerConfig::builder_with_provider(Arc::new(optimized_crypto_provider()))
        .with_protocol_versions(&[&rustls::version::TLS12, &rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(chain.clone(), key_der.clone_key())?;
    tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];

    if let Err(e) = crate::h3::install(chain, key_der, port) {
        tracing::warn!("[LAN] HTTP/3 non attivo: {e:#}");
    }

    slot().store(Some(Arc::new(Installed {
        slot: cert.slot.clone(),
        zone: cert.zone.clone(),
        not_after,
        tls: Arc::new(tls),
    })));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::serve_http;
    use axum::{
        extract::State,
        http::StatusCode,
        response::{IntoResponse, Response},
        routing::{get, post},
        Json, Router,
    };
    use serial_test::serial;
    use std::collections::VecDeque;
    use std::net::SocketAddr;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Mutex;
    use tokio_util::sync::CancellationToken;

    const ZONE: &str = "lan.test";
    const SLOT: &str = "k3x9q2m7h4";

    /// Relay finto. `POST /api/cert/handshake` risponde con `handshake_status` e `assignment`,
    /// e rifiuta uno SPKI diverso da `spki`. `POST /api/cert` consuma `posts` in ordine
    /// (l'ultima risposta si ripete) e registra le CSR ricevute. `auth`: l'ultimo `Authorization`
    /// dell'handshake.
    struct MockRelay {
        auth: Mutex<String>,
        handshake_status: StatusCode,
        spki: String,
        assignment: String,
        posts: Mutex<VecDeque<(StatusCode, String)>>,
        csrs: Mutex<Vec<String>>,
        handshake_calls: AtomicUsize,
        post_calls: AtomicUsize,
    }

    async fn handshake_handler(
        State(st): State<Arc<MockRelay>>,
        headers: axum::http::HeaderMap,
        Json(req): Json<serde_json::Value>,
    ) -> Response {
        st.handshake_calls.fetch_add(1, Ordering::SeqCst);
        *st.auth.lock().unwrap() = headers["authorization"].to_str().unwrap().to_string();
        if st.handshake_status != StatusCode::OK {
            return st.handshake_status.into_response();
        }
        if req["spki"].as_str() != Some(st.spki.as_str()) {
            return StatusCode::BAD_REQUEST.into_response();
        }
        (StatusCode::OK, st.assignment.clone()).into_response()
    }

    async fn cert_handler(State(st): State<Arc<MockRelay>>, Json(req): Json<serde_json::Value>) -> Response {
        st.post_calls.fetch_add(1, Ordering::SeqCst);
        st.csrs.lock().unwrap().push(req["csr"].as_str().unwrap_or_default().to_string());
        let (status, body) = {
            let mut q = st.posts.lock().unwrap();
            if q.len() > 1 { q.pop_front().unwrap() } else { q.front().cloned().unwrap() }
        };
        (status, [("retry-after", "120")], body).into_response()
    }

    async fn start_relay(
        handshake_status: StatusCode,
        spki: String,
        assignment: String,
        posts: Vec<(StatusCode, String)>,
    ) -> (String, Arc<MockRelay>) {
        let st = Arc::new(MockRelay {
            auth: Mutex::default(),
            handshake_status,
            spki,
            assignment,
            posts: Mutex::new(posts.into_iter().collect()),
            csrs: Mutex::new(Vec::new()),
            handshake_calls: AtomicUsize::new(0),
            post_calls: AtomicUsize::new(0),
        });
        let app = Router::new()
            .route("/api/cert/handshake", post(handshake_handler))
            .route("/api/cert", post(cert_handler))
            .with_state(st.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (url, st)
    }

    /// Relay che assegna sempre `ZONE` e `SLOT`.
    async fn start_relay_std(
        handshake_status: StatusCode,
        spki: String,
        posts: Vec<(StatusCode, String)>,
    ) -> (String, Arc<MockRelay>) {
        start_relay(handshake_status, spki, assignment_json(ZONE, SLOT), posts).await
    }

    fn temp_dir() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("dl-lan-test-{}", uuid::Uuid::new_v4()))
    }

    /// Token già salvato per `relay`: il relay finto non ha `/ws` per farsi ammettere.
    fn store_token(dir: &Path, relay: &str) {
        std::fs::write(crate::remote::relay_token_path(dir, relay), "1.00").unwrap();
    }

    /// Svuota il certificato installato: i test condividono lo stato globale.
    fn reset_installed() {
        slot().store(None);
    }

    /// Firma `*.<SLOT>.lan.test` con la chiave del dispositivo, sotto una CA di test,
    /// con validità `not_before`..`not_after`. Ritorna (catena leaf+CA, CA).
    fn issue_valid(
        dir: &Path,
        san: &str,
        not_before: time::OffsetDateTime,
        not_after: time::OffsetDateTime,
    ) -> (String, String) {
        let device = load_key_pair(dir).unwrap();
        let ca_key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
        let mut ca_params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let ca = ca_params.self_signed(&ca_key).unwrap();
        let mut leaf_params = rcgen::CertificateParams::new(vec![san.to_string()]).unwrap();
        leaf_params.not_before = not_before;
        leaf_params.not_after = not_after;
        let leaf = leaf_params.signed_by(&device, &ca, &ca_key).unwrap();
        (format!("{}{}", leaf.pem(), ca.pem()), ca.pem())
    }

    /// Catena valida da ora per `days` giorni.
    fn issue_fresh(dir: &Path, days: i64) -> (String, String) {
        issue_valid(dir, &format!("*.{SLOT}.{ZONE}"), days_from_now(-1), days_from_now(days))
    }

    fn assignment_json(zone: &str, slot: &str) -> String {
        serde_json::json!({ "zone": zone, "slot": slot }).to_string()
    }

    fn rfc3339(t: time::OffsetDateTime) -> String {
        t.format(&time::format_description::well_known::Rfc3339).unwrap()
    }

    fn days_from_now(days: i64) -> time::OffsetDateTime {
        time::OffsetDateTime::now_utc() + time::Duration::days(days)
    }

    /// Body 200 del relay (senza slot).
    fn relay_body(chain: &str, zone: &str, not_after: time::OffsetDateTime) -> String {
        serde_json::json!({ "chain_pem": chain, "not_after": rfc3339(not_after), "zone": zone }).to_string()
    }

    /// Scrive `lan_cert.json` con la catena e lo slot di test.
    fn store_cert(dir: &Path, chain: &str) {
        let cert = LanCert {
            chain_pem: chain.to_string(),
            not_after: String::new(),
            zone: ZONE.to_string(),
            slot: SLOT.to_string(),
        };
        std::fs::write(dir.join(LAN_CERT_FILENAME), serde_json::to_string(&cert).unwrap()).unwrap();
    }

    /// La CSR PEM contiene il nome `needle` nel DER (SAN).
    fn csr_contains(pem: &str, needle: &str) -> bool {
        let b64: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
        let der = data_encoding::BASE64.decode(b64.as_bytes()).unwrap();
        der.windows(needle.len()).any(|w| w == needle.as_bytes())
    }

    #[tokio::test]
    #[serial]
    async fn ensure_poi_https_e_http() {
        let dir = temp_dir();
        crate::cert::load_or_generate(&dir).unwrap();
        let spki = spki_base64(&load_key_pair(&dir).unwrap());
        let (chain, ca_pem) = issue_fresh(&dir, 90);
        let (relay, _mock) = start_relay_std(
            StatusCode::OK,
            spki,
            vec![(StatusCode::OK, relay_body(&chain, ZONE, days_from_now(90)))],
        )
        .await;
        store_token(&dir, &relay);
        reset_installed();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        ensure(&dir, &relay, port, false).await.unwrap();

        let host = lan_hostname("127.0.0.1", SLOT, ZONE);
        assert_eq!(https_base("127.0.0.1", port), Some(format!("https://{host}:{port}")));

        let app = Router::new().route("/health", get(|| async { "ok" }));
        let cancel = CancellationToken::new();
        tokio::spawn(serve_http(listener, app, cancel.clone()));

        let addr: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
        let client = reqwest::Client::builder()
            .add_root_certificate(reqwest::Certificate::from_pem(ca_pem.as_bytes()).unwrap())
            .resolve(&host, addr)
            // Con HTTP(S)_PROXY nell'ambiente il proxy riceverebbe un nome che non sa risolvere.
            .no_proxy()
            .build()
            .unwrap();
        let https = client.get(format!("https://{host}:{port}/health")).send().await.unwrap();
        assert_eq!(https.status(), reqwest::StatusCode::OK);

        let http = client.get(format!("http://127.0.0.1:{port}/health")).send().await.unwrap();
        assert_eq!(http.status(), reqwest::StatusCode::OK);

        cancel.cancel();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    #[serial]
    async fn handshake_porta_la_prova_e_un_401_toglie_il_token() {
        let dir = temp_dir();
        crate::cert::load_or_generate(&dir).unwrap();
        let key = load_key_pair(&dir).unwrap();
        let (relay, mock) = start_relay_std(StatusCode::UNAUTHORIZED, spki_base64(&key), vec![]).await;
        store_token(&dir, &relay);
        reset_installed();

        assert!(ensure(&dir, &relay, 0, false).await.is_err());
        assert!(!crate::remote::relay_token_path(&dir, &relay).exists());

        let auth = mock.auth.lock().unwrap().clone();
        let parts: Vec<&str> = auth.split(' ').collect();
        let node = crate::remote::load_or_generate_secret_key(&dir.join("secret_key")).unwrap().public();
        assert_eq!(parts[..3], ["DropLink", node.to_string().as_str(), "1.00"]);
        let message = droplink_proto::lan_cert_message(&hex::encode(Sha256::digest(key.public_key_der())));
        let sig = <[u8; 64]>::try_from(hex::decode(parts[3]).unwrap()).unwrap();
        node.verify(message.as_bytes(), &iroh::Signature::from_bytes(&sig)).unwrap();
    }

    #[tokio::test]
    #[serial]
    async fn secondo_ensure_non_chiama_il_relay() {
        let dir = temp_dir();
        crate::cert::load_or_generate(&dir).unwrap();
        let spki = spki_base64(&load_key_pair(&dir).unwrap());
        let (chain, _) = issue_fresh(&dir, 90);
        let (relay, mock) = start_relay_std(
            StatusCode::OK,
            spki,
            vec![(StatusCode::OK, relay_body(&chain, ZONE, days_from_now(90)))],
        )
        .await;
        store_token(&dir, &relay);
        reset_installed();

        ensure(&dir, &relay, 0, false).await.unwrap();
        ensure(&dir, &relay, 0, false).await.unwrap();
        assert_eq!(mock.handshake_calls.load(Ordering::SeqCst), 1);
        assert_eq!(mock.post_calls.load(Ordering::SeqCst), 1);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    #[serial]
    async fn certificato_di_altra_zona_non_si_installa() {
        let dir = temp_dir();
        crate::cert::load_or_generate(&dir).unwrap();
        let spki = spki_base64(&load_key_pair(&dir).unwrap());
        let (chain, _) = issue_fresh(&dir, 90);
        let (relay, _mock) = start_relay_std(
            StatusCode::OK,
            spki,
            vec![(StatusCode::OK, relay_body(&chain, "lan.altra", days_from_now(90)))],
        )
        .await;
        store_token(&dir, &relay);
        reset_installed();

        let err = ensure(&dir, &relay, 0, false).await.unwrap_err();
        assert!(format!("{err:#}").contains("non copre"), "{err:#}");
        assert!(slot().load_full().is_none());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    #[serial]
    async fn relay_429_senza_certificato_salvato_e_errore() {
        let dir = temp_dir();
        crate::cert::load_or_generate(&dir).unwrap();
        let spki = spki_base64(&load_key_pair(&dir).unwrap());
        let (relay, mock) =
            start_relay_std(StatusCode::OK, spki, vec![(StatusCode::TOO_MANY_REQUESTS, String::new())]).await;
        store_token(&dir, &relay);
        reset_installed();

        let err = ensure(&dir, &relay, 0, false).await.unwrap_err();
        assert!(format!("{err:#}").contains("429"));
        assert!(format!("{err:#}").contains("120"), "Retry-After nel messaggio");
        assert_eq!(mock.post_calls.load(Ordering::SeqCst), 1);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    #[serial]
    async fn assegnazione_409_con_altro_slot_poi_successo() {
        let dir = temp_dir();
        crate::cert::load_or_generate(&dir).unwrap();
        let spki = spki_base64(&load_key_pair(&dir).unwrap());
        let (chain, _) =
            issue_valid(&dir, "*.newslot22.other.test", days_from_now(-1), days_from_now(90));
        let (relay, mock) = start_relay_std(
            StatusCode::OK,
            spki,
            vec![
                (StatusCode::CONFLICT, assignment_json("other.test", "newslot22")),
                (StatusCode::OK, relay_body(&chain, "other.test", days_from_now(90))),
            ],
        )
        .await;
        store_token(&dir, &relay);
        reset_installed();

        ensure(&dir, &relay, 0, false).await.unwrap();
        assert_eq!(mock.handshake_calls.load(Ordering::SeqCst), 1);
        assert_eq!(mock.post_calls.load(Ordering::SeqCst), 2);
        let csrs = mock.csrs.lock().unwrap().clone();
        assert!(csr_contains(&csrs[0], &format!("*.{SLOT}.{ZONE}")), "prima CSR con lo slot del handshake");
        assert!(csr_contains(&csrs[1], "*.newslot22.other.test"), "seconda CSR con slot e zona del 409");
        assert!(https_base("127.0.0.1", 443).unwrap().contains("newslot22.other.test"));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    #[serial]
    async fn assegnazione_409_due_volte_e_errore() {
        let dir = temp_dir();
        crate::cert::load_or_generate(&dir).unwrap();
        let spki = spki_base64(&load_key_pair(&dir).unwrap());
        let (relay, mock) = start_relay_std(
            StatusCode::OK,
            spki,
            vec![(StatusCode::CONFLICT, assignment_json(ZONE, "newslot22"))],
        )
        .await;
        store_token(&dir, &relay);
        reset_installed();

        assert!(ensure(&dir, &relay, 0, false).await.is_err());
        assert_eq!(mock.post_calls.load(Ordering::SeqCst), 2);
        assert!(https_base("127.0.0.1", 443).is_none());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    #[serial]
    async fn handshake_503_e_errore_senza_https() {
        let dir = temp_dir();
        crate::cert::load_or_generate(&dir).unwrap();
        let spki = spki_base64(&load_key_pair(&dir).unwrap());
        let (relay, mock) = start_relay_std(StatusCode::SERVICE_UNAVAILABLE, spki, vec![]).await;
        store_token(&dir, &relay);
        reset_installed();

        assert!(ensure(&dir, &relay, 0, false).await.is_err());
        assert_eq!(mock.handshake_calls.load(Ordering::SeqCst), 1);
        assert_eq!(mock.post_calls.load(Ordering::SeqCst), 0);
        assert!(https_base("127.0.0.1", 443).is_none());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    #[serial]
    async fn a_meta_vita_chiama_il_relay_e_se_il_rinnovo_fallisce_resta_installato() {
        let dir = temp_dir();
        crate::cert::load_or_generate(&dir).unwrap();
        let spki = spki_base64(&load_key_pair(&dir).unwrap());
        // Emesso 4 giorni fa, scade tra 2: metà vita superata.
        let (chain, _) = issue_valid(&dir, &format!("*.{SLOT}.{ZONE}"), days_from_now(-4), days_from_now(2));
        store_cert(&dir, &chain);
        let (relay, mock) =
            start_relay_std(StatusCode::OK, spki, vec![(StatusCode::TOO_MANY_REQUESTS, String::new())]).await;
        store_token(&dir, &relay);
        reset_installed();

        assert!(ensure(&dir, &relay, 0, false).await.is_err());
        assert_eq!(mock.post_calls.load(Ordering::SeqCst), 1, "il rinnovo viene tentato");
        assert!(https_base("127.0.0.1", 443).is_some(), "il certificato in scadenza resta installato");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    #[serial]
    async fn sotto_meta_vita_non_chiama_il_relay() {
        let dir = temp_dir();
        crate::cert::load_or_generate(&dir).unwrap();
        let spki = spki_base64(&load_key_pair(&dir).unwrap());
        // Emesso 1 giorno fa, scade tra 5: metà vita tra 2 giorni.
        let (chain, _) = issue_valid(&dir, &format!("*.{SLOT}.{ZONE}"), days_from_now(-1), days_from_now(5));
        store_cert(&dir, &chain);
        let (relay, mock) = start_relay_std(StatusCode::OK, spki, vec![]).await;
        store_token(&dir, &relay);
        reset_installed();

        ensure(&dir, &relay, 0, false).await.unwrap();
        assert_eq!(mock.handshake_calls.load(Ordering::SeqCst), 0);
        assert_eq!(mock.post_calls.load(Ordering::SeqCst), 0);
        assert!(https_base("127.0.0.1", 443).is_some());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    #[serial]
    async fn force_rinnova_anche_con_certificato_valido() {
        let dir = temp_dir();
        crate::cert::load_or_generate(&dir).unwrap();
        let spki = spki_base64(&load_key_pair(&dir).unwrap());
        let (chain, _) = issue_valid(&dir, &format!("*.{SLOT}.{ZONE}"), days_from_now(-1), days_from_now(5));
        store_cert(&dir, &chain);
        let (relay, mock) = start_relay_std(
            StatusCode::OK,
            spki,
            vec![(StatusCode::OK, relay_body(&chain, ZONE, days_from_now(5)))],
        )
        .await;
        store_token(&dir, &relay);
        reset_installed();

        ensure(&dir, &relay, 0, false).await.unwrap();
        assert_eq!(mock.post_calls.load(Ordering::SeqCst), 0, "certificato a inizio vita: nessuna rete");

        ensure(&dir, &relay, 0, true).await.unwrap();
        assert_eq!(mock.handshake_calls.load(Ordering::SeqCst), 1);
        assert_eq!(mock.post_calls.load(Ordering::SeqCst), 1);
        assert!(https_base("127.0.0.1", 443).is_some());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    #[serial]
    async fn force_con_relay_irraggiungibile_tiene_il_certificato_salvato() {
        let dir = temp_dir();
        crate::cert::load_or_generate(&dir).unwrap();
        let (chain, _) = issue_valid(&dir, &format!("*.{SLOT}.{ZONE}"), days_from_now(-1), days_from_now(5));
        store_cert(&dir, &chain);
        reset_installed();

        // Porta 1 su localhost: nessun relay in ascolto.
        assert!(ensure(&dir, "http://127.0.0.1:1", 0, true).await.is_err());
        assert!(https_base("127.0.0.1", 443).is_some(), "il certificato salvato non scaduto resta");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    #[serial]
    async fn handshake_con_altro_slot_e_post_fallita_toglie_il_certificato() {
        let dir = temp_dir();
        crate::cert::load_or_generate(&dir).unwrap();
        let spki = spki_base64(&load_key_pair(&dir).unwrap());
        // In metà vita: il rinnovo viene tentato, e il relay assegna un altro slot.
        let (chain, _) = issue_valid(&dir, &format!("*.{SLOT}.{ZONE}"), days_from_now(-4), days_from_now(2));
        store_cert(&dir, &chain);
        let (relay, _mock) = start_relay(
            StatusCode::OK,
            spki,
            assignment_json(ZONE, "otherslot1"),
            vec![(StatusCode::TOO_MANY_REQUESTS, String::new())],
        )
        .await;
        store_token(&dir, &relay);
        reset_installed();

        assert!(ensure(&dir, &relay, 0, false).await.is_err());
        assert!(https_base("127.0.0.1", 443).is_none(), "slot diverso: il certificato salvato va tolto");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    #[serial]
    async fn on_alert_non_toglie_il_certificato() {
        let dir = temp_dir();
        crate::cert::load_or_generate(&dir).unwrap();
        let spki = spki_base64(&load_key_pair(&dir).unwrap());
        let (chain, _) = issue_fresh(&dir, 90);
        let (relay, _mock) = start_relay_std(
            StatusCode::OK,
            spki,
            vec![(StatusCode::OK, relay_body(&chain, ZONE, days_from_now(90)))],
        )
        .await;
        store_token(&dir, &relay);
        reset_installed();
        ensure(&dir, &relay, 0, false).await.unwrap();

        on_alert(rustls::AlertDescription::HandshakeFailure);
        assert!(https_base("127.0.0.1", 443).is_some());

        on_alert(rustls::AlertDescription::BadCertificate);
        assert!(https_base("127.0.0.1", 443).is_some(), "BadCertificate sveglia il rinnovo, non toglie");
        assert!(tls_config().is_some());

        let _ = std::fs::remove_dir_all(dir);
    }

    /// IPv4 LAN della macchina che esegue i test; vuoto se non c'è rete.
    fn lan_ip() -> String {
        #[cfg(feature = "local-network")]
        return local_ip_address::local_ip().map(|ip| ip.to_string()).unwrap_or_default();
        #[cfg(not(feature = "local-network"))]
        String::new()
    }

    #[test]
    fn global_ipv6_solo_2000_3() {
        // Dipende dalla rete della macchina: se c'è, deve essere globale unicast.
        if let Some(ip) = global_ipv6(&lan_ip()) {
            assert_eq!(ip.segments()[0] & 0xe000, 0x2000, "{ip}");
        }
    }

    #[tokio::test]
    #[serial]
    async fn covers_host_solo_una_etichetta_nella_zona() {
        let dir = temp_dir();
        crate::cert::load_or_generate(&dir).unwrap();
        let spki = spki_base64(&load_key_pair(&dir).unwrap());
        let (chain, _) = issue_fresh(&dir, 90);
        let (relay, _mock) = start_relay_std(
            StatusCode::OK,
            spki,
            vec![(StatusCode::OK, relay_body(&chain, ZONE, days_from_now(90)))],
        )
        .await;
        store_token(&dir, &relay);
        reset_installed();
        assert!(!covers_host(&format!("127-0-0-1.{SLOT}.{ZONE}")), "nessun certificato installato");
        assert_eq!(https_base_v6(&lan_ip(), 443), None, "senza certificato niente nome IPv6");

        ensure(&dir, &relay, 0, false).await.unwrap();
        assert!(covers_host(&format!("127-0-0-1.{SLOT}.{ZONE}")));
        assert!(covers_host(&format!("127-0-0-1.{}.{}", SLOT.to_uppercase(), ZONE.to_uppercase())));
        assert!(!covers_host(&format!("x.{SLOT}.other.test")), "altra zona");
        assert!(!covers_host(&format!("a.b.{SLOT}.{ZONE}")), "due etichette");
        assert!(!covers_host(&format!(".{SLOT}.{ZONE}")), "etichetta vuota");

        // Il nome IPv6 globale è una sola etichetta: lo copre lo stesso certificato.
        let v6 = https_base("2001:db8::1", 443).unwrap();
        assert_eq!(v6, format!("https://2001-db8--1.{SLOT}.{ZONE}:443"));
        assert!(covers_host(&format!("2001-db8--1.{SLOT}.{ZONE}")));
        assert_eq!(https_base_v6(&lan_ip(), 443), global_ipv6(&lan_ip()).and_then(|ip| https_base(&ip.to_string(), 443)));

        let _ = std::fs::remove_dir_all(dir);
    }
}
