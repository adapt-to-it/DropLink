// core/src/cert.rs
// Generazione e gestione certificati self-signed per QUIC LAN transport.
// TOFU (Trust On First Use): fingerprint SHA-256 advertised via mDNS.

use quinn::crypto::rustls::QuicClientConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Arc;

// ─── Certificate generation ────────────────────────────────────

/// Generate a self-signed certificate with SAN `localhost` + `droplink.local`.
/// Returns DER-encoded cert and PKCS8 private key.
pub fn generate_self_signed() -> anyhow::Result<(CertificateDer<'static>, PrivateKeyDer<'static>)>
{
    let key_pair = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
    let key_der =
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_pair.serialize_der().to_vec()));
    Ok((self_signed(&key_pair)?, key_der))
}

fn self_signed(key_pair: &rcgen::KeyPair) -> anyhow::Result<CertificateDer<'static>> {
    let mut params = rcgen::CertificateParams::new(vec![
        "localhost".to_string(),
        "droplink.local".to_string(),
    ])?;
    params.not_after = rcgen::date_time_ymd(2099, 12, 31);
    Ok(CertificateDer::from(params.self_signed(key_pair)?.der().to_vec()))
}

/// SHA-256 fingerprint of a DER-encoded certificate, hex-encoded.
pub fn fingerprint(cert_der: &[u8]) -> String {
    let hash = Sha256::digest(cert_der);
    hex::encode(hash)
}

// ─── Persistence (file-based) ──────────────────────────────────

const CERT_FILENAME: &str = "quic_cert.der";
const KEY_FILENAME: &str = "quic_key.der";

/// Load existing cert+key from `data_dir`, or generate and persist new ones.
/// Returns (cert, key, fingerprint_hex).
pub fn load_or_generate(
    data_dir: &Path,
) -> anyhow::Result<(CertificateDer<'static>, PrivateKeyDer<'static>, String)> {
    let cert_path = data_dir.join(CERT_FILENAME);
    let key_path = data_dir.join(KEY_FILENAME);

    if cert_path.exists() && key_path.exists() {
        let cert_bytes = std::fs::read(&cert_path)?;
        let key_bytes = std::fs::read(&key_path)?;
        let fp = fingerprint(&cert_bytes);
        let cert_der = CertificateDer::from(cert_bytes);
        let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_bytes));
        tracing::info!("[QUIC] Certificato caricato da disco, fingerprint={}", fp);
        return Ok((cert_der, key_der, fp));
    }

    let key_pair = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
    let key_bytes = key_pair.serialize_der();
    let cert_der = self_signed(&key_pair)?;
    let fp = fingerprint(cert_der.as_ref());

    std::fs::create_dir_all(data_dir)?;
    std::fs::write(&cert_path, cert_der.as_ref())?;
    std::fs::write(&key_path, &key_bytes)?;

    tracing::info!("[QUIC] Certificato generato, fingerprint={}", fp);
    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_bytes));
    Ok((cert_der, key_der, fp))
}

// ─── Certificato LAN (chiave pubblica + CSR per il relay) ──────

/// Chiave QUIC del dispositivo, generata da `load_or_generate`.
pub fn load_key_pair(data_dir: &Path) -> anyhow::Result<rcgen::KeyPair> {
    let der = std::fs::read(data_dir.join(KEY_FILENAME))?;
    Ok(rcgen::KeyPair::try_from(der.as_slice())?)
}

/// SubjectPublicKeyInfo DER della chiave, in base64: il relay ne ricava lo slot.
pub fn spki_base64(key: &rcgen::KeyPair) -> String {
    data_encoding::BASE64.encode(&key.public_key_der())
}

/// CSR PEM per `*.<slot>.<zone>`, firmata con la chiave del dispositivo.
pub fn lan_csr(key: &rcgen::KeyPair, slot: &str, zone: &str) -> anyhow::Result<String> {
    let mut params = rcgen::CertificateParams::new(vec![format!("*.{slot}.{zone}")])?;
    // Subject vuoto: Let's Encrypt rifiuta il CN di default di rcgen ("rcgen self signed cert").
    params.distinguished_name = rcgen::DistinguishedName::new();
    Ok(params.serialize_request(key)?.pem()?)
}

