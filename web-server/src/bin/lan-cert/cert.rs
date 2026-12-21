//! `POST /api/cert/handshake`: slot della chiave. `POST /api/cert`: firma una CSR per
//! `*.<slot>.<ZONE>` via ACME DNS-01, solo se lo slot appartiene alla chiave della CSR.

use std::collections::HashMap;
use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::os::unix::fs::OpenOptionsExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use axum::extract::{ConnectInfo, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use droplink_proto::lan_cert_message;
use instant_acme::{AuthorizationStatus, ChallengeType, Identifier, NewOrder, OrderStatus, RetryPolicy};
use serde::Deserialize;
use serde_json::json;
use x509_parser::extensions::{GeneralName, ParsedExtension};
use x509_parser::oid_registry::{OID_EC_P256, OID_KEY_TYPE_EC_PUBLIC_KEY};
use x509_parser::pem::parse_x509_pem;
use x509_parser::prelude::{FromDer, SubjectPublicKeyInfo, X509CertificationRequest};

use crate::slots::{self, Table};
use crate::token::{signed, token_born};
use crate::AppState;

/// Per IP sorgente e per finestra: assegnazioni di slot e ordini ACME nuovi.
pub const RATE_MAX: u32 = 5;
/// Ordini ACME nuovi in totale nella finestra.
pub const RATE_GLOBAL_MAX: u32 = 20;
pub const RATE_WINDOW: std::time::Duration = std::time::Duration::from_secs(3600);
/// Tempo massimo di un ordine ACME.
pub const ORDER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
const WEEK: i64 = 7 * 86400;
/// Slot nuovi a settimana per sorgente: una sola non consuma il budget di tutte.
const NEW_SLOTS_PER_SOURCE: usize = 5;
/// Chiave del contatore globale degli ordini.
const GLOBAL: IpAddr = IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED);

/// Durata massima di un certificato del profilo: vale come scadenza quando l'esito di un
/// ordine è incerto. `shortlived` dura circa 160 ore; gli altri profili al massimo 90 giorni.
fn max_lifetime(profile: &str) -> i64 {
    if profile == "shortlived" { 7 * 86400 } else { 90 * 86400 }
}

#[derive(Deserialize)]
pub struct HandshakeRequest {
    /// base64 della SubjectPublicKeyInfo DER.
    pub spki: String,
}

#[derive(Deserialize)]
pub struct CertRequest {
    pub csr: String,
}

fn error(code: StatusCode, msg: impl std::fmt::Display) -> Response {
    (code, Json(json!({ "error": msg.to_string() }))).into_response()
}

fn too_many(retry: u64) -> Response {
    let mut resp = error(StatusCode::TOO_MANY_REQUESTS, "rate limit");
    resp.headers_mut().insert(header::RETRY_AFTER, retry.into());
    resp
}

fn conflict(zone: &str, slot: &str) -> Response {
    (StatusCode::CONFLICT, Json(json!({ "zone": zone, "slot": slot }))).into_response()
}

