// core/src/h3.rs
// HTTP/3 + WebTransport sulla porta HTTPS (UDP), con il certificato LAN.
// L'Endpoint è singleton e non si chiude al cancel: il respawn lo riusa.

use std::sync::{Arc, Mutex, OnceLock};

use axum::body::Body;
use axum::http::{header, Method, Request, Response};
use axum::Router;
use bytes::{Buf, Bytes};
use futures_util::StreamExt;
use h3::ext::Protocol;
use h3::quic::{BidiStream as _, SendStream as _};
use h3_webtransport::server::{AcceptedBi, WebTransportSession};
use h3_webtransport::stream::BidiStream as WtBidi;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

use crate::cert::optimized_crypto_provider;

/// Massimo JSON della richiesta su stream WebTransport.
const MAX_WT_REQUEST: usize = 4096;

static ENDPOINT: OnceLock<quinn::Endpoint> = OnceLock::new();
/// Sveglia chi aspetta `install`. Si controlla `ENDPOINT` dopo `enable()`: niente lost wakeup.
static ENDPOINT_READY: Notify = Notify::const_new();
/// Serializza la prima `install` (il bind UDP non deve avvenire due volte).
static INSTALL_LOCK: Mutex<()> = Mutex::new(());

/// Crea l'Endpoint UDP dual-stack su `[::]:<port>` alla prima chiamata, poi aggiorna solo il certificato.
pub fn install(chain: Vec<CertificateDer<'static>>, key: PrivateKeyDer<'static>, port: u16) -> anyhow::Result<()> {
    let _guard = INSTALL_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let mut tls = rustls::ServerConfig::builder_with_provider(Arc::new(optimized_crypto_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(chain, key)?;
    tls.alpn_protocols = vec![b"h3".to_vec()];

    let quic = quinn::crypto::rustls::QuicServerConfig::try_from(tls)?;
    let mut server_config = quinn::ServerConfig::with_crypto(Arc::new(quic));
    server_config.transport_config(Arc::new(crate::quic::lan_transport_config()));

    if let Some(ep) = ENDPOINT.get() {
        ep.set_server_config(Some(server_config));
        return Ok(());
    }

    // Runtime globale: l'Endpoint singleton deve sopravvivere al runtime del chiamante.
    let _rt = crate::state::get_runtime().enter();
    // Al riavvio dell'app il processo precedente può tenere la porta UDP ancora per qualche
    // secondo: riprova per 10 s. Gira nel task di rinnovo del certificato, su runtime multi-thread.
    let mut attempt = 0;
    let socket = loop {
        let (socket, addr) = crate::server::wildcard_socket(socket2::Type::DGRAM, port)?;
        match socket.bind(&addr.into()) {
            Ok(()) => break socket,
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && attempt < 19 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            Err(e) => return Err(e.into()),
        }
    };
    let runtime = quinn::default_runtime().ok_or_else(|| anyhow::anyhow!("nessun runtime async"))?;
    socket.set_nonblocking(true)?;
    let socket = crate::udp_socket::LanSocket::new(socket.into())?;
    let ep = quinn::Endpoint::new_with_abstract_socket(quinn::EndpointConfig::default(), Some(server_config), socket, runtime)?;
    let _ = ENDPOINT.set(ep);
    ENDPOINT_READY.notify_waiters();
    tracing::info!("[HTTP/3] Endpoint UDP attivo sulla porta {}", port);
    Ok(())
}

/// Porta UDP dell'Endpoint HTTP/3, se attivo. Serve per `Alt-Svc`.
pub fn port() -> Option<u16> {
    ENDPOINT.get()?.local_addr().ok().map(|a| a.port())
}

/// Cambio porta: l'Endpoint HTTP/3, se esiste, passa alla porta nuova e libera la vecchia.
pub fn rebind(port: u16) -> anyhow::Result<()> {
    let Some(ep) = ENDPOINT.get() else { return Ok(()) };
    if ep.local_addr()?.port() == port {
        return Ok(());
    }
    let (socket, addr) = crate::server::wildcard_socket(socket2::Type::DGRAM, port)?;
    socket.bind(&addr.into())?;
    socket.set_nonblocking(true)?;
    crate::quic::rebind_now(ep, crate::udp_socket::LanSocket::new(socket.into())?)?;
    tracing::info!("[HTTP/3] Endpoint UDP spostato sulla porta {}", port);
    Ok(())
}

/// Accept loop HTTP/3 fino al cancel. Se l'Endpoint non esiste ancora, aspetta `install`.
pub fn spawn_accept(app: Router, cancel: CancellationToken) {
    tokio::spawn(async move {
        let ep = tokio::select! {
            _ = cancel.cancelled() => return,
            ep = wait_endpoint() => ep,
        };
        loop {
            let incoming = tokio::select! {
                _ = cancel.cancelled() => break,
                inc = ep.accept() => match inc {
                    Some(inc) => inc,
                    None => break,
                },
            };
            // Solo reti locali e sotto il tetto, come il listener QUIC.
            let Some(permit) = crate::conn_limit::admit_quic(&incoming) else {
                incoming.refuse();
                continue;
            };
            let app = app.clone();
            tokio::spawn(async move {
                let _permit = permit;
                serve_connection(incoming, app).await
            });
        }
    });
}

async fn wait_endpoint() -> &'static quinn::Endpoint {
    loop {
        let notified = ENDPOINT_READY.notified();
        tokio::pin!(notified);
        // Registra la attesa prima di controllare: una `install` tra il controllo e l'await non si perde.
        notified.as_mut().enable();
        if let Some(ep) = ENDPOINT.get() {
            return ep;
        }
        notified.await;
    }
}

async fn serve_connection(incoming: quinn::Incoming, app: Router) {
    let conn = match incoming.await {
        Ok(c) => c,
        Err(e) => {
            // Il client chiude con un errore crypto 0x100 + alert TLS se rifiuta il certificato.
            if let quinn::ConnectionError::ConnectionClosed(c) = &e {
                if let Some(alert) = u64::from(c.error_code).checked_sub(0x100).filter(|a| *a < 0x100) {
                    crate::lan_cert::on_alert(rustls::AlertDescription::from(alert as u8));
                }
            }
            tracing::debug!("[HTTP/3] handshake fallito: {}", e);
            return;
        }
    };
    if let Err(e) = serve_h3(conn, app).await {
        tracing::debug!("[HTTP/3] connessione chiusa: {}", e);
    }
}

async fn serve_h3(conn: quinn::Connection, app: Router) -> anyhow::Result<()> {
    let mut h3_conn = h3::server::builder()
        .enable_webtransport(true)
        .enable_extended_connect(true)
        .enable_datagram(true)
        .max_webtransport_sessions(1)
        .send_grease(true)
        .build(h3_quinn::Connection::new(conn))
        .await?;

    while let Some(resolver) = h3_conn.accept().await? {
        // Le intestazioni arrivano con l'apertura dello stream: oltre la scadenza la connessione si chiude.
        let (req, stream) = tokio::time::timeout(std::time::Duration::from_secs(10), resolver.resolve_request()).await??;
        if is_wt_connect(&req) {
            return serve_webtransport(req, stream, h3_conn, app).await;
        }
        tokio::spawn(serve_request(req, stream, app.clone()));
    }
    Ok(())
}

fn is_wt_connect<T>(req: &Request<T>) -> bool {
    req.method() == Method::CONNECT
        && req.extensions().get::<Protocol>() == Some(&Protocol::WEB_TRANSPORT)
        && req.uri().path() == "/wt"
}

/// Sessione WebTransport: la sessione possiede la connessione h3 e serve i suoi stream bidi.
async fn serve_webtransport(
    req: Request<()>,
    stream: h3::server::RequestStream<h3_quinn::BidiStream<Bytes>, Bytes>,
    h3_conn: h3::server::Connection<h3_quinn::Connection, Bytes>,
    app: Router,
) -> anyhow::Result<()> {
    // WebTransport non applica CORS: solo una pagina servita dal nome del certificato apre la sessione.
    let origin = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok());
    if !origin.and_then(origin_host).is_some_and(crate::lan_cert::covers_host) {
        let mut stream = stream;
        let forbidden = Response::builder().status(axum::http::StatusCode::FORBIDDEN).body(())?;
        stream.send_response(forbidden).await?;
        stream.finish().await?;
        return Ok(());
    }
    // Il token (?token=) della CONNECT va inoltrato invariato alle richieste di download.
    let query = req.uri().query().map(str::to_owned);
    let session = WebTransportSession::accept(req, stream, h3_conn).await?;

    while let Some(accepted) = session.accept_bi().await? {
        match accepted {
            AcceptedBi::BidiStream(_, bidi) => {
                tokio::spawn(serve_wt_stream(bidi, app.clone(), query.clone()));
            }
            AcceptedBi::Request(req, stream) => {
                tokio::spawn(serve_request(req, stream, app.clone()));
            }
        }
    }
    Ok(())
}

