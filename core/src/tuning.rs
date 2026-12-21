//! Parametri di rete e trasferimento modificabili a runtime.
//!
//! I default coincidono con i valori storici. Con la feature `dev-tuning` il
//! core legge `tuning.json` dalla cartella dati e `/api/dev/tuning` li cambia
//! a caldo; senza la feature restano i default.

use serde::{Deserialize, Serialize};
use std::sync::{Arc, OnceLock, RwLock};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Tuning {
    // QUIC trasporto (connessioni nuove)
    pub quic_stream_receive_window_mb: u32,
    pub quic_receive_window_mb: u32,
    pub quic_send_window_mb: u64,
    /// "bbr" | "cubic" | "newreno"
    pub quic_congestion: String,
    pub quic_initial_window_kb: u64,
    pub quic_initial_rtt_ms: u64,
    pub quic_initial_mtu: u16,
    pub quic_mtu_upper_bound: u16,
    pub quic_ack_eliciting_threshold: u32,
    pub quic_max_ack_delay_ms: u64,
    pub quic_keep_alive_secs: u64,
    pub quic_idle_timeout_secs: u64,
    /// Socket UDP: vale solo al riavvio del core.
    pub quic_udp_buffer_mb: usize,
    // Pull QUIC lato ricevente
    pub pull_channel_depth: usize,
    pub pull_accumulate_kb: usize,
    pub pull_writer_buf_kb: usize,
    pub pull_read_chunk_max_kb: usize,
    /// Chunk letti per chiamata dal ricevente: 0 = `read_chunk`, N = `read_chunks` con N buffer.
    /// 32 solo su macOS: test reale -13% di CPU a pari velocità; su Windows non misurato bene.
    pub pull_read_batch: usize,
    /// Offload di segmentazione UDP in invio (GSO/USO) per le connessioni nuove.
    pub quic_segmentation_offload: bool,
    /// `udp_socket::LanSocket` al posto del socket di quinn. Letto alla creazione del trasporto.
    pub quic_lan_socket: bool,
    /// Su Apple: socket UDP connesso per ogni peer (`udp_socket::LanSocket`).
    pub quic_peer_sockets: bool,
    /// ENOBUFS in invio: attesa e nuovo tentativo invece di perdere il pacchetto.
    pub quic_nobufs_wait: bool,
    // HTTP
    pub http_tcp_sndbuf_mb: usize,
    pub http_tcp_nodelay: bool,
    /// Tetto del buffer di lettura per i download HTTP grandi.
    pub http_read_buf_max_kb: usize,
    pub http_upload_buf_kb: usize,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            quic_stream_receive_window_mb: 64,
            quic_receive_window_mb: 64,
            quic_send_window_mb: 32,
            quic_congestion: "bbr".into(),
            quic_initial_window_kb: 1024,
            quic_initial_rtt_ms: 2,
            quic_initial_mtu: 1472,
            quic_mtu_upper_bound: 1472,
            quic_ack_eliciting_threshold: 10,
            quic_max_ack_delay_ms: 5,
            quic_keep_alive_secs: 10,
            quic_idle_timeout_secs: 25,
            quic_udp_buffer_mb: 8,
            pull_channel_depth: 16,
            pull_accumulate_kb: 4096,
            pull_writer_buf_kb: 4096,
            pull_read_chunk_max_kb: 8192,
            pull_read_batch: if cfg!(target_os = "macos") { 32 } else { 0 },
            quic_segmentation_offload: true,
            quic_lan_socket: true,
            quic_peer_sockets: true,
            quic_nobufs_wait: true,
            http_tcp_sndbuf_mb: 8,
            http_tcp_nodelay: true,
            http_read_buf_max_kb: 2048,
            http_upload_buf_kb: 2048,
        }
    }
}

static TUNING: OnceLock<RwLock<Arc<Tuning>>> = OnceLock::new();
static FILE: OnceLock<std::path::PathBuf> = OnceLock::new();

fn cell() -> &'static RwLock<Arc<Tuning>> {
    TUNING.get_or_init(|| RwLock::new(Arc::new(Tuning::default())))
}

/// Valori correnti.
pub fn get() -> Arc<Tuning> {
    cell().read().unwrap().clone()
}

/// Con `dev-tuning` carica `tuning.json` da `data_dir`, se esiste.
pub fn load(data_dir: &std::path::Path) {
    if !cfg!(feature = "dev-tuning") {
        return;
    }
    let path = FILE.get_or_init(|| data_dir.join("tuning.json"));
    if let Ok(t) = std::fs::read(path).map_err(|_| ()).and_then(|b| serde_json::from_slice::<Tuning>(&b).map_err(|_| ())) {
        tracing::info!("[Tuning] caricato {}", path.display());
        *cell().write().unwrap() = Arc::new(t);
    }
}

/// Sostituisce i valori e li salva in `tuning.json`.
pub fn set(t: Tuning) {
    if let Some(path) = FILE.get() {
        let _ = std::fs::write(path, serde_json::to_vec_pretty(&t).unwrap_or_default());
    }
    *cell().write().unwrap() = Arc::new(t);
}

/// Cartella dati letta da `load`, se nota.
pub fn data_dir() -> Option<&'static std::path::Path> {
    FILE.get().and_then(|p| p.parent())
}