fn no_zone() -> Response {
    error(StatusCode::SERVICE_UNAVAILABLE, "zona non configurata")
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `X-Real-IP` (impostato da NPM) se presente, altrimenti l'IP della connessione.
fn client_ip(headers: &HeaderMap, peer: SocketAddr) -> IpAddr {
    headers
        .get("x-real-ip")
        .and_then(|v| v.to_str().ok()?.parse().ok())
        .unwrap_or(peer.ip())
}

pub async fn post_handshake(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<HandshakeRequest>,
) -> Response {
    let zone = &state.zone.name;
    if zone.is_empty() {
        return no_zone();
    }
    let Some(spki) = data_encoding::BASE64.decode(req.spki.as_bytes()).ok().filter(|d| {
        matches!(SubjectPublicKeyInfo::from_der(d), Ok((rest, _)) if rest.is_empty())
    }) else {
        return error(StatusCode::BAD_REQUEST, "spki non valida");
    };
    let fp = slots::fingerprint(&spki);
    if !admitted(state.relay.as_ref(), &headers, &fp) {
        return error(StatusCode::UNAUTHORIZED, "ammissione non valida");
    }
    match slot_for(&state, &fp, client_ip(&headers, peer)) {
        Ok(slot) => Json(json!({ "zone": zone, "slot": slot })).into_response(),
        Err(resp) => resp,
    }
}

/// Prova di ammissione: `Authorization: DropLink <node_id> <token> <firma>`. Il token è quello
/// che `relay` ha dato a `node_id` (protocollo remoto §6). La firma è di `node_id` su
/// `lan_cert_message(fp)`: la prova vale solo per questa chiave del certificato.
fn admitted(relay: Option<&iroh::EndpointId>, headers: &HeaderMap, fp: &str) -> bool {
    let check = || {
        let mut parts = headers.get(header::AUTHORIZATION)?.to_str().ok()?.strip_prefix("DropLink ")?.split(' ');
        let (node_id, token, sig) = (parts.next()?.parse().ok()?, parts.next()?, parts.next()?);
        token_born(relay?, &node_id, token)?;
        signed(&node_id, &lan_cert_message(fp), sig).then_some(())
    };
    check().is_some()
}

/// Slot della chiave `fp`: quello assegnato, o quello prenotato. Altrimenti prenota un
/// candidato per 10 minuti: conta nel limite per IP, ma non assegna e non conta nel tetto.
fn slot_for(state: &AppState, fp: &str, ip: IpAddr) -> Result<String, Response> {
    let now = unix_now();
    let mut table = lock(&state.table);
    if let Some(slot) = table.held(fp, now) {
        return Ok(slot);
    }
    check_rate(&state.assign_limiter, rate_key(ip), RATE_MAX, Instant::now()).map_err(too_many)?;
    let new_allowed = new_slot_allowed(state.new_slots_per_week, &table, now, ip);
    let slot = table.reserve(fp, now, new_allowed).ok_or_else(|| too_many(3600))?;
    save(state, &table)?;
    Ok(slot)
}

fn new_slot_allowed(per_week: usize, table: &Table, now: i64, ip: IpAddr) -> bool {
    let (since, source) = (now - WEEK, rate_key(ip).to_string());
    let by_source = table.slots.values().filter(|s| s.created >= since && s.source == source).count();
    table.created_since(since) < per_week && by_source < NEW_SLOTS_PER_SOURCE
}

fn save(state: &AppState, table: &Table) -> Result<(), Response> {
    table.save(&state.data_dir.join("slots.json")).map_err(|e| {
        tracing::error!("lan-cert: salvataggio tabella: {e:#}");
        error(StatusCode::INTERNAL_SERVER_ERROR, "tabella non salvata")
    })
}

/// Una riga JSON per assegnazione, riassegnazione ed emissione, in append su `audit.log` (0600).
fn audit(state: &AppState, event: &str, slot: &str, fp: &str, ip: IpAddr) {
    let line = json!({ "ts": unix_now(), "event": event, "slot": slot, "spki_sha256": fp, "ip": ip.to_string() });
    tracing::info!("audit {line}");
    let file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(state.data_dir.join("audit.log"));
    if let Err(e) = file.and_then(|mut f| writeln!(f, "{line}")) {
        tracing::error!("lan-cert: audit log: {e}");
    }
}

/// Il lavoro gira in un task: se il client chiude la connessione, l'ordine arriva comunque
/// alla contabilità (quota, commit dello slot, rimozione del TXT).
pub async fn post_cert(
    state: State<Arc<AppState>>,
    peer: ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    req: Json<CertRequest>,
) -> Response {
    tokio::spawn(issue(state, peer, headers, req))
        .await
        .unwrap_or_else(|e| error(StatusCode::INTERNAL_SERVER_ERROR, e))
}

async fn issue(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<CertRequest>,
) -> Response {
    let zone = &state.zone.name;
    if zone.is_empty() {
        return no_zone();
    }
    let (fp, names, der) = match parse_csr(&req.csr) {
        Ok(v) => v,
        Err(e) => return error(StatusCode::BAD_REQUEST, e),
    };
    if !admitted(state.relay.as_ref(), &headers, &fp) {
        return error(StatusCode::UNAUTHORIZED, "ammissione non valida");
    }
    let ip = client_ip(&headers, peer);
    let slot = match slot_for(&state, &fp, ip) {
        Ok(slot) => slot,
        Err(resp) => return resp,
    };
    if state.zone.blocked.contains(&slot) {
        return error(StatusCode::FORBIDDEN, "slot bloccato");
    }
    if !san_matches(&names, &slot, zone) {
        return conflict(zone, &slot);
    }
    let path = state.data_dir.join("certs").join(format!("{slot}.pem"));
    if let Some(resp) = cached(&path, &fp, &slot, zone) {
        return resp;
    }

    let now = Instant::now();
    let limits = check_rate(&state.limiter, rate_key(ip), RATE_MAX, now)
        .and_then(|()| check_rate(&state.limiter, GLOBAL, RATE_GLOBAL_MAX, now));
    if let Err(retry) = limits {
        return too_many(retry);
    }
    // Una richiesta che non apre un ordine ACME non conta nel tetto globale.
    // Un ordine aperto conta sempre, anche se fallisce.
    let uncount = || {
        if let Some((_, n)) = lock(&state.limiter).get_mut(&GLOBAL) {
            *n = n.saturating_sub(1);
        }
    };

    let _guard = state.order_lock.lock().await;
    // Lo slot deve essere ancora della chiave. `touch` lo blocca durante l'ordine.
    {
        let now = unix_now();
        let mut table = lock(&state.table);
        if !table.touch(&fp, &slot, now) {
            drop(table);
            uncount();
            return match slot_for(&state, &fp, ip) {
                Ok(slot) => conflict(zone, &slot),
                Err(resp) => resp,
            };
        }
        if !table.slots.contains_key(&slot) && !new_slot_allowed(state.new_slots_per_week, &table, now, ip) {
            drop(table);
            uncount();
            return too_many(3600);
        }
        if let Err(resp) = save(&state, &table) {
            return resp;
        }
    }
    if let Some(resp) = cached(&path, &fp, &slot, zone) {
        uncount();
        return resp;
    }
    let finalized = AtomicBool::new(false);
    let result = tokio::time::timeout(ORDER_TIMEOUT, order(&state, &slot, &der, &finalized)).await;
    lock(&state.zone.txt).remove(&slot);
    let (chain, err) = match result {
        Ok(Ok(chain)) => (Some(chain), String::new()),
        Ok(Err(e)) => (None, format!("acme: {e:#}")),
        Err(_) => (None, "acme: timeout".to_owned()),
    };
    let now = unix_now();
    let na = chain.as_deref().and_then(validity).map(|(_, na)| na);
    if chain.is_none() && !finalized.load(Ordering::SeqCst) {
        return error(StatusCode::BAD_GATEWAY, err);
    }
    // Ordine riuscito, o finalizzato con esito incerto: lo slot passa comunque alla chiave.
    // Senza `not_after` vale la durata massima del profilo.
    let event = {
        let mut table = lock(&state.table);
        let event = table.commit(&fp, &slot, now, na.unwrap_or(now + max_lifetime(&state.profile)));
        if event == "assign" {
            if let Some(s) = table.slots.get_mut(&slot) {
                s.source = rate_key(ip).to_string();
            }
        }
        if let Err(resp) = save(&state, &table) {
            return resp;
        }
        event
    };
    match (chain, na) {
        (Some(chain), Some(na)) => {
            audit(&state, event, &slot, &fp, ip);
            if let Err(e) = std::fs::write(&path, &chain) {
                tracing::warn!("lan-cert: scrittura cache {}: {e}", path.display());
            }
            ok(chain, na, zone)
        }
        _ => {
            audit(&state, &format!("{event}-uncertain"), &slot, &fp, ip);
            error(StatusCode::BAD_GATEWAY, if err.is_empty() { "acme: catena non leggibile".to_owned() } else { err })
        }
    }
}

/// La CSR chiede esattamente `*.<slot>.<zone>`.
fn san_matches(names: &[String], slot: &str, zone: &str) -> bool {
    names == [format!("*.{slot}.{zone}")]
}

/// Verifica la firma della CSR. Restituisce fingerprint SPKI, SAN DNS (gli altri tipi come
/// stringa vuota, così il confronto fallisce) e DER.
fn parse_csr(pem: &str) -> Result<(String, Vec<String>, Vec<u8>), &'static str> {
    let (_, pem) = parse_x509_pem(pem.as_bytes()).map_err(|_| "CSR: PEM non valido")?;
    let (_, csr) = X509CertificationRequest::from_der(&pem.contents).map_err(|_| "CSR: DER non valido")?;
    csr.verify_signature().map_err(|_| "CSR: firma non valida")?;
    // Let's Encrypt accetta anche altre chiavi, ma il contratto è P-256: rifiutare qui
    // evita ordini destinati a fallire.
    let alg = &csr.certification_request_info.subject_pki.algorithm;
    let curve = alg.parameters.as_ref().and_then(|p| p.as_oid().ok());
    if alg.algorithm != OID_KEY_TYPE_EC_PUBLIC_KEY || curve != Some(OID_EC_P256) {
        return Err("CSR: la chiave deve essere ECDSA P-256");
    }
    let fp = slots::fingerprint(csr.certification_request_info.subject_pki.raw);
    let names = csr
        .requested_extensions()
        .into_iter()
        .flatten()
        .filter_map(|ext| match ext {
            ParsedExtension::SubjectAlternativeName(san) => Some(&san.general_names),
            _ => None,
        })
        .flatten()
        .map(|gn| match gn {
            GeneralName::DNSName(n) => n.to_ascii_lowercase(),
            _ => String::new(),
        })
        .collect();
    Ok((fp, names, pem.contents.clone()))
}

