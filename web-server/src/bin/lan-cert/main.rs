//! Emissione dei certificati LAN per dispositivo (`*.<slot>.<ZONE>`).
//! DNS autorevole per la sottozona delegata + `/api/cert` (ACME DNS-01) .
//! Design: `docs/certificati-lan-via-relay.md`.

mod cert;
mod dns;
mod slots;
#[path = "../../token.rs"]
mod token;

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use clap::Parser;
use instant_acme::{Account, AccountCredentials, LetsEncrypt, NewAccount};

/// Sottozona delegata e valori TXT delle verifiche DNS-01 in corso.
pub struct Zone {
    /// Minuscolo, senza punto finale. Es. `lan.droplnk.net`.
    pub name: String,
    /// Nameserver autorevole (MNAME del SOA e record NS dell'apice). Es. `ns1.droplnk.net`.
    pub ns: String,
    /// `<slot>` → valore TXT di `_acme-challenge.<slot>.<name>`.
    pub txt: Mutex<HashMap<String, String>>,
    /// URI dell'account ACME: va nel CAA `accounturi` (RFC 8657) all'apice.
    pub account_uri: String,
    /// Slot bloccati: NXDOMAIN per ogni nome, nessuna emissione né rinnovo.
    pub blocked: HashSet<String>,
    /// Valore del TXT di `_psl.<name>` (Public Suffix List). Vuoto = nessun record.
    pub psl: String,
}

pub struct AppState {
    pub zone: Arc<Zone>,
    pub account: Account,
    /// Cache dei certificati emessi: `<data_dir>/certs/<slot>.pem`. Tabella: `slots.json`.
    pub data_dir: PathBuf,
    /// Slot → chiave. Cambia solo con handshake ed emissione.
    pub table: Mutex<slots::Table>,
    /// Profilo ACME (`shortlived`); vuoto = predefinito della CA.
    pub profile: String,
    pub new_slots_per_week: usize,
    /// Chiave pubblica del relay: firma i token di ammissione (`cert::admitted`).
    pub relay: Option<iroh::EndpointId>,
    /// Serializza gli ordini ACME: uno alla volta.
    pub order_lock: tokio::sync::Mutex<()>,
    /// IP sorgente → (inizio finestra, ordini nella finestra).
    pub limiter: Mutex<HashMap<IpAddr, (Instant, u32)>>,
    /// Come `limiter`, per gli handshake che assegnano uno slot.
    pub assign_limiter: Mutex<HashMap<IpAddr, (Instant, u32)>>,
}

#[derive(Parser)]
struct Args {
    /// Vuota: DNS spento, `/api/cert*` risponde 503 e le app restano in HTTP.
    #[arg(long, env = "LAN_ZONE", default_value = "")]
    zone: String,
    #[arg(long, env = "LAN_NS", default_value = "")]
    ns: String,
    /// Slot bloccati, separati da virgola.
    #[arg(long, env = "LAN_BLOCKED_SLOTS", default_value = "")]
    blocked_slots: String,
    #[arg(long, env = "LAN_PSL_TXT", default_value = "")]
    psl_txt: String,
    #[arg(long, env = "DNS_ADDR", default_value = "0.0.0.0:53")]
    dns_addr: SocketAddr,
    #[arg(long, env = "HTTP_ADDR", default_value = "0.0.0.0:8090")]
    http_addr: SocketAddr,
    #[arg(long, env = "ACME_DIRECTORY", default_value = LetsEncrypt::Staging.url())]
    acme_directory: String,
    /// CA radice del server ACME, solo per server di test (Pebble).
    #[arg(long, env = "ACME_ROOT")]
    acme_root: Option<PathBuf>,
    #[arg(long, env = "DATA_DIR", default_value = "/data")]
    data_dir: PathBuf,
    #[arg(long, env = "ACME_PROFILE", default_value = "shortlived")]
    acme_profile: String,
    #[arg(long, env = "NEW_SLOTS_PER_WEEK", default_value_t = 40)]
    new_slots_per_week: usize,
    #[arg(long, env = "ACME_ACCOUNT_FILE")]
    account_file: Option<PathBuf>,
    /// `NodeID` del gateway, dal log di avvio del relay. Vuoto o non valido: nessuno è ammesso.
    #[arg(long, env = "RELAY_NODE_ID", default_value = "")]
    relay_node_id: String,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::from_default_env()).init();
    let args = Args::parse();
    // Il crate abilita sia ring sia aws-lc-rs: rustls non sceglie da solo.
    let _ = rustls::crypto::ring::default_provider().install_default();
    std::fs::create_dir_all(args.data_dir.join("certs"))?;

    let account = load_account(&args).await?;
    let zone = Arc::new(Zone {
        name: args.zone.trim_end_matches('.').to_ascii_lowercase(),
        ns: args.ns.trim_end_matches('.').to_ascii_lowercase(),
        txt: Mutex::default(),
        account_uri: account.id().to_owned(),
        blocked: args.blocked_slots.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect(),
        psl: args.psl_txt,
    });
    let mut table = slots::Table::load(&args.data_dir.join("slots.json"))?;
    table.blocked = zone.blocked.clone();
    let state = Arc::new(AppState {
        zone: zone.clone(),
        account,
        table: Mutex::new(table),
        data_dir: args.data_dir,
        profile: args.acme_profile,
        new_slots_per_week: args.new_slots_per_week,
        relay: args.relay_node_id.parse().ok(),
        order_lock: tokio::sync::Mutex::default(),
        limiter: Mutex::default(),
        assign_limiter: Mutex::default(),
    });

    let app = axum::Router::new()
        .route("/api/cert", axum::routing::post(cert::post_cert))
        .route("/api/cert/handshake", axum::routing::post(cert::post_handshake))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind(args.http_addr).await?;
    tracing::warn!("lan-cert: DNS {} HTTP {} account ACME {}", args.dns_addr, args.http_addr, zone.account_uri);
    if state.relay.is_none() {
        tracing::error!("lan-cert: RELAY_NODE_ID vuoto o non valido, nessuna richiesta sarà ammessa");
    }
    // Se il DNS cade, il processo esce e Docker lo riavvia: senza DNS ogni ordine fallisce.
    tokio::select! {
        r = async {
            if zone.name.is_empty() {
                std::future::pending().await
            }
            dns::serve(args.dns_addr, zone).await
        } => r,
        r = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()) => Ok(r?),
    }
}

/// Account ACME da `ACME_ACCOUNT_FILE` (per esempio un docker secret) o da
/// `<data_dir>/account-<hash directory>.json`, creato al primo avvio con permessi 0600.
/// Le credenziali contengono la chiave privata dell'account: non vanno mai nei log.
async fn load_account(args: &Args) -> anyhow::Result<Account> {
    use sha2::Digest;
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tag = hex::encode(&sha2::Sha256::digest(&args.acme_directory)[..4]);
    let path = args.account_file.clone().unwrap_or_else(|| args.data_dir.join(format!("account-{tag}.json")));
    let builder = || match &args.acme_root {
        Some(root) => Account::builder_with_root(root),
        None => Account::builder(),
    };
    if let Ok(json) = std::fs::read(&path) {
        let creds: AccountCredentials = serde_json::from_slice(&json)?;
        return Ok(builder()?.from_credentials(creds).await?);
    }
    let new = NewAccount { contact: &[], terms_of_service_agreed: true, only_return_existing: false };
    let (account, creds) = builder()?.create(&new, args.acme_directory.clone(), None).await?;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?
        .write_all(&serde_json::to_vec(&creds)?)?;
    Ok(account)
}
