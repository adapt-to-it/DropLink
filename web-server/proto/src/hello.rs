//! Ammissione (§5.1): il testo che il client firma con la chiave dell'installazione.

use crate::VERSION;

/// Testo firmato in `hello`: `droplink-remote/2 hello:<host>:<nonce>`.
pub fn hello_message(host: &str, nonce: &str) -> String {
    format!("droplink-remote/{VERSION} hello:{host}:{nonce}")
}

/// Testo firmato con la chiave dell'installazione nelle richieste a `lan-cert`:
/// `droplink-remote/2 lan-cert:<fp>`. `fp` è l'impronta SHA-256, in esadecimale, della chiave
/// pubblica (SPKI) del certificato.
pub fn lan_cert_message(fp: &str) -> String {
    format!("droplink-remote/{VERSION} lan-cert:{fp}")
}

/// Host di un URL del relay come entra nella firma (§3): minuscolo, `host` o `host:porta`,
/// con la porta omessa se è quella dello schema. `None` se lo schema non è http, https, ws o wss.
pub fn relay_host(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let default_port: u16 = match scheme.to_ascii_lowercase().as_str() {
        "http" | "ws" => 80,
        "https" | "wss" => 443,
        _ => return None,
    };
    let end = rest.find(|c| c == '/' || c == '?').unwrap_or(rest.len());
    let authority = rest[..end].to_ascii_lowercase();
    // La `:` di un indirizzo IPv6 tra parentesi quadre non è una porta.
    let (host, port) = match authority.rfind(':') {
        Some(i) if !authority[i..].contains(']') => (&authority[..i], Some(&authority[i + 1..])),
        _ => (authority.as_str(), None),
    };
    if host.is_empty() {
        return None;
    }
    match port {
        None => Some(host.to_string()),
        Some(p) => {
            let p: u16 = p.parse().ok()?;
            Some(if p == default_port { host.to_string() } else { format!("{host}:{p}") })
        }
    }
}