/// Risposta 200 dal certificato in cache, se è della chiave `fp`, copre `*.<slot>.<zone>`
/// (dopo un cambio di zona la cache ha ancora il nome vecchio) e resta più di metà della sua durata.
fn cached(path: &std::path::Path, fp: &str, slot: &str, zone: &str) -> Option<Response> {
    let chain = std::fs::read_to_string(path).ok()?;
    let (_, pem) = parse_x509_pem(chain.as_bytes()).ok()?;
    let leaf = pem.parse_x509().ok()?;
    if slots::fingerprint(leaf.public_key().raw) != fp {
        return None;
    }
    let names: Vec<String> = leaf
        .subject_alternative_name()
        .ok()??
        .value
        .general_names
        .iter()
        .filter_map(|n| match n {
            GeneralName::DNSName(d) => Some(d.to_string()),
            _ => None,
        })
        .collect();
    if !san_matches(&names, slot, zone) {
        return None;
    }
    let (nb, na) = validity(&chain)?;
    reusable(nb, na, unix_now()).then(|| ok(chain, na, zone))
}

/// Resta più di metà della durata `not_before`..`not_after`.
fn reusable(not_before: i64, not_after: i64, now: i64) -> bool {
    not_after - now > (not_after - not_before) / 2
}

/// `(not_before, not_after)` Unix del primo certificato della catena.
fn validity(chain: &str) -> Option<(i64, i64)> {
    let (_, pem) = parse_x509_pem(chain.as_bytes()).ok()?;
    let cert = pem.parse_x509().ok()?;
    Some((cert.validity().not_before.timestamp(), cert.validity().not_after.timestamp()))
}