#[derive(serde::Deserialize)]
struct DownloadReq {
    file_id: String,
    offset: u64,
    len: Option<u64>,
}

/// Status HTTP come codice di reset WebTransport. Il browser lo espone in `streamErrorCode`
/// solo dentro il blocco riservato dalla specifica (0x52e4a40fa8db + n + n/0x1e); un 404 grezzo
/// arriverebbe come 0.
fn wt_code(status: u16) -> u64 {
    let n = u64::from(status);
    0x52e4_a40f_a8db + n + n / 0x1e
}

/// Richiesta di download su stream bidi WebTransport: JSON letto fino al FIN.
/// Errore = status HTTP da usare come codice di reset.
async fn serve_wt_stream(
    bidi: WtBidi<h3_quinn::BidiStream<Bytes>, Bytes>,
    app: Router,
    query: Option<String>,
) {
    let (mut send, mut recv) = bidi.split();

    let read = tokio::time::timeout(std::time::Duration::from_secs(10), read_download_req(&mut recv));
    let dl = match read.await.unwrap_or(Err(axum::http::StatusCode::REQUEST_TIMEOUT.as_u16())) {
        Ok(dl) => dl,
        Err(status) => {
            send.reset(wt_code(status));
            return;
        }
    };
    let Some(range) = range_value(&dl) else {
        send.reset(wt_code(axum::http::StatusCode::BAD_REQUEST.as_u16()));
        return;
    };

    let path = format!("/download/{}", utf8_percent_encode(&dl.file_id, NON_ALPHANUMERIC));
    let uri = match query {
        Some(q) => format!("{path}?{q}"),
        None => path,
    };
    let http_req = match Request::get(uri).header(header::RANGE, range).body(Body::empty()) {
        Ok(r) => r,
        Err(_) => {
            send.reset(wt_code(axum::http::StatusCode::BAD_REQUEST.as_u16()));
            return;
        }
    };

    let resp = match app.oneshot(http_req).await {
        Ok(r) => r,
        Err(e) => match e {},
    };
    let status = resp.status();
    if !status.is_success() {
        send.reset(wt_code(status.as_u16()));
        return;
    }

    let mut data = resp.into_body().into_data_stream();
    while let Some(chunk) = data.next().await {
        let chunk = match chunk {
            Ok(c) => c,
            Err(e) => {
                tracing::debug!("[HTTP/3] body WebTransport fallito: {}", e);
                send.reset(wt_code(axum::http::StatusCode::INTERNAL_SERVER_ERROR.as_u16()));
                return;
            }
        };
        if send.write_all(&chunk).await.is_err() {
            return;
        }
    }
    let _ = send.shutdown().await;
}

