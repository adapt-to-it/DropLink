// core/src/api/web_update.rs
// Web bundle hot-update consolidato nel core (WIN-04).
//
// Sostituisce le 4 implementazioni client identiche:
//   windows/src-tauri/src/web_bundle_updater.rs (app React, poi tolta)
//   android/.../data/WebBundleUpdater.kt
//   ios/Utilities/WebBundleUpdater.swift
//
// Protocollo comune:
//   1. fetch manifest da https://droplnk.app/web/manifest.json
//      → {sha256 (contenuto sorgente), zip_sha256 (zip pubblicato), url, size, signature}
//   1b. verifica `signature`: firma Ed25519 dell'editore su sha256 e zip_sha256
//   2. confronta sha256 con `<install_dir>/web-override/.sha256`
//   3. se diverso → scarica zip (cap 32 MB), verifica zip_sha256
//   4. estrae in `<install_dir>/web-override.pending` (zip-slip guard)
//   5. valida index.html, atomic swap pending → web-override, scrive .sha256
//   6. il bundle è servito al PROSSIMO avvio (resolve_web_assets_dir first hop)
//
// Restano responsabilità del client: trigger (cold start, fire-and-forget),
// connectivity pre-check (NWPathMonitor / ConnectivityManager) e install_dir.
//
// Contratto risposta (mai panico, mai Err):
//   ok  → {"ok":true, "updated":bool, "version_from":<sha|null>, "version_to":<sha>}
//   err → {"ok":false, "code":<stabile>, "message":<umano>}
//         codici: network_error | manifest_invalid | signature_invalid |
//                 hash_mismatch | bundle_invalid | io_error

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::state::block_on_with_qos;

const MANIFEST_URL: &str = "https://droplnk.app/web/manifest.json";
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(5);
const BUNDLE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_BUNDLE_SIZE: u64 = 32 * 1024 * 1024;
const OVERRIDE_DIR: &str = "web-override";
/// Chiave pubblica Ed25519 dell'editore, in hex. La chiave privata firma il
/// manifest alla pubblicazione: il sito da solo non basta a cambiare la UI.
const PUBLISHER_KEY: &str = "617631498998b749a9610fa537a500ca1e9a23c7137255a307873c6d8ca3aafe";

#[derive(Debug, Deserialize)]
struct Manifest {
    /// Hash deterministico del contenuto sorgente: decide se aggiornare.
    sha256: String,
    /// Hash del file zip pubblicato: verifica integrità del download.
    zip_sha256: String,
    url: String,
    /// Firma Ed25519 in hex di `signed_message`. Assente nei manifest non firmati.
    #[serde(default)]
    signature: String,
}

fn publisher_key() -> Option<iroh::PublicKey> {
    #[cfg(test)]
    return Some(tests::test_key().public());
    #[cfg(not(test))]
    parse_key(PUBLISHER_KEY)
}

fn parse_key(hex_key: &str) -> Option<iroh::PublicKey> {
    iroh::PublicKey::try_from(hex::decode(hex_key).ok()?.as_slice()).ok()
}

/// Testo che l'editore firma: lega il contenuto e lo zip, non l'URL.
fn signed_message(m: &Manifest) -> String {
    format!("droplink-web-bundle-v1\n{}\n{}", m.sha256.trim(), m.zip_sha256.trim())
}

fn signature_ok(key: &iroh::PublicKey, m: &Manifest) -> bool {
    let Ok(sig) = hex::decode(m.signature.trim()).map(<[u8; 64]>::try_from) else {
        return false;
    };
    sig.is_ok_and(|sig| key.verify(signed_message(m).as_bytes(), &iroh::Signature::from_bytes(&sig)).is_ok())
}

fn err_json(code: &str, message: &str) -> serde_json::Value {
    serde_json::json!({ "ok": false, "code": code, "message": message })
}

fn io_err(ctx: &str, e: impl std::fmt::Display) -> serde_json::Value {
    err_json("io_error", &format!("{ctx}: {e}"))
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(8)]
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect()
}

/// One-shot check+apply del web bundle. `install_dir` è la base dir che
/// contiene `web-override/` (la stessa che il core legge via DROPLINK_DATA_DIR
/// in `resolve_web_assets_dir`); None → `droplink_data_dir()`.
/// Bloccante (fino a ~35s di timeout rete): chiamare da thread background.
pub fn web_update_check_and_apply(install_dir: Option<&str>) -> serde_json::Value {
    let base = install_dir
        .map(PathBuf::from)
        .unwrap_or_else(crate::remote::droplink_data_dir);
    block_on_with_qos(async move { check_and_apply(MANIFEST_URL, &base).await })
}