fn ok(chain: String, not_after: i64, zone: &str) -> Response {
    let rfc3339 = time::OffsetDateTime::from_unix_timestamp(not_after)
        .ok()
        .and_then(|t| t.format(&time::format_description::well_known::Rfc3339).ok())
        .unwrap_or_default();
    Json(json!({ "chain_pem": chain, "not_after": rfc3339, "zone": zone })).into_response()
}

/// IPv6: un client controlla in genere un intero /64, quindi la chiave è il /64.
fn rate_key(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => std::net::Ipv6Addr::from(u128::from(v6) & !((1u128 << 64) - 1)).into(),
        v4 => v4,
    }
}

/// Conta un evento per `key`. `Err(secondi)` se la finestra ne ha già `max`.
/// La chiave `0.0.0.0` conta il totale.
fn check_rate(limiter: &Mutex<HashMap<IpAddr, (Instant, u32)>>, key: IpAddr, max: u32, now: Instant) -> Result<(), u64> {
    let mut map = lock(limiter);
    map.retain(|_, (start, _)| now.duration_since(*start) < RATE_WINDOW);
    let (start, count) = map.entry(key).or_insert((now, 0));
    if *count >= max {
        return Err((RATE_WINDOW - now.duration_since(*start)).as_secs().max(1));
    }
    *count += 1;
    Ok(())
}

/// `finalized` vero alla fine = esito incerto: la finalizzazione è partita e Let's Encrypt
/// non l'ha rifiutata esplicitamente.
async fn order(state: &AppState, slot: &str, csr_der: &[u8], finalized: &AtomicBool) -> anyhow::Result<String> {
    let ident = [Identifier::Dns(format!("*.{slot}.{}", state.zone.name))];
    let mut new_order = NewOrder::new(&ident);
    if !state.profile.is_empty() {
        new_order = new_order.profile(&state.profile);
    }
    let mut order = state.account.new_order(&new_order).await?;
    let mut authzs = order.authorizations();
    while let Some(authz) = authzs.next().await {
        let mut authz = authz?;
        if authz.status != AuthorizationStatus::Pending {
            continue;
        }
        let mut challenge = authz
            .challenge(ChallengeType::Dns01)
            .ok_or_else(|| anyhow::anyhow!("nessuna challenge dns-01"))?;
        let value = challenge.key_authorization().dns_value();
        lock(&state.zone.txt).insert(slot.to_owned(), value);
        challenge.set_ready().await?;
    }
    let status = order.poll_ready(&RetryPolicy::default()).await?;
    anyhow::ensure!(status == OrderStatus::Ready, "stato ordine {status:?}");
    finalize(order.finalize_csr(csr_der), finalized).await?;
    Ok(order.poll_certificate(&RetryPolicy::default()).await?)
}

