use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Json, Redirect, Response};
use bytes::Bytes;
use droplink_proto::limits::BROWSER_TOKEN_TTL;
use droplink_proto::stream::{self, Header, Request, Status};
use droplink_proto::{normalize_code, ErrorCode};
use iroh::endpoint::{RecvStream, TransportAddrUsage};
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayUrl, TransportAddr};
use metrics::{counter, gauge, histogram};
use tracing::{info, warn};

use crate::bootstrap::{self, ShareCtx};
use crate::client_ip::Client;
use crate::i18n;
use crate::metrics::{record_brute_force, record_download_failure};
use crate::state::AppState;
use crate::templates;

/// Tempo per arrivare all'intestazione del file, dalla connessione al mittente (§7).
const SETUP_TIMEOUT: Duration = Duration::from_secs(30);

const STORE_MACOS: &str = "https://apps.apple.com/it/app/droplink/id6744749117?mt=12";
const STORE_WINDOWS: &str = "https://apps.microsoft.com/detail/9ndjb6t120sd";
const STORE_IOS: &str = "https://apps.apple.com/it/app/droplink/id6744749117";
const STORE_ANDROID: &str = ""; // placeholder — da aggiornare quando disponibile
const STORE_LINUX: &str = "";   // placeholder — da aggiornare quando disponibile

#[derive(Debug, Clone, Copy, PartialEq)]
enum OsPlatform {
    MacOS,
    Windows,
    Ios,
    Android,
    Linux,
    Unknown,
}

impl OsPlatform {
    fn os_label(self) -> &'static str {
        match self {
            OsPlatform::MacOS => "macOS",
            OsPlatform::Windows => "Windows",
            OsPlatform::Ios => "iOS",
            OsPlatform::Android => "Android",
            OsPlatform::Linux => "Linux",
            OsPlatform::Unknown => "",
        }
    }

    fn store_url(self) -> &'static str {
        match self {
            OsPlatform::MacOS => STORE_MACOS,
            OsPlatform::Windows => STORE_WINDOWS,
            OsPlatform::Ios => STORE_IOS,
            OsPlatform::Android => STORE_ANDROID,
            OsPlatform::Linux => STORE_LINUX,
            OsPlatform::Unknown => "",
        }
    }
}

fn detect_os(headers: &HeaderMap) -> OsPlatform {
    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();

    if ua.contains("iphone") || ua.contains("ipad") || ua.contains("ipod") {
        OsPlatform::Ios
    } else if ua.contains("android") {
        OsPlatform::Android
    } else if ua.contains("macintosh") || ua.contains("mac os x") {
        OsPlatform::MacOS
    } else if ua.contains("windows") {
        OsPlatform::Windows
    } else if ua.contains("linux") {
        OsPlatform::Linux
    } else {
        OsPlatform::Unknown
    }
}

/// Errore non HTML, con corpo `{"code": ...}` (§7).
pub fn error(code: ErrorCode) -> Response {
    let status = match code {
        ErrorCode::InvalidMessage | ErrorCode::InvalidRequest => StatusCode::BAD_REQUEST,
        ErrorCode::PasswordRequired | ErrorCode::WrongPassword => StatusCode::UNAUTHORIZED,
        ErrorCode::NotFound => StatusCode::NOT_FOUND,
        ErrorCode::Gone => StatusCode::GONE,
        ErrorCode::RateLimited => StatusCode::TOO_MANY_REQUESTS,
        ErrorCode::RelayBusy => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, code_body(code)).into_response()
}

fn code_body(code: ErrorCode) -> Json<serde_json::Value> {
    Json(serde_json::json!({ "code": code }))
}

fn range_not_satisfiable(size: u64) -> Response {
    let headers = [
        (header::ACCEPT_RANGES, "bytes".to_string()),
        (header::CONTENT_RANGE, format!("bytes */{size}")),
    ];
    (StatusCode::RANGE_NOT_SATISFIABLE, headers, code_body(ErrorCode::InvalidRequest)).into_response()
}

/// Token del cookie `dl` (§7).
fn browser_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| pair.trim().strip_prefix("dl="))
}