/// Legge il JSON fino al FIN, con tetto a `MAX_WT_REQUEST`. Errore = status HTTP.
async fn read_download_req<R: AsyncRead + Unpin>(recv: &mut R) -> Result<DownloadReq, u16> {
    let mut buf = Vec::new();
    recv.take(MAX_WT_REQUEST as u64 + 1)
        .read_to_end(&mut buf)
        .await
        .map_err(|_| axum::http::StatusCode::BAD_REQUEST.as_u16())?;
    if buf.len() > MAX_WT_REQUEST {
        return Err(axum::http::StatusCode::PAYLOAD_TOO_LARGE.as_u16());
    }
    serde_json::from_slice(&buf).map_err(|_| axum::http::StatusCode::BAD_REQUEST.as_u16())
}

/// `Range` per il download: chiusa se `len` è dato e > 0, aperta altrimenti.
/// `None` se `offset + len - 1` non sta in u64.
fn range_value(dl: &DownloadReq) -> Option<String> {
    match dl.len.filter(|&l| l > 0) {
        None => Some(format!("bytes={}-", dl.offset)),
        Some(len) => {
            let end = dl.offset.checked_add(len - 1)?;
            Some(format!("bytes={}-{}", dl.offset, end))
        }
    }
}

/// Richiesta HTTP/3 normale: il body arriva dal recv side, la risposta va inviata a blocchi.
async fn serve_request(
    req: Request<()>,
    stream: h3::server::RequestStream<h3_quinn::BidiStream<Bytes>, Bytes>,
    app: Router,
) {
    let (mut send, recv) = stream.split();
    let (parts, ()) = req.into_parts();

    let body = Body::from_stream(futures_util::stream::unfold(recv, |mut recv| async move {
        match recv.recv_data().await {
            Ok(Some(mut buf)) => {
                let n = buf.remaining();
                Some((Ok::<Bytes, std::io::Error>(buf.copy_to_bytes(n)), recv))
            }
            Ok(None) => None,
            Err(e) => Some((Err(std::io::Error::other(e.to_string())), recv)),
        }
    }));

    let resp = match app.oneshot(Request::from_parts(parts, body)).await {
        Ok(r) => r,
        Err(e) => match e {},
    };
    let (parts, body) = resp.into_parts();
    if send.send_response(Response::from_parts(parts, ())).await.is_err() {
        return;
    }
    let mut data = body.into_data_stream();
    while let Some(chunk) = data.next().await {
        let chunk = match chunk {
            Ok(c) => c,
            Err(e) => {
                tracing::debug!("[HTTP/3] body della risposta fallito: {}", e);
                return;
            }
        };
        if send.send_data(chunk).await.is_err() {
            return;
        }
    }
    let _ = send.finish().await;
}