/// `<ip>.<slot>.<zone>`: punti e due punti dell'IP diventano `-`.
pub fn lan_hostname(ip: &str, slot: &str, zone: &str) -> String {
    format!("{}.{slot}.{zone}", ip.replace(['.', ':'], "-"))
}

// ─── Crypto provider (arch-optimised cipher suite order) ──────

/// Returns a CryptoProvider with AES-128-GCM first: x86_64 (AES-NI) and
/// aarch64 (ARMv8 crypto extensions) both run it in hardware, faster than ChaCha20.
pub(crate) fn optimized_crypto_provider() -> rustls::crypto::CryptoProvider {
    let mut provider = rustls::crypto::ring::default_provider();
    provider.cipher_suites.sort_by_key(|cs| match cs.suite() {
        rustls::CipherSuite::TLS13_AES_128_GCM_SHA256 => 0,
        rustls::CipherSuite::TLS13_AES_256_GCM_SHA384 => 1,
        rustls::CipherSuite::TLS13_CHACHA20_POLY1305_SHA256 => 2,
        _ => 3,
    });
    provider
}

// ─── Quinn/rustls configuration ────────────────────────────────

/// Build a Quinn server config with the given self-signed cert.
pub fn make_server_config(
    cert: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
) -> anyhow::Result<quinn::ServerConfig> {
    use quinn::crypto::rustls::QuicServerConfig;

    let mut tls_config = rustls::ServerConfig::builder_with_provider(Arc::new(optimized_crypto_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(Arc::new(OptionalClientCert))
        .with_single_cert(vec![cert], key)?;

    // Niente ticket: il client non riusa le sessioni e il connect in LAN dura 6-9 ms.
    tls_config.send_tls13_tickets = 0;

    let quic_config = QuicServerConfig::try_from(tls_config)?;
    let server_config = quinn::ServerConfig::with_crypto(Arc::new(quic_config));
    Ok(server_config)
}

/// Certificato e chiave con cui il client si presenta al server.
pub type Identity = (CertificateDer<'static>, PrivateKeyDer<'static>);

/// Build a Quinn client config that verifies the server cert fingerprint only.
/// Con `identity` il client presenta il proprio certificato: vedi `client_fingerprint`.
pub fn make_client_config(expected_fingerprint: &str, identity: Option<Identity>) -> anyhow::Result<quinn::ClientConfig> {
    let verifier = Arc::new(FingerprintVerifier {
        expected: expected_fingerprint.to_string(),
    });

    let builder = rustls::ClientConfig::builder_with_provider(Arc::new(optimized_crypto_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(verifier);
    let crypto = match identity {
        Some((cert, key)) => builder.with_client_auth_cert(vec![cert], key)?,
        None => builder.with_no_client_auth(),
    };

    let quic_crypto = QuicClientConfig::try_from(crypto)?;
    let mut client_config = quinn::ClientConfig::new(Arc::new(quic_crypto));
    client_config.transport_config(Arc::new(crate::quic::lan_transport_config()));
    Ok(client_config)
}

/// Impronta del certificato presentato dal client; None con le app che non ne presentano uno.
/// Il TLS ha già verificato che il client possiede la chiave: chi la usa decide se fidarsi.
pub fn client_fingerprint(conn: &quinn::Connection) -> Option<String> {
    let certs = conn.peer_identity()?.downcast::<Vec<CertificateDer<'static>>>().ok()?;
    certs.first().map(|c| fingerprint(c))
}

/// Chiede il certificato al client senza pretenderlo. Accetta ogni certificato, ma ne verifica la firma.
#[derive(Debug)]
struct OptionalClientCert;

impl rustls::server::danger::ClientCertVerifier for OptionalClientCert {
    fn client_auth_mandatory(&self) -> bool {
        false
    }

    fn root_hint_subjects(&self) -> &[rustls::DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<rustls::server::danger::ClientCertVerified, rustls::Error> {
        Ok(rustls::server::danger::ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.2 not supported".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

// ─── Custom certificate verifier (fingerprint-based TOFU) ──────

#[derive(Debug)]
struct FingerprintVerifier {
    expected: String,
}

impl rustls::client::danger::ServerCertVerifier for FingerprintVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        let actual = fingerprint(end_entity.as_ref());
        if actual == self.expected {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(format!(
                "cert fingerprint mismatch: expected={}, actual={}",
                self.expected, actual
            )))
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        // QUIC requires TLS 1.3, this should never be called
        Err(rustls::Error::General("TLS 1.2 not supported".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
mod lan_tests {
    use super::*;

    /// La CSR porta il SAN dello slot e la stessa SPKI che il core manda nell'handshake.
    #[test]
    fn spki_e_csr_della_chiave_quic() {
        let dir = std::env::temp_dir().join(format!("dl-lan-{}", uuid::Uuid::new_v4()));
        load_or_generate(&dir).unwrap();
        let key = load_key_pair(&dir).unwrap();
        let spki = data_encoding::BASE64.decode(spki_base64(&key).as_bytes()).unwrap();
        assert_eq!(spki, key.public_key_der());
        assert_eq!(spki_base64(&key), spki_base64(&load_key_pair(&dir).unwrap()), "chiave stabile tra i riavvii");

        let pem = lan_csr(&key, "s1", "lan.example").unwrap();
        assert!(pem.starts_with("-----BEGIN CERTIFICATE REQUEST-----"));
        let b64: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
        let der = data_encoding::BASE64.decode(b64.as_bytes()).unwrap();
        let san = "*.s1.lan.example";
        assert!(der.windows(san.len()).any(|w| w == san.as_bytes()), "SAN wildcard");
        assert!(der.windows(spki.len()).any(|w| w == spki), "SPKI della chiave QUIC");
        assert!(!der.windows(5).any(|w| w == [0x06, 0x03, 0x55, 0x04, 0x03]), "niente CN nel subject");

        assert_eq!(lan_hostname("192.168.1.49", "s1", "z"), "192-168-1-49.s1.z");
        assert_eq!(lan_hostname("fe80::1", "x", "z"), "fe80--1.x.z");
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Compatibilità ALPN tra versioni: una versione che aggiunge l'ALPN deve
/// parlare ancora con una che non lo imposta.
#[cfg(test)]
mod alpn_tests {
    use super::*;
    use quinn::crypto::rustls::QuicServerConfig;

    fn server(alpn: &[&[u8]]) -> quinn::Endpoint {
        let (cert, key) = generate_self_signed().unwrap();
        let mut tls = rustls::ServerConfig::builder_with_provider(Arc::new(optimized_crypto_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13]).unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert], key).unwrap();
        tls.alpn_protocols = alpn.iter().map(|a| a.to_vec()).collect();
        let sc = quinn::ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls).unwrap()));
        quinn::Endpoint::server(sc, "127.0.0.1:0".parse().unwrap()).unwrap()
    }

    async fn connects(server_alpn: &[&[u8]], client_alpn: &[&[u8]]) -> Result<(), String> {
        let srv = server(server_alpn);
        let addr = srv.local_addr().unwrap();
        tokio::spawn(async move { if let Some(i) = srv.accept().await { let _ = i.await; } });
        let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(optimized_crypto_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13]).unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptAny))
            .with_no_client_auth();
        tls.alpn_protocols = client_alpn.iter().map(|a| a.to_vec()).collect();
        let cc = quinn::ClientConfig::new(Arc::new(QuicClientConfig::try_from(tls).unwrap()));
        let mut ep = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
        ep.set_default_client_config(cc);
        ep.connect(addr, "droplink.local").unwrap().await.map(|_| ()).map_err(|e| e.to_string())
    }

    #[derive(Debug)]
    struct AcceptAny;
    impl rustls::client::danger::ServerCertVerifier for AcceptAny {
        fn verify_server_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &rustls::pki_types::ServerName<'_>, _: &[u8], _: rustls::pki_types::UnixTime) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
        }
        fn verify_tls13_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
        }
        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            optimized_crypto_provider().signature_verification_algorithms.supported_schemes()
        }
    }

    /// In QUIC rustls rifiuta l'handshake se un solo lato imposta l'ALPN
    /// (errore 120): aggiungerlo rompe la compatibilità con i peer vecchi.
    #[tokio::test]
    async fn alpn_su_un_solo_lato_rompe_l_handshake() {
        let v1: &[&[u8]] = &[b"droplink/1"];
        let none: &[&[u8]] = &[];
        assert!(connects(none, none).await.is_ok());
        assert!(connects(v1, v1).await.is_ok());
        assert!(connects(v1, none).await.is_err());
        assert!(connects(none, v1).await.is_err());
    }
}