fn build_share_ctx<'a>(
    share_id: &'a str,
    os: OsPlatform,
    has_password: bool,
    file_count: usize,
    total_size: u64,
) -> ShareCtx<'a> {
    let deep_link = if share_id.is_empty() {
        "droplink://".to_string()
    } else {
        format!("droplink://receive/{}", share_id)
    };
    ShareCtx {
        id: share_id,
        os: os.os_label(),
        store_url: os.store_url(),
        has_password,
        deep_link,
        file_count,
        total_size_fmt: format_size(total_size),
    }
}

fn dir_attr_for(lang: &str) -> &'static str {
    if i18n::is_rtl(lang) { "rtl" } else { "ltr" }
}

/// Riempie le parti comuni alle tre pagine.
fn render(template: &str, lang: &str, ctx: &ShareCtx<'_>) -> String {
    let tpl = templates::get();
    template
        .replace("{{LANG}}", lang)
        .replace("{{DIR}}", dir_attr_for(lang))
        .replace("{{BOOTSTRAP}}", &bootstrap::render(lang, dir_attr_for(lang), ctx))
        .replace("{{CSS}}", &tpl.shared_css)
        .replace("{{HIW_CSS}}", &tpl.hiw_css)
        .replace("{{BANNER_DOWNLOAD_BTN}}", &tpl.banner_download)
        .replace("{{HIW_PARTIAL}}", &tpl.hiw_partial)
}

/// GET /t/:code — pagina dei file, oppure modulo della password.
pub async fn share_landing(
    Client(ip): Client,
    Path(code): Path<String>,
    headers: HeaderMap,
    State(state): State<AppState>,
) -> Response {
    if state.limiters.page.check_key(&ip).is_err() {
        return error(ErrorCode::RateLimited);
    }
    // Il cookie vale solo sul percorso con il codice normalizzato.
    if let Some(normal) = normalize_code(&code).filter(|c| *c != code) {
        return Redirect::temporary(&format!("/t/{normal}")).into_response();
    }

    let start = Instant::now();
    let lang = i18n::detect_lang(&headers);
    let os = detect_os(&headers);
    let tpl = templates::get();
    let record = |result: &'static str| {
        counter!("droplink_landing_requests_total", "result" => result, "lang" => lang).increment(1);
        histogram!("droplink_landing_request_duration_seconds", "result" => result)
            .record(start.elapsed().as_secs_f64());
    };

    let found = state
        .shares()
        .get(&code)
        .map(|s| (s.files.clone(), s.has_password(), s.admits(browser_token(&headers))));
    let (files, has_password, admitted) = match found {
        Ok(found) => found,
        Err(err) => {
            record(if err == ErrorCode::Gone { "gone" } else { "not_found" });
            let html = render(&tpl.not_found, lang, &build_share_ctx(&code, os, false, 0, 0));
            return (error(err).status(), Html(html)).into_response();
        }
    };

    if !admitted {
        record("password_wall");
        let html = render(&tpl.password, lang, &build_share_ctx(&code, os, true, 0, 0));
        return Html(html.replace("{{SHARE_ID}}", &code)).into_response();
    }

    let files_html: String = files
        .iter()
        .map(|f| {
            // `id` è esadecimale: lo garantisce `register`.
            tpl.file_card
                .replace("{{EXT}}", &file_ext(&f.name))
                .replace("{{NAME}}", &html_escape(&f.name))
                .replace("{{SIZE}}", &format_size(f.size))
                .replace("{{DOWNLOAD_HREF}}", &format!("/t/{code}/f/{}", f.id))
        })
        .collect();
    let total_size = files.iter().fold(0u64, |sum, f| sum.saturating_add(f.size));
    let html = render(&tpl.landing, lang, &build_share_ctx(&code, os, has_password, files.len(), total_size))
        .replace("{{FILE_COUNT_BADGE}}", &format!("FILES · {:02}", files.len()))
        .replace("{{FILES}}", &files_html);

    record("ok");
    Html(html).into_response()
}