async fn check_and_apply(manifest_url: &str, base: &Path) -> serde_json::Value {
    let manifest = match fetch_manifest(manifest_url).await {
        Ok(m) => m,
        Err(e) => return e,
    };
    let remote_sha = manifest.sha256.trim().to_ascii_lowercase();
    if remote_sha.is_empty() {
        return err_json("manifest_invalid", "manifest sha256 is empty");
    }
    if !publisher_key().is_some_and(|key| signature_ok(&key, &manifest)) {
        return err_json("signature_invalid", "manifest signature missing or invalid");
    }

    let local_sha = std::fs::read_to_string(base.join(OVERRIDE_DIR).join(".sha256"))
        .ok()
        .map(|s| s.trim().to_ascii_lowercase());
    if local_sha.as_deref() == Some(remote_sha.as_str()) {
        tracing::info!("[WebBundle] up-to-date sha={}", short(&remote_sha));
        return serde_json::json!({
            "ok": true, "updated": false,
            "version_from": remote_sha, "version_to": remote_sha,
        });
    }
    tracing::info!(
        "[WebBundle] update available local={} remote={}",
        local_sha.as_deref().map(short).unwrap_or("none"),
        short(&remote_sha)
    );

    let bytes = match download_bundle(&manifest.url).await {
        Ok(b) => b,
        Err(e) => return e,
    };

    let computed = sha256_hex(&bytes);
    if !computed.eq_ignore_ascii_case(manifest.zip_sha256.trim()) {
        return err_json(
            "hash_mismatch",
            &format!(
                "zip sha mismatch: expected {} got {}",
                short(manifest.zip_sha256.trim()),
                short(&computed)
            ),
        );
    }

    if let Err(e) = install(base, &bytes, &remote_sha) {
        return e;
    }
    tracing::info!(
        "[WebBundle] applied sha={} — will serve on next launch",
        short(&remote_sha)
    );
    serde_json::json!({
        "ok": true, "updated": true,
        "version_from": local_sha, "version_to": remote_sha,
    })
}

async fn fetch_manifest(url: &str) -> Result<Manifest, serde_json::Value> {
    let client = reqwest::Client::builder()
        .timeout(MANIFEST_TIMEOUT)
        .build()
        .map_err(|e| err_json("network_error", &format!("client build: {e}")))?;
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| err_json("network_error", &format!("manifest fetch: {e}")))?;
    if !resp.status().is_success() {
        return Err(err_json(
            "network_error",
            &format!("manifest HTTP {}", resp.status().as_u16()),
        ));
    }
    let body = resp
        .text()
        .await
        .map_err(|e| err_json("network_error", &format!("manifest read: {e}")))?;
    serde_json::from_str(&body)
        .map_err(|e| err_json("manifest_invalid", &format!("manifest parse: {e}")))
}

async fn download_bundle(url: &str) -> Result<Vec<u8>, serde_json::Value> {
    let client = reqwest::Client::builder()
        .timeout(BUNDLE_TIMEOUT)
        .build()
        .map_err(|e| err_json("network_error", &format!("client build: {e}")))?;
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| err_json("network_error", &format!("bundle fetch: {e}")))?;
    if !resp.status().is_success() {
        return Err(err_json(
            "network_error",
            &format!("bundle HTTP {}", resp.status().as_u16()),
        ));
    }
    if let Some(len) = resp.content_length() {
        if len > MAX_BUNDLE_SIZE {
            return Err(err_json(
                "bundle_invalid",
                &format!("bundle too large: {len} bytes"),
            ));
        }
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| err_json("network_error", &format!("bundle read: {e}")))?;
    if bytes.len() as u64 > MAX_BUNDLE_SIZE {
        return Err(err_json(
            "bundle_invalid",
            &format!("bundle too large: {} bytes", bytes.len()),
        ));
    }
    Ok(bytes.to_vec())
}

/// Estrae lo zip in `<base>/web-override.pending`, valida index.html e fa
/// l'atomic swap su `<base>/web-override` + scrittura `.sha256`.
/// Mai install parziale: la dir finale viene toccata solo a estrazione valida.
fn install(base: &Path, zip_bytes: &[u8], content_sha: &str) -> Result<(), serde_json::Value> {
    let pending = base.join(format!("{OVERRIDE_DIR}.pending"));
    let final_dir = base.join(OVERRIDE_DIR);

    std::fs::create_dir_all(base).map_err(|e| io_err("create install dir", e))?;
    let _ = std::fs::remove_dir_all(&pending);

    extract_zip(zip_bytes, &pending)?;

    if !pending.join("index.html").is_file() {
        let _ = std::fs::remove_dir_all(&pending);
        return Err(err_json("bundle_invalid", "bundle missing index.html"));
    }

    if final_dir.exists() {
        std::fs::remove_dir_all(&final_dir).map_err(|e| io_err("remove old override", e))?;
    }
    std::fs::rename(&pending, &final_dir).map_err(|e| io_err("rename pending → final", e))?;
    std::fs::write(final_dir.join(".sha256"), content_sha)
        .map_err(|e| io_err("write .sha256", e))?;
    Ok(())
}

