use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use anyhow::{anyhow, Context, Result};
use axum::http::{header, HeaderMap};

pub const SUPPORTED_LANGS: &[&str] = &["ar", "de", "el", "en", "es", "fr", "it", "ru", "zh"];
pub const DEFAULT_LANG: &str = "en";

type Bundle = HashMap<String, String>;

struct Translations {
    bundles: HashMap<String, Bundle>,
}

static TRANSLATIONS: OnceLock<Translations> = OnceLock::new();

pub fn init(web_root: &Path) -> Result<()> {
    let mut bundles: HashMap<String, Bundle> = HashMap::new();

    for lang in SUPPORTED_LANGS {
        let path = web_root.join("i18n").join(format!("{}.json", lang));
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading i18n bundle {}", path.display()))?;
        let bundle: Bundle = serde_json::from_str(&text)
            .with_context(|| format!("parsing i18n bundle {}", path.display()))?;
        bundles.insert((*lang).to_string(), bundle);
    }

    TRANSLATIONS
        .set(Translations { bundles })
        .map_err(|_| anyhow!("i18n already initialized"))
}

/// Return the full bundle for `lang`, falling back to DEFAULT_LANG if unknown.
/// The returned reference is valid for the lifetime of the program (bundles are
/// loaded once at boot and never mutated).
pub fn bundle_for(lang: &str) -> &'static HashMap<String, String> {
    let tr = TRANSLATIONS
        .get()
        .expect("i18n not initialized — call i18n::init() first");
    tr.bundles.get(lang).unwrap_or_else(|| {
        tr.bundles
            .get(DEFAULT_LANG)
            .expect("default lang bundle missing at boot")
    })
}

/// Detect the preferred language from the Accept-Language HTTP header.
/// Parses a full header with quality values (q=) and picks the best supported match.
/// Returns one of SUPPORTED_LANGS or DEFAULT_LANG.
///
/// Examples:
/// - "it-IT,it;q=0.9,en;q=0.8" → "it"
/// - "zh-Hant-TW,zh;q=0.9,en;q=0.5" → "zh"
/// - "pt-BR" → "en" (unsupported, fallback)
pub fn detect_lang(headers: &HeaderMap) -> &'static str {
    let raw = match headers
        .get(header::ACCEPT_LANGUAGE)
        .and_then(|v| v.to_str().ok())
    {
        Some(v) => v,
        None => return DEFAULT_LANG,
    };

    // Parse into (tag, q) pairs.
    let mut tags: Vec<(&str, f32)> = raw
        .split(',')
        .filter_map(|part| {
            let mut it = part.trim().split(';');
            let tag = it.next()?.trim();
            if tag.is_empty() || tag == "*" {
                return None;
            }
            let mut q = 1.0f32;
            for attr in it {
                let attr = attr.trim();
                if let Some(rest) = attr.strip_prefix("q=") {
                    if let Ok(parsed) = rest.parse::<f32>() {
                        q = parsed;
                    }
                }
            }
            Some((tag, q))
        })
        .collect();

    tags.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

    for (tag, _) in tags {
        let primary = tag.split(&['-', '_']).next().unwrap_or(tag).to_lowercase();
        for lang in SUPPORTED_LANGS {
            if primary == *lang {
                return resolve_static(lang);
            }
        }
    }

    DEFAULT_LANG
}

fn resolve_static(lang: &str) -> &'static str {
    match lang {
        "ar" => "ar",
        "de" => "de",
        "el" => "el",
        "en" => "en",
        "es" => "es",
        "fr" => "fr",
        "it" => "it",
        "ru" => "ru",
        "zh" => "zh",
        _ => DEFAULT_LANG,
    }
}

/// True if the language is written right-to-left.
pub fn is_rtl(lang: &str) -> bool {
    matches!(lang, "ar")
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn h(v: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(header::ACCEPT_LANGUAGE, HeaderValue::from_str(v).unwrap());
        h
    }

    #[test]
    fn detects_it_from_region() {
        assert_eq!(detect_lang(&h("it-IT,it;q=0.9,en;q=0.8")), "it");
    }

    #[test]
    fn detects_zh_from_script() {
        assert_eq!(detect_lang(&h("zh-Hant-TW,zh;q=0.9,en;q=0.5")), "zh");
    }

    #[test]
    fn falls_back_when_unsupported() {
        assert_eq!(detect_lang(&h("pt-BR,pt;q=0.9")), "en");
    }

    #[test]
    fn respects_q_priority() {
        assert_eq!(detect_lang(&h("en;q=0.5,fr;q=0.9")), "fr");
    }

    #[test]
    fn empty_header_defaults() {
        assert_eq!(detect_lang(&HeaderMap::new()), "en");
    }

    #[test]
    fn bundle_for_returns_requested_lang() {
        use std::path::Path;
        let _ = init(Path::new("web"));
        let b = bundle_for("it");
        assert!(b.contains_key("HIW_LAN_TITLE"), "it bundle must contain HIW_LAN_TITLE");
    }

    #[test]
    fn bundle_for_falls_back_to_default() {
        use std::path::Path;
        let _ = init(Path::new("web"));
        let b = bundle_for("xx-unknown");
        assert!(b.contains_key("HIW_LAN_TITLE"), "fallback bundle must contain HIW_LAN_TITLE");
    }
}