#[derive(serde::Deserialize)]
pub struct AuthBody {
    password: String,
}

/// POST /t/:code/auth — verifica la password ed emette il cookie del browser.
pub async fn share_auth(
    Client(ip): Client,
    Path(code): Path<String>,
    State(state): State<AppState>,
    body: Result<Json<AuthBody>, JsonRejection>,
) -> Response {
    if state.limiters.password.check_key(&ip).is_err() {
        return error(ErrorCode::RateLimited);
    }
    let Ok(Json(body)) = body else {
        return error(ErrorCode::InvalidMessage);
    };
    let code = normalize_code(&code).unwrap_or(code);

    let unlocked = state.shares().unlock(&code, &body.password);
    let result = match &unlocked {
        Ok(Some(_)) => "success",
        Ok(None) => "no_password",
        Err(ErrorCode::WrongPassword) => {
            record_brute_force(&code);
            "incorrect_password"
        }
        Err(_) => "not_found",
    };
    counter!("droplink_share_auth_total", "result" => result).increment(1);

    match unlocked {
        Ok(Some(token)) => {
            let cookie = format!(
                "dl={token}; Path=/t/{code}; HttpOnly; Secure; SameSite=Lax; Max-Age={BROWSER_TOKEN_TTL}"
            );
            (StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response()
        }
        Ok(None) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => error(err),
    }
}

/// Apre lo stream di un file verso il mittente e legge l'intestazione (§8).
/// In caso di errore ritorna anche l'etichetta per le metriche.
async fn open_stream(
    endpoint: &Endpoint,
    sender: EndpointAddr,
    request: Request,
) -> Result<(RecvStream, u64), (&'static str, anyhow::Error)> {
    let conn_start = Instant::now();
    let conn = endpoint.connect(sender, stream::ALPN).await.map_err(|e| {
        counter!("droplink_download_sender_connect_failures_total").increment(1);
        ("sender_unreachable", e.into())
    })?;
    histogram!("droplink_download_connection_duration_seconds", "transport" => "unknown")
        .record(conn_start.elapsed().as_secs_f64());

    let fsm_start = Instant::now();
    let opened: anyhow::Result<_> = async {
        let (mut send, mut recv) = conn.open_bi().await?;
        send.write_all(&request.encode()).await?;
        send.finish()?;
        let mut buf = [0u8; stream::HEADER_LEN];
        recv.read_exact(&mut buf).await?;
        match Header::decode(&buf) {
            Some(Header { status: Status::Ok, size }) => Ok((recv, size)),
            other => anyhow::bail!("risposta del mittente: {other:?}"),
        }
    }
    .await;
    histogram!("droplink_download_fsm_setup_duration_seconds").record(fsm_start.elapsed().as_secs_f64());
    opened.map_err(|e| ("transfer_error", e))
}

/// GET /t/:code/f/:id — scarica il file dal mittente via iroh e lo inoltra al browser.
pub async fn download_proxy(
    Client(ip): Client,
    Path((code, file_id)): Path<(String, String)>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Response {
    let download_start = Instant::now();
    let reject = |result: &'static str, code: ErrorCode| {
        counter!("droplink_downloads_total", "transport" => "unknown", "result" => result).increment(1);
        error(code)
    };

    if state.limiters.download.check_key(&ip).is_err() {
        return reject("rate_limited", ErrorCode::RateLimited);
    }
    // Acquire download semaphore — cap concurrent downloads
    // Il permesso vive quanto lo stream: passa al task che invia il file.
    let Ok(permit) = state.download_semaphore.clone().try_acquire_owned() else {
        warn!("Download rejected: max concurrent downloads reached (code={code})");
        let mut resp = reject("capacity_exceeded", ErrorCode::RelayBusy);
        resp.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("10"));
        return resp;
    };

    let found = state.shares().get(&code).and_then(|s| {
        if !s.admits(browser_token(&headers)) {
            return Err(ErrorCode::PasswordRequired);
        }
        let file = s.files.iter().find(|f| f.id == file_id).ok_or(ErrorCode::NotFound)?;
        Ok((s.node_id, s.addresses.clone(), file.clone()))
    });
    let (node_id, addresses, file) = match found {
        Ok(found) => found,
        Err(ErrorCode::PasswordRequired) => return reject("unauthorized", ErrorCode::PasswordRequired),
        Err(ErrorCode::Gone) => return reject("invalidated", ErrorCode::Gone),
        Err(err) => return reject("not_found", err),
    };

    // Il range si risolve sulla dimensione dei metadata: un 416 non apre nessuna connessione.
    let range = parse_range(
        headers.get(header::RANGE).and_then(|v| v.to_str().ok()),
        file.size,
    );
    // Richiesta sul filo: [offset, end) con end esclusivo.
    let (offset, end) = match range {
        ByteRange::Unsatisfiable => return range_not_satisfiable(file.size),
        ByteRange::Partial { start, end } => (start, end + 1),
        ByteRange::Full => (0, stream::END_OPEN),
    };

    // Il DERP è sempre il nostro (§6).
    let relay: RelayUrl = match state.config.relay_url().parse() {
        Ok(r) => r,
        Err(e) => {
            warn!("Invalid relay_url '{}': {}", state.config.relay_url(), e);
            return reject("transfer_error", ErrorCode::Unknown);
        }
    };

    state
        .total_downloads
        .fetch_add(1, Ordering::Relaxed);
    info!("Download proxy: code={code}, file={}, id={file_id}, node_id={node_id}", file.name);

    // Active gauge incremented AFTER all validation — ensures decrement always has a matching increment
    gauge!("droplink_downloads_active").increment(1.0);
    state.downloads_active.fetch_add(1, Ordering::Relaxed);

    // Un indirizzo privato o locale, visto dal datacenter, porta a macchine interne.
    let addrs = addresses
        .iter()
        .filter_map(|a| a.parse::<std::net::SocketAddr>().ok())
        .filter(|a| state.config.dev_mode || is_public(a.ip()))
        .map(TransportAddr::Ip)
        .chain([TransportAddr::Relay(relay)]);
    let sender = EndpointAddr::from_parts(node_id, addrs);
    let request = Request { id: file_id, offset, end };

    // Un mittente che non risponde non tiene il permesso oltre questa scadenza.
    let opened = tokio::time::timeout(SETUP_TIMEOUT, open_stream(&state.gateway_endpoint, sender, request)).await;
    let (mut recv, size) = match opened {
        Ok(Ok(opened)) => opened,
        Ok(Err((result, e))) => {
            warn!("Download from sender {node_id} failed: {e}");
            record_download_failure(download_start, "unknown", result, &state.downloads_active);
            return (StatusCode::BAD_GATEWAY, code_body(ErrorCode::Unknown)).into_response();
        }
        Err(_) => {
            record_download_failure(download_start, "unknown", "sender_timeout", &state.downloads_active);
            return (StatusCode::GATEWAY_TIMEOUT, code_body(ErrorCode::Unknown)).into_response();
        }
    };
    histogram!("droplink_download_file_size_bytes").record(size as f64);

    // Il mittente ha la dimensione reale: il range si chiude su quella.
    let partial = matches!(range, ByteRange::Partial { .. });
    let (start, last) = match range {
        ByteRange::Partial { start, end } => (start, end.min(size.saturating_sub(1))),
        _ => (0, size.saturating_sub(1)),
    };
    if partial && start >= size {
        record_download_failure(download_start, "unknown", "transfer_error", &state.downloads_active);
        return range_not_satisfiable(size);
    }
    let end_excl = if partial { last + 1 } else { size };
    let expected = end_excl - start;

    // Detect actual transport post-connection
    let transport_detect_start = Instant::now();
    let transport = detect_gateway_transport(&state.gateway_endpoint, node_id).await;
    histogram!("droplink_transport_detection_duration_seconds")
        .record(transport_detect_start.elapsed().as_secs_f64());
    counter!("droplink_transport_detection_total", "result" => transport).increment(1);

    info!(
        "Download proxy streaming: file={}, size={}, start={}, transport={}",
        file.name, size, start, transport
    );

    // Create a channel to stream chunks from the QUIC stream to HTTP response
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(8);
    let file_name_log = file.name.clone();

    let stream_start = download_start;

    tokio::spawn(async move {
        let _permit = permit;
        let mut bytes_sent: u64 = 0;
        let mut completed_ok = false;
        loop {
            match recv.read_chunk(256 * 1024).await {
                Ok(Some(chunk)) => {
                    let len = chunk.len() as u64;
                    // Il mittente non deve mai mandare più del range richiesto
                    if bytes_sent + len > expected {
                        warn!("Download proxy: sender overflow for {}", file_name_log);
                        counter!("droplink_download_chunks_total", "result" => "error").increment(1);
                        counter!("droplink_downloads_total", "transport" => transport, "result" => "transfer_error").increment(1);
                        let _ = tx.send(Err(std::io::Error::other("sender overflow"))).await;
                        break;
                    }
                    bytes_sent += len;
                    counter!("droplink_download_chunks_total", "result" => "success").increment(1);
                    // Un browser che smette di leggere libera il permesso dopo 60 s.
                    let sent = tokio::time::timeout(Duration::from_secs(60), tx.send(Ok(chunk))).await;
                    if !matches!(sent, Ok(Ok(()))) {
                        warn!("Download proxy: receiver disconnected for {}", file_name_log);
                        counter!("droplink_download_receiver_disconnects_total").increment(1);
                        counter!("droplink_downloads_total", "transport" => transport, "result" => "receiver_disconnected").increment(1);
                        break;
                    }
                }
                Ok(None) => {
                    if bytes_sent == expected {
                        completed_ok = true;
                    } else {
                        warn!("Download proxy: short transfer for {} ({}/{} bytes)", file_name_log, bytes_sent, expected);
                        counter!("droplink_downloads_total", "transport" => transport, "result" => "transfer_error").increment(1);
                        let _ = tx.send(Err(std::io::Error::other("short transfer"))).await;
                    }
                    break;
                }
                Err(e) => {
                    warn!("Download proxy: chunk error for {}: {}", file_name_log, e);
                    counter!("droplink_download_chunks_total", "result" => "error").increment(1);
                    counter!("droplink_downloads_total", "transport" => transport, "result" => "transfer_error").increment(1);
                    let _ = tx.send(Err(std::io::Error::other(
                        e.to_string(),
                    ))).await;
                    break;
                }
            }
        }

        if completed_ok {
            counter!("droplink_downloads_total", "transport" => transport, "result" => "success").increment(1);
            counter!("droplink_download_bytes_total", "transport" => transport).increment(bytes_sent);

            // Throughput calculation
            let elapsed = stream_start.elapsed().as_secs_f64();
            if elapsed > 0.0 {
                let throughput = bytes_sent as f64 / elapsed;
                histogram!("droplink_download_throughput_bytes_per_second", "transport" => transport)
                    .record(throughput);
            }

            info!("Download proxy complete: file={}, {} bytes streamed", file_name_log, bytes_sent);
        }

        // Record duration and decrement active gauge
        let result_label = if completed_ok { "success" } else { "transfer_error" };
        histogram!("droplink_download_duration_seconds", "transport" => transport, "result" => result_label)
            .record(stream_start.elapsed().as_secs_f64());
        gauge!("droplink_downloads_active").decrement(1.0);
        state.downloads_active.fetch_add(-1, Ordering::Relaxed);
    });

    let stream = tokio_stream::wrappers::ReceiverStream::new(rx);
    let body = Body::from_stream(stream);

    // Determine MIME type
    let mime = mime_guess::from_path(&file.name)
        .first_or_octet_stream()
        .to_string();

    // Build response with appropriate headers including transport type
    let disposition = format!("attachment; filename=\"{}\"", file.name.replace('\\', "\\\\").replace('"', "\\\""));

    let mut builder = Response::builder()
        .status(if partial { StatusCode::PARTIAL_CONTENT } else { StatusCode::OK })
        .header(header::CONTENT_TYPE, mime)
        .header(header::CONTENT_DISPOSITION, disposition)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, expected.to_string());
    if partial {
        builder = builder.header(header::CONTENT_RANGE, format!("bytes {}-{}/{}", start, last, size));
    }
    let mut response = builder.body(body).unwrap().into_response();

    if let Ok(val) = header::HeaderValue::from_str(transport) {
        response.headers_mut().insert(
            header::HeaderName::from_static("x-droplink-transport"),
            val,
        );
    }

    response
}