/// Host di un `Origin` HTTPS, senza porta: `https://a.b.c:7878` → `a.b.c`.
fn origin_host(origin: &str) -> Option<&str> {
    let rest = origin.strip_prefix("https://")?;
    let host = rest.split_once(':').map_or(rest, |(h, _)| h);
    (!host.is_empty() && !host.contains('/')).then_some(host)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_test::serial;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

    #[test]
    fn origin_host_solo_https() {
        assert_eq!(origin_host("https://127-0-0-1.s1.lan.test:7878"), Some("127-0-0-1.s1.lan.test"));
        assert_eq!(origin_host("https://127-0-0-1.s1.lan.test"), Some("127-0-0-1.s1.lan.test"));
        assert_eq!(origin_host("http://127-0-0-1.s1.lan.test"), None);
        assert_eq!(origin_host("https://"), None);
        assert_eq!(origin_host("null"), None);
    }

    fn free_udp_port() -> u16 {
        std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    #[derive(Debug)]
    struct AcceptAny;
    impl rustls::client::danger::ServerCertVerifier for AcceptAny {
        fn verify_server_cert(
            &self,
            _: &CertificateDer<'_>,
            _: &[CertificateDer<'_>],
            _: &rustls::pki_types::ServerName<'_>,
            _: &[u8],
            _: rustls::pki_types::UnixTime,
        ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            _: &[u8],
            _: &CertificateDer<'_>,
            _: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
        }
        fn verify_tls13_signature(
            &self,
            _: &[u8],
            _: &CertificateDer<'_>,
            _: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
        }
        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            optimized_crypto_provider().signature_verification_algorithms.supported_schemes()
        }
    }

    /// GET su HTTP/3 verso `ip` e la porta dell'Endpoint singleton (`port()`).
    async fn h3_get(ip: IpAddr, port: u16, path: &str) -> (u16, Vec<u8>) {
        let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(optimized_crypto_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptAny))
            .with_no_client_auth();
        tls.alpn_protocols = vec![b"h3".to_vec()];
        let qc = quinn::ClientConfig::new(Arc::new(
            quinn::crypto::rustls::QuicClientConfig::try_from(tls).unwrap(),
        ));
        let local: IpAddr = if ip.is_ipv4() { Ipv4Addr::UNSPECIFIED.into() } else { Ipv6Addr::UNSPECIFIED.into() };
        let mut ep = quinn::Endpoint::client(SocketAddr::new(local, 0)).unwrap();
        ep.set_default_client_config(qc);

        let conn = ep
            .connect(SocketAddr::new(ip, port), "localhost")
            .unwrap()
            .await
            .unwrap();
        let (mut driver, mut send_request) =
            h3::client::new(h3_quinn::Connection::new(conn)).await.unwrap();
        tokio::spawn(async move {
            let _ = driver.wait_idle().await;
        });

        let req = axum::http::Request::get(format!("https://localhost{path}")).body(()).unwrap();
        let mut stream = send_request.send_request(req).await.unwrap();
        stream.finish().await.unwrap();
        let resp = stream.recv_response().await.unwrap();
        let mut body = Vec::new();
        while let Some(mut chunk) = stream.recv_data().await.unwrap() {
            let n = chunk.remaining();
            body.extend_from_slice(&chunk.copy_to_bytes(n));
        }
        (resp.status().as_u16(), body)
    }

    #[tokio::test]
    #[serial]
    async fn http3_health_risponde_ok() {
        let (cert, key) = crate::cert::generate_self_signed().unwrap();
        install(vec![cert], key, free_udp_port()).unwrap();

        let cancel = CancellationToken::new();
        let app = Router::new().route("/health", axum::routing::get(|| async { "ok" }));
        spawn_accept(app, cancel.clone());

        // Connessione alla porta dell'Endpoint: un altro test può averlo creato prima.
        // L'Endpoint è dual-stack: risponde su IPv4 e su IPv6.
        let v4 = h3_get(Ipv4Addr::LOCALHOST.into(), port().unwrap(), "/health").await;
        let v6 = h3_get(Ipv6Addr::LOCALHOST.into(), port().unwrap(), "/health").await;
        cancel.cancel();

        assert_eq!(v4, (200, b"ok".to_vec()));
        assert_eq!(v6, (200, b"ok".to_vec()));
    }

    #[test]
    fn range_value_forme() {
        let dl = |offset, len| DownloadReq { file_id: String::new(), offset, len };
        assert_eq!(range_value(&dl(5, None)).unwrap(), "bytes=5-");
        assert_eq!(range_value(&dl(5, Some(0))).unwrap(), "bytes=5-");
        assert_eq!(range_value(&dl(5, Some(10))).unwrap(), "bytes=5-14");
        assert!(range_value(&dl(u64::MAX, Some(2))).is_none());
    }
}
