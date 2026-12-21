//! Bootstrap payload: emette uno <script type="application/json"> nell'HTML
//! contenente lingua, direzione, contesto della share e bundle i18n completo.
//! Letto a boot da web/static/js/i18n.js per popolare window.__droplink.

use serde::Serialize;

use crate::i18n;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareCtx<'a> {
    pub id: &'a str,
    pub os: &'static str,
    pub store_url: &'static str,
    pub has_password: bool,
    pub deep_link: String,
    pub file_count: usize,
    pub total_size_fmt: String,
}

/// Render the inline bootstrap script. Output is safe to embed inside HTML
/// (the </ → <\/ replacement prevents premature </script> closure).
pub fn render(lang: &str, dir: &str, share: &ShareCtx<'_>) -> String {
    let bundle = i18n::bundle_for(lang);
    let payload = serde_json::json!({
        "lang": lang,
        "dir": dir,
        "share": share,
        "t": bundle,
    });
    let escaped = serde_json::to_string(&payload)
        .expect("bootstrap serialization")
        .replace("</", "<\\/");
    format!(
        r#"<script type="application/json" id="__droplink-bootstrap">{}</script>"#,
        escaped
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn ctx() -> ShareCtx<'static> {
        ShareCtx {
            id: "abc123",
            os: "macOS",
            store_url: "https://apps.apple.com/it/app/droplink/id6744749117?mt=12",
            has_password: false,
            deep_link: "droplink://receive/abc123".to_string(),
            file_count: 2,
            total_size_fmt: "12.4 MB".to_string(),
        }
    }

    fn ensure_init() {
        let _ = i18n::init(Path::new("web"));
    }

    #[test]
    fn render_produces_valid_script_tag() {
        ensure_init();
        let html = render("it", "ltr", &ctx());
        assert!(html.starts_with(r#"<script type="application/json" id="__droplink-bootstrap">"#));
        assert!(html.ends_with("</script>"));
    }

    #[test]
    fn render_payload_is_valid_json() {
        ensure_init();
        let html = render("it", "ltr", &ctx());
        // Estrai il contenuto fra > e </script>
        let start = html.find('>').unwrap() + 1;
        let end = html.rfind("<").unwrap();
        let json = &html[start..end];
        let v: serde_json::Value = serde_json::from_str(json)
            .expect("bootstrap payload must be valid JSON");
        assert_eq!(v["lang"], "it");
        assert_eq!(v["dir"], "ltr");
        assert_eq!(v["share"]["hasPassword"], false);
        assert_eq!(v["share"]["fileCount"], 2);
        assert!(v["t"]["HIW_LAN_TITLE"].is_string(), "bundle must contain HIW_LAN_TITLE");
    }

    #[test]
    fn render_uses_default_lang_for_unknown() {
        ensure_init();
        let html = render("xx-unknown", "ltr", &ctx());
        let start = html.find('>').unwrap() + 1;
        let end = html.rfind("<").unwrap();
        let json = &html[start..end];
        let v: serde_json::Value = serde_json::from_str(json).unwrap();
        // Bundle di default è "en"
        let en_title = v["t"]["HIW_LAN_TITLE"].as_str().unwrap();
        assert!(!en_title.is_empty(), "fallback bundle must have non-empty title");
    }

    #[test]
    fn render_escapes_script_close() {
        ensure_init();
        let bad = ShareCtx {
            id: "xxx",
            os: "",
            store_url: "",
            has_password: false,
            deep_link: "droplink://</script><img/onerror=alert(1)>".to_string(),
            file_count: 0,
            total_size_fmt: String::new(),
        };
        let html = render("en", "ltr", &bad);
        // Conta le </script>: deve essercene esattamente UNA (la chiusura del tag).
        assert_eq!(
            html.matches("</script>").count(),
            1,
            "</script> in payload must be escaped to <\\/script>"
        );
    }
}