/// Range richiesto, già confrontato con la dimensione del file.
#[derive(Debug, PartialEq)]
enum ByteRange {
    /// Nessun header Range utilizzabile: il file intero.
    Full,
    /// Byte `[start, end]` inclusivi, con `end < size`.
    Partial { start: u64, end: u64 },
    /// Range fuori dal file: 416.
    Unsatisfiable,
}

/// Interpreta `bytes=a-b`, `bytes=a-` e `bytes=-n`. Multi-range e forme malformate
/// si ignorano e si serve il file intero, come vuole RFC 9110.
fn parse_range(header: Option<&str>, size: u64) -> ByteRange {
    let Some(value) = header.and_then(|h| h.strip_prefix("bytes=")) else {
        return ByteRange::Full;
    };
    if value.contains(',') {
        return ByteRange::Full;
    }
    let Some((a, b)) = value.split_once('-') else {
        return ByteRange::Full;
    };
    let (a, b) = (a.trim(), b.trim());

    if a.is_empty() {
        // Suffisso: gli ultimi n byte.
        let Ok(n) = b.parse::<u64>() else {
            return ByteRange::Full;
        };
        if n == 0 || size == 0 {
            return ByteRange::Unsatisfiable;
        }
        return ByteRange::Partial { start: size.saturating_sub(n), end: size - 1 };
    }

    let Ok(start) = a.parse::<u64>() else {
        return ByteRange::Full;
    };
    if start >= size {
        return ByteRange::Unsatisfiable;
    }
    let end = if b.is_empty() {
        size - 1
    } else {
        let Ok(end) = b.parse::<u64>() else {
            return ByteRange::Full;
        };
        if end < start {
            return ByteRange::Full;
        }
        end.min(size - 1)
    };
    ByteRange::Partial { start, end }
}