fn extract_zip(bytes: &[u8], dest: &Path) -> Result<(), serde_json::Value> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| err_json("bundle_invalid", &format!("zip open: {e}")))?;
    std::fs::create_dir_all(dest).map_err(|e| io_err("create pending dir", e))?;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| err_json("bundle_invalid", &format!("zip entry: {e}")))?;
        // Zip-slip guard: scarta entry con path che escono dalla destinazione.
        let Some(rel) = entry.enclosed_name() else {
            continue;
        };
        let out_path = dest.join(rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out_path).map_err(|e| io_err("create dir", e))?;
        } else {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| io_err("create parent", e))?;
            }
            let mut out = std::fs::File::create(&out_path).map_err(|e| io_err("create file", e))?;
            std::io::copy(&mut entry, &mut out).map_err(|e| io_err("write file", e))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    //! Parsing manifest + mapping errori, con server HTTP mock su loopback
    //! (stesso pattern di api/remote.rs).
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicU32, Ordering};

    pub(super) fn test_key() -> iroh::SecretKey {
        iroh::SecretKey::from_bytes(&[7; 32])
    }

    fn code(v: &serde_json::Value) -> &str {
        v.get("code").and_then(|c| c.as_str()).unwrap_or("")
    }

    /// Base dir temporanea unica per test.
    fn temp_base(tag: &str) -> PathBuf {
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "droplink-webupd-{}-{}-{}",
            tag,
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn build_zip(files: &[(&str, &str)]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            for (name, content) in files {
                w.start_file(*name, opts).unwrap();
                w.write_all(content.as_bytes()).unwrap();
            }
            w.finish().unwrap();
        }
        buf.into_inner()
    }

    /// Spawna un mock che serve `/manifest.json` + `/bundle.zip`.
    /// Ritorna l'URL del manifest.
    async fn serve_update(
        zip: Vec<u8>,
        content_sha: &str,
        zip_sha_override: Option<&str>,
    ) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let zip_sha = zip_sha_override
            .map(str::to_string)
            .unwrap_or_else(|| sha256_hex(&zip));
        let mut manifest = serde_json::json!({
            "sha256": content_sha,
            "zip_sha256": zip_sha,
            "url": format!("http://{addr}/bundle.zip"),
            "size": zip.len(),
        });
        let parsed: Manifest = serde_json::from_value(manifest.clone()).unwrap();
        manifest["signature"] = hex::encode(test_key().sign(signed_message(&parsed).as_bytes()).to_bytes()).into();
        let app = axum::Router::new()
            .route(
                "/manifest.json",
                axum::routing::get(move || {
                    let m = manifest.clone();
                    async move { axum::Json(m) }
                }),
            )
            .route(
                "/bundle.zip",
                axum::routing::get(move || {
                    let z = zip.clone();
                    async move { z }
                }),
            );
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        format!("http://{addr}/manifest.json")
    }

    // ── Firma dell'editore ───────────────────────────────────────

    /// Vettore prodotto con `crypto.sign(null, msg, key)` di Node, lo strumento che firma il manifest.
    #[test]
    fn firma_di_node_verificata_e_manifest_alterato_rifiutato() {
        let key = parse_key("4365c0fcf48e986231c51c22ca08ad31500c259087aca70ad257234ffff70b32").unwrap();
        let mut m = Manifest {
            sha256: "aaaa1111".into(),
            zip_sha256: "bbbb2222".into(),
            url: String::new(),
            signature: "217d43b32d15f6824df3914329817eff23fd801ee53796cc1c2c0366625cb26bfa251b3e725052cccf39aa13e33de4bb2a2df3d47d3062324d8fa4293d45ed09".into(),
        };
        assert!(signature_ok(&key, &m));
        assert!(!signature_ok(&parse_key(PUBLISHER_KEY).expect("chiave dell'editore valida"), &m));
        m.zip_sha256 = "cccc3333".into();
        assert!(!signature_ok(&key, &m));
    }

    #[tokio::test]
    async fn manifest_senza_firma_non_installa() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let body = r#"{"sha256":"aa","zip_sha256":"bb","url":"http://127.0.0.1:1/b.zip"}"#;
        let app = axum::Router::new().route("/manifest.json", axum::routing::get(move || async move { body }));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let base = temp_base("unsigned");
        let out = check_and_apply(&format!("http://{addr}/manifest.json"), &base).await;
        assert_eq!(code(&out), "signature_invalid");
        assert!(!base.join(OVERRIDE_DIR).exists());
    }

    // ── Manifest parsing ─────────────────────────────────────────

    #[test]
    fn manifest_parses_known_fields_and_ignores_extras() {
        let m: Manifest = serde_json::from_str(
            r#"{"sha256":"AB","zip_sha256":"CD","url":"https://x/y.zip","size":123}"#,
        )
        .unwrap();
        assert_eq!(m.sha256, "AB");
        assert_eq!(m.zip_sha256, "CD");
        assert_eq!(m.url, "https://x/y.zip");
    }

    #[test]
    fn manifest_missing_fields_fails() {
        assert!(serde_json::from_str::<Manifest>(r#"{"sha256":"AB"}"#).is_err());
    }

    // ── Flusso completo su mock loopback ─────────────────────────

    #[tokio::test]
    async fn happy_path_installs_atomically_and_reports_versions() {
        let zip = build_zip(&[
            ("index.html", "<html>v2</html>"),
            ("assets/app.js", "console.log('v2')"),
        ]);
        let url = serve_update(zip, "newsha111", None).await;
        let base = temp_base("happy");

        let out = check_and_apply(&url, &base).await;
        assert_eq!(out["ok"], true, "{out}");
        assert_eq!(out["updated"], true);
        assert_eq!(out["version_from"], serde_json::Value::Null);
        assert_eq!(out["version_to"], "newsha111");

        let dir = base.join("web-override");
        assert!(dir.join("index.html").is_file());
        assert!(dir.join("assets/app.js").is_file());
        assert_eq!(
            std::fs::read_to_string(dir.join(".sha256")).unwrap(),
            "newsha111"
        );
        // Niente residui di staging.
        assert!(!base.join("web-override.pending").exists());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn second_run_with_same_sha_is_up_to_date() {
        let zip = build_zip(&[("index.html", "<html/>")]);
        let url = serve_update(zip, "samesha22", None).await;
        let base = temp_base("uptodate");

        let first = check_and_apply(&url, &base).await;
        assert_eq!(first["updated"], true);

        let second = check_and_apply(&url, &base).await;
        assert_eq!(second["ok"], true);
        assert_eq!(second["updated"], false);
        assert_eq!(second["version_from"], "samesha22");
        assert_eq!(second["version_to"], "samesha22");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn zip_sha_mismatch_maps_to_hash_mismatch_and_installs_nothing() {
        let zip = build_zip(&[("index.html", "<html/>")]);
        let url = serve_update(zip, "sha333", Some("deadbeef")).await;
        let base = temp_base("hashmismatch");

        let out = check_and_apply(&url, &base).await;
        assert_eq!(out["ok"], false);
        assert_eq!(code(&out), "hash_mismatch");
        assert!(!base.join("web-override").exists());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn bundle_without_index_html_maps_to_bundle_invalid() {
        let zip = build_zip(&[("assets/app.js", "x")]);
        let url = serve_update(zip, "sha444", None).await;
        let base = temp_base("noindex");

        let out = check_and_apply(&url, &base).await;
        assert_eq!(code(&out), "bundle_invalid");
        assert!(!base.join("web-override").exists());
        assert!(!base.join("web-override.pending").exists());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn non_zip_payload_maps_to_bundle_invalid() {
        let not_a_zip = b"definitely not a zip".to_vec();
        let url = serve_update(not_a_zip, "sha555", None).await;
        let base = temp_base("badzip");

        let out = check_and_apply(&url, &base).await;
        assert_eq!(code(&out), "bundle_invalid");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn invalid_manifest_json_maps_to_manifest_invalid() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = axum::Router::new().route(
            "/manifest.json",
            axum::routing::get(|| async { "not json" }),
        );
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let base = temp_base("badmanifest");
        let out = check_and_apply(&format!("http://{addr}/manifest.json"), &base).await;
        assert_eq!(code(&out), "manifest_invalid");
    }

    #[tokio::test]
    async fn manifest_http_error_maps_to_network_error() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = axum::Router::new().route(
            "/manifest.json",
            axum::routing::get(|| async { axum::http::StatusCode::NOT_FOUND }),
        );
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let base = temp_base("manifest404");
        let out = check_and_apply(&format!("http://{addr}/manifest.json"), &base).await;
        assert_eq!(code(&out), "network_error");
    }

    #[tokio::test]
    async fn unreachable_server_maps_to_network_error() {
        // Porta chiusa garantita: bind+drop, poi usa l'addr.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);

        let base = temp_base("unreachable");
        let out = check_and_apply(&format!("http://{addr}/manifest.json"), &base).await;
        assert_eq!(code(&out), "network_error");
    }
}
