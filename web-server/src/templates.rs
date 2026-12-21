use std::path::Path;
use std::sync::OnceLock;

use anyhow::{anyhow, Context, Result};

pub struct Templates {
    pub shared_css: String,
    pub hiw_css: String,
    pub landing: String,
    pub password: String,
    pub not_found: String,
    pub hiw_partial: String,
    pub file_card: String,
    pub banner_download: String,
}

static TEMPLATES: OnceLock<Templates> = OnceLock::new();

pub fn init(web_root: &Path) -> Result<()> {
    let read = |rel: &str| -> Result<String> {
        let p = web_root.join(rel);
        std::fs::read_to_string(&p)
            .with_context(|| format!("reading template {}", p.display()))
    };

    let t = Templates {
        shared_css: read("css/style.css")?,
        hiw_css: read("css/how-it-works.css")?,
        landing: read("templates/landing.html")?,
        password: read("templates/password.html")?,
        not_found: read("templates/not_found.html")?,
        hiw_partial: read("templates/partials/how-it-works.html")?,
        file_card: read("templates/partials/file-card.html")?,
        banner_download: read("templates/partials/banner-download.html")?,
    };

    TEMPLATES
        .set(t)
        .map_err(|_| anyhow!("templates already initialized"))
}

pub fn get() -> &'static Templates {
    TEMPLATES
        .get()
        .expect("templates not initialized — call templates::init() first")
}