#[cfg(test)]
mod range_tests {
    use super::{parse_range, ByteRange};

    #[test]
    fn range_closed_interval() {
        assert_eq!(
            parse_range(Some("bytes=10-19"), 100),
            ByteRange::Partial { start: 10, end: 19 }
        );
    }

    #[test]
    fn range_open_ended() {
        assert_eq!(
            parse_range(Some("bytes=90-"), 100),
            ByteRange::Partial { start: 90, end: 99 }
        );
    }

    #[test]
    fn range_suffix() {
        assert_eq!(
            parse_range(Some("bytes=-10"), 100),
            ByteRange::Partial { start: 90, end: 99 }
        );
        // Suffisso più lungo del file: tutto il file.
        assert_eq!(
            parse_range(Some("bytes=-500"), 100),
            ByteRange::Partial { start: 0, end: 99 }
        );
    }

    #[test]
    fn range_end_clamped_to_size() {
        assert_eq!(
            parse_range(Some("bytes=50-500"), 100),
            ByteRange::Partial { start: 50, end: 99 }
        );
    }

    #[test]
    fn range_multi_is_full() {
        assert_eq!(parse_range(Some("bytes=0-1,5-6"), 100), ByteRange::Full);
    }

    #[test]
    fn range_garbage_is_full() {
        assert_eq!(parse_range(None, 100), ByteRange::Full);
        assert_eq!(parse_range(Some("items=0-1"), 100), ByteRange::Full);
        assert_eq!(parse_range(Some("bytes=abc"), 100), ByteRange::Full);
        assert_eq!(parse_range(Some("bytes=x-5"), 100), ByteRange::Full);
        assert_eq!(parse_range(Some("bytes=5-x"), 100), ByteRange::Full);
        assert_eq!(parse_range(Some("bytes=-"), 100), ByteRange::Full);
        // Fine prima dell'inizio: header non valido.
        assert_eq!(parse_range(Some("bytes=20-10"), 100), ByteRange::Full);
    }

