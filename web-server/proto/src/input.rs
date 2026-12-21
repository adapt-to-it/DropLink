//! Codice e link (§4): l'unica lettura di ciò che l'utente scrive, incolla o apre.

use crate::limits::{CODE_LEN, NODE_ID_LEN};

/// Riferimento a uno share ricavato dall'input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareRef {
    /// Base del relay (`schema://host[:porta]`) se l'input era un link `http(s)`.
    pub relay: Option<String>,
    /// Codice normalizzato (§4.1).
    pub code: String,
    /// `node_id` del mittente, se il link portava il frammento (§4.2).
    pub node_id: Option<String>,
}

/// Codice normalizzato (§4.1), o `None` se non è un codice.
pub fn normalize_code(input: &str) -> Option<String> {
    let code: String = input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    (code.len() == CODE_LEN && code.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(code)
}

/// Legge un codice, un link `https://<relay>/t/<CODICE>` o un link
/// `droplink://receive/<CODICE>`, con o senza `#<node_id>` (§4.3).
pub fn parse_share_input(input: &str) -> Option<ShareRef> {
    let s = input.trim();
    let (body, node_id) = match s.split_once('#') {
        Some((body, frag)) => (body, Some(node_id_of(frag)?)),
        None => (s, None),
    };

    let web = strip_prefix_ci(body, "https://")
        .map(|rest| ("https", rest))
        .or_else(|| strip_prefix_ci(body, "http://").map(|rest| ("http", rest)));

    let (relay, code) = if let Some(rest) = strip_prefix_ci(body, "droplink://receive/") {
        (None, normalize_code(rest)?)
    } else if let Some((scheme, rest)) = web {
        let end = rest.find(|c| c == '/' || c == '?').unwrap_or(rest.len());
        let (authority, path) = rest.split_at(end);
        if authority.is_empty() {
            return None;
        }
        let code_part = path.strip_prefix("/t/")?;
        let code_end = code_part.find(|c| c == '/' || c == '?').unwrap_or(code_part.len());
        let relay = format!("{scheme}://{authority}").to_lowercase();
        (Some(relay), normalize_code(&code_part[..code_end])?)
    } else {
        (None, normalize_code(body)?)
    };

    Some(ShareRef { relay, code, node_id })
}

/// Link completo che il mittente distribuisce (§4.2).
pub fn share_link(share_url: &str, node_id: &str) -> String {
    format!("{share_url}#{node_id}")
}

/// Frammento come `node_id`: 64 caratteri esadecimali minuscoli, altrimenti `None`.
fn node_id_of(frag: &str) -> Option<String> {
    let ok = frag.len() == NODE_ID_LEN
        && frag.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    ok.then(|| frag.to_string())
}

/// Prefisso senza distinzione di maiuscole/minuscole; `None` se non combacia.
fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| &s[prefix.len()..])
}