/// Esegue la finalizzazione. Da qui in poi un timeout o un errore di rete lasciano l'esito
/// incerto (`finalized` vero). Un problem document di Let's Encrypt è un rifiuto: nessun
/// certificato emesso, `finalized` torna falso.
async fn finalize(
    request: impl std::future::Future<Output = Result<(), instant_acme::Error>>,
    finalized: &AtomicBool,
) -> Result<(), instant_acme::Error> {
    finalized.store(true, Ordering::SeqCst);
    let result = request.await;
    if let Err(instant_acme::Error::Api(_)) = result {
        finalized.store(false, Ordering::SeqCst);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::PublicKeyData;

    const ZONE: &str = "lan.test";

    /// CSR firmata da una chiave nuova. Restituisce PEM e fingerprint della chiave.
    fn csr(san: &str) -> (String, String) {
        let key = rcgen::KeyPair::generate().unwrap();
        let fp = slots::fingerprint(&key.subject_public_key_info());
        let params = rcgen::CertificateParams::new(vec![san.to_owned()]).unwrap();
        (params.serialize_request(&key).unwrap().pem().unwrap(), fp)
    }

    #[test]
    fn ammesso_solo_con_token_del_relay_e_firma_su_questa_chiave() {
        let (relay, node) = (iroh::SecretKey::generate(), iroh::SecretKey::generate());
        let sign = |key: &iroh::SecretKey, text: String| hex::encode(key.sign(text.as_bytes()).to_bytes());
        let token = |by: &iroh::SecretKey| format!("7.{}", sign(by, crate::token::derp_message(&node.public(), 7)));
        let auth = |token: String, fp: &str| {
            let value = format!("DropLink {} {token} {}", node.public(), sign(&node, lan_cert_message(fp)));
            HeaderMap::from_iter([(header::AUTHORIZATION, value.parse().unwrap())])
        };
        let relay_id = relay.public();
        assert!(admitted(Some(&relay_id), &auth(token(&relay), "fp"), "fp"));
        // Senza intestazione, senza chiave del relay, token di un altro relay, firma su un'altra chiave.
        assert!(!admitted(Some(&relay_id), &HeaderMap::new(), "fp"));
        assert!(!admitted(None, &auth(token(&relay), "fp"), "fp"));
        assert!(!admitted(Some(&relay_id), &auth(token(&node), "fp"), "fp"));
        assert!(!admitted(Some(&relay_id), &auth(token(&relay), "altra"), "fp"));
    }

    #[test]
    fn nuovi_slot_limitati_per_sorgente() {
        let ip: IpAddr = "203.0.113.7".parse().unwrap();
        let mut table = Table::default();
        for i in 0..NEW_SLOTS_PER_SOURCE {
            assert!(new_slot_allowed(40, &table, WEEK, ip));
            let slot = format!("slot{i}");
            table.commit("fp", &slot, WEEK, WEEK * 2);
            table.slots.get_mut(&slot).unwrap().source = rate_key(ip).to_string();
        }
        assert!(!new_slot_allowed(40, &table, WEEK, ip));
        assert!(new_slot_allowed(40, &table, WEEK, "198.51.100.1".parse().unwrap()));
        // Passata una settimana la sorgente torna ad avere quota.
        assert!(new_slot_allowed(40, &table, WEEK * 2 + 1, ip));
    }

    #[test]
    fn csr_parsed_with_key_fingerprint() {
        let (pem, fp) = csr("*.aaaaaaaaaa.lan.test");
        let (got, names, _) = parse_csr(&pem).unwrap();
        assert_eq!(got, fp);
        assert_eq!(names, ["*.aaaaaaaaaa.lan.test"]);
        assert!(parse_csr("garbage").is_err());
    }

    #[test]
    fn slot_of_another_key_is_conflict() {
        let mut table = Table::default();
        let slot_a = table.reserve("fp-a", 1_000, true).unwrap();
        let (pem_b, fp_b) = csr(&format!("*.{slot_a}.{ZONE}"));
        let slot_b = table.reserve(&fp_b, 1_000, true).unwrap();
        let (_, names, _) = parse_csr(&pem_b).unwrap();
        // La chiave B chiede lo slot di A: niente emissione, 409 con lo slot di B.
        assert!(!san_matches(&names, &slot_b, ZONE));
        assert!(!table.touch(&fp_b, &slot_a, 1_000));
        assert!(san_matches(&[format!("*.{slot_b}.{ZONE}")], &slot_b, ZONE));
        // Zona diversa: 409.
        assert!(!san_matches(&[format!("*.{slot_b}.old.test")], &slot_b, ZONE));
    }

    #[test]
    fn csr_key_must_be_p256() {
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P384_SHA384).unwrap();
        let params = rcgen::CertificateParams::new(vec!["*.aaaaaaaaaa.lan.test".to_owned()]).unwrap();
        let pem = params.serialize_request(&key).unwrap().pem().unwrap();
        assert_eq!(parse_csr(&pem).unwrap_err(), "CSR: la chiave deve essere ECDSA P-256");
    }

    #[test]
    fn cache_reused_only_above_half_lifetime() {
        let (nb, na) = (0, 6 * 86400);
        assert!(reusable(nb, na, 3 * 86400 - 60));
        assert!(!reusable(nb, na, 3 * 86400 + 60));
    }

    #[test]
    fn uncertain_order_uses_profile_max_lifetime() {
        assert_eq!(max_lifetime(""), 90 * 86400);
        assert_eq!(max_lifetime("shortlived"), 7 * 86400);
        // Esito incerto: lo slot resta della chiave fino a max_lifetime + FREE_AFTER.
        let mut table = Table::default();
        let slot = table.reserve("fp", 0, true).unwrap();
        table.commit("fp", &slot, 0, max_lifetime(""));
        assert_eq!(table.held("fp", max_lifetime("") + slots::FREE_AFTER - 1), Some(slot.clone()));
        assert_ne!(table.held("fp", max_lifetime("") + slots::FREE_AFTER), Some(slot));
    }

    #[tokio::test]
    async fn conflict_body_has_zone_and_slot() {
        let resp = conflict(ZONE, "bbbbbbbbbb");
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!((body["zone"].as_str(), body["slot"].as_str()), (Some(ZONE), Some("bbbbbbbbbb")));
        assert_eq!(no_zone().status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn finalize_rejection_is_failure_not_uncertain() {
        let problem: instant_acme::Problem =
            serde_json::from_str(r#"{"type":"urn:ietf:params:acme:error:badCSR","status":400}"#).unwrap();
        let flag = AtomicBool::new(false);
        // Rifiuto di Let's Encrypt: ordine fallito.
        assert!(finalize(async { Err(instant_acme::Error::Api(problem)) }, &flag).await.is_err());
        assert!(!flag.load(Ordering::SeqCst));
        // Errore di rete: esito incerto.
        assert!(finalize(async { Err(instant_acme::Error::Str("rete")) }, &flag).await.is_err());
        assert!(flag.load(Ordering::SeqCst));
        // Timeout durante la richiesta: il flag resta vero.
        let flag = AtomicBool::new(false);
        let pending = finalize(std::future::pending(), &flag);
        assert!(tokio::time::timeout(std::time::Duration::from_millis(10), pending).await.is_err());
        assert!(flag.load(Ordering::SeqCst));
    }

    #[test]
    fn rate_limit() {
        let limiter = Mutex::default();
        let ip: IpAddr = "203.0.113.7".parse().unwrap();
        let now = Instant::now();
        for _ in 0..RATE_MAX {
            assert!(check_rate(&limiter, ip, RATE_MAX, now).is_ok());
        }
        assert_eq!(check_rate(&limiter, ip, RATE_MAX, now), Err(RATE_WINDOW.as_secs()));
        assert!(check_rate(&limiter, "203.0.113.8".parse().unwrap(), RATE_MAX, now).is_ok());
        let v6 = |s: &str| rate_key(s.parse().unwrap());
        assert_eq!(v6("2001:db8::1"), v6("2001:db8::ffff:2"));
        assert_ne!(v6("2001:db8::1"), v6("2001:db8:0:1::1"));
    }
}