    #[test]
    fn range_start_beyond_size_is_unsatisfiable() {
        assert_eq!(parse_range(Some("bytes=100-"), 100), ByteRange::Unsatisfiable);
        assert_eq!(parse_range(Some("bytes=500-600"), 100), ByteRange::Unsatisfiable);
        assert_eq!(parse_range(Some("bytes=-0"), 100), ByteRange::Unsatisfiable);
        assert_eq!(parse_range(Some("bytes=0-"), 0), ByteRange::Unsatisfiable);
    }
}

/// GET /health — Health check endpoint.
pub async fn health(State(state): State<AppState>) -> impl IntoResponse {
    counter!("droplink_health_checks_total").increment(1);
    let status = serde_json::json!({
        "status": "ok",
        "uptime_secs": state.uptime_secs(),
        "active_sessions": state.active_ws_connections.load(Ordering::Relaxed),
        "total_sessions": state.total_sessions.load(Ordering::Relaxed),
        "total_downloads": state.total_downloads.load(Ordering::Relaxed),
    });
    (StatusCode::OK, axum::Json(status))
}

/// GET / — Redirect to https://droplnk.app
pub async fn root_redirect() -> Redirect {
    Redirect::permanent("https://droplnk.app")
}

fn format_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;

    if bytes >= GB {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else {
        format!("{} B", bytes)
    }
}

/// Restituisce l'estensione in minuscolo (senza punto), limitata a [a-z0-9], max 8 char.
/// Il client JS la usa come chiave per caricare l'icona SVG appropriata.
fn file_ext(name: &str) -> String {
    let ext = name.rsplit('.').next().unwrap_or("");
    if ext == name { return String::new(); }
    ext.chars()
        .take(8)
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Detect actual transport after connection via remote_info.
async fn detect_gateway_transport(endpoint: &Endpoint, node_id: EndpointId) -> &'static str {
    match endpoint.remote_info(node_id).await {
        Some(info) => {
            let mut has_active_ip = false;
            let mut has_active_relay = false;
            for addr_info in info.addrs() {
                let is_active = matches!(addr_info.usage(), TransportAddrUsage::Active);
                if is_active {
                    match addr_info.addr() {
                        TransportAddr::Ip(_) => has_active_ip = true,
                        TransportAddr::Relay(_) => has_active_relay = true,
                        _ => {}
                    }
                }
            }
            if has_active_ip { "p2p" }
            else if has_active_relay { "relay" }
            else { "unknown" }
        }
        None => "unknown",
    }
}

fn is_public(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr::{V4, V6};
    match ip.to_canonical() {
        // 100.64.0.0/10 è lo spazio condiviso dei NAT degli operatori.
        V4(a) => !(a.is_private() || a.is_loopback() || a.is_link_local() || a.is_unspecified()
            || a.is_broadcast() || a.is_multicast() || (a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64)),
        V6(a) => !(a.is_loopback() || a.is_unspecified() || a.is_multicast()
            || a.segments()[0] & 0xfe00 == 0xfc00 || a.segments()[0] & 0xffc0 == 0xfe80),
    }
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gateway_contatta_solo_indirizzi_pubblici() {
        for ip in ["10.0.0.5", "192.168.1.9", "127.0.0.1", "169.254.1.1", "100.64.3.4", "::1", "fd00::1", "fe80::1", "::ffff:10.0.0.5"] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["203.0.113.7", "2001:db8::1", "100.128.0.1"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn html_escape_copre_gli_attributi() {
        assert_eq!(html_escape(r#"a'b"c<d>&"#), "a&#39;b&quot;c&lt;d&gt;&amp;");
    }

    #[test]
    fn il_token_si_legge_dal_cookie() {
        let mut headers = HeaderMap::new();
        assert_eq!(browser_token(&headers), None);
        headers.insert(header::COOKIE, HeaderValue::from_static("xdl=no; dl=abc; altro=1"));
        assert_eq!(browser_token(&headers), Some("abc"));
    }
}
