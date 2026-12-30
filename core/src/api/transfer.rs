use crate::state::{block_on_with_qos, get_runtime, get_state};
use crate::types::{FilePreview, TransferRequest, TransferRequestStatus};
use super::ApiError;
use bytes::BytesMut;

// Canale, accumulo e buffer del pull: vedi crate::tuning.
// Retry su errore di rete: 2 retry → 3 tentativi totali, backoff 500ms*2^n
// (stesso pattern del path remoto in remote.rs).
const PULL_MAX_RETRIES: u32 = 2;

/// Get pending transfer requests (for the receiver UI).
pub fn get_pending_requests() -> Result<Vec<TransferRequest>, ApiError> {
    let state = get_state().clone();
    block_on_with_qos(async {
        let mut s = state.write().await;
        s.sweep_expired_requests();

        Ok(s.pending_requests.values()
            .filter(|r| r.status == TransferRequestStatus::Pending)
            .cloned()
            .collect())
    })
}

/// Accetta una richiesta (destinatario) e scarica in `save_dir` ogni file che ha un `file_id`.
/// Errore se la richiesta non c'è, è già decisa o è scaduta: in quel caso nessun download.
pub fn accept_transfer(request_id: &str, save_dir: &str) -> Result<(), ApiError> {
    let state = get_state().clone();
    let rid = request_id.to_string();
    let req = block_on_with_qos(async {
        let mut s = state.write().await;
        s.sweep_expired_requests();
        if let Some(req) = s.pending_requests.get_mut(&rid) {
            if req.status == TransferRequestStatus::Pending {
                req.status = TransferRequestStatus::Accepted;
                let req = req.clone();
                s.request_statuses.insert(rid.clone(), TransferRequestStatus::Accepted);
                s.accepted_request_ids.insert(rid);
                return Ok(req);
            }
        }
        Err(ApiError::Code(crate::error_code::REQUEST_EXPIRED))
    })?;
    // I pull partono insieme ma si registrano a turno: il totale della sessione si fissa qui.
    let pulled = req.files.iter().filter(|f| f.file_id.is_some());
    crate::transfer_session::expect(pulled.clone().count() as u64, pulled.map(|f| f.size).sum());
    for f in &req.files {
        let Some(file_id) = &f.file_id else { continue };
        // Il nome arriva dal peer: si tiene solo l'ultimo componente.
        let name = std::path::Path::new(&f.name).file_name()
            .and_then(|n| n.to_str()).unwrap_or("file");
        let save_path = std::path::Path::new(save_dir).join(name);
        pull_download_from_peer(&req.sender_ip, req.sender_port, file_id, name, f.size,
            &save_path.to_string_lossy(), &req.sender_name)?;
    }
    Ok(())
}

/// Reject a transfer request (receiver side).
pub fn reject_transfer(request_id: &str) -> Result<(), ApiError> {
    let state = get_state().clone();
    let rid = request_id.to_string();
    block_on_with_qos(async {
        let mut s = state.write().await;
        if let Some(req) = s.pending_requests.get_mut(&rid) {
            if req.status == TransferRequestStatus::Pending {
                req.status = TransferRequestStatus::Rejected;
                s.request_statuses.insert(rid, TransferRequestStatus::Rejected);
                return Ok(());
            }
        }
        Err(ApiError::Code(crate::error_code::REQUEST_EXPIRED))
    })
}

/// Get a QUIC connection to a peer, using cached connection or creating a new one.
/// `quic_port` is the peer's QUIC port (typically peer_port + 1).
async fn get_quic_connection(ip: &str, quic_port: u16) -> Result<quinn::Connection, ApiError> {
    let transport = crate::state::get_quic_transport()
        .ok_or_else(|| ApiError::Internal("QUIC transport not initialized".into()))?;
    let fingerprint = crate::peer_manager::get_peer_fingerprint(ip, quic_port.saturating_sub(1))
        .unwrap_or_default();
    let addr = std::net::SocketAddr::new(
        ip.parse().map_err(|e| ApiError::Internal(format!("invalid IP: {e}")))?,
        quic_port,
    );
    transport
        .get_or_connect(addr, &fingerprint)
        .await
        .map_err(|e| ApiError::Internal(format!("QUIC connect failed: {e}")))
}

/// Invia la richiesta di trasferimento al peer (lato mittente) e ritorna il `request_id`.
/// Non attende la decisione: la segue `peer_send` con `await_decision`.
pub(crate) async fn deliver_request(
    peer_ip: &str,
    peer_port: u16,
    files: Vec<FilePreview>,
    sender_name: &str,
) -> Result<String, ApiError> {
    let request_id = uuid::Uuid::new_v4().to_string();

    let state = get_state().clone();
    let display_name = sender_name.to_string();
    let rid = request_id.clone();
    let host = peer_ip.to_string();

    let mut s = state.write().await;
    // Invio diretto: da qui i file li serve solo il pull QUIC del peer, non le route HTTP.
    for id in files.iter().filter_map(|f| f.file_id.as_ref()) {
        if let Some(sf) = s.shared_files.get_mut(id) {
            sf.peer_only = true;
        }
    }
    // Include our own QUIC cert fingerprint so the receiver can learn it
    // when mDNS failed to propagate our TXT record. This lets the receiver
    // open a QUIC connection back toward us (e.g. for pull-based download)
    // without needing a second discovery round.
    let own_fp = crate::state::get_quic_transport()
        .map(|t| t.fingerprint().to_string())
        .unwrap_or_default();
    let metadata = serde_json::json!({
        "request_id": rid,
        "sender_name": display_name,
        "sender_ip": s.local_ip,
        "sender_port": s.config.port,
        "sender_fingerprint": own_fp,
        "files": files,
        "password_protected": s.share_password.is_some(),
        "pull_capable": true,
    });
    drop(s);

    // QUIC: peer's QUIC port = peer_port + 1
    let quic_port = peer_port + 1;
    let conn = get_quic_connection(&host, quic_port).await?;
    let (mut send, mut recv) = conn.open_bi().await
        .map_err(|e| ApiError::Internal(format!("open_bi: {e}")))?;

    crate::quic::write_header(&mut send, crate::quic::OP_TRANSFER_REQ, &metadata)
        .await
        .map_err(|e| ApiError::Internal(format!("write transfer_req: {e}")))?;
    send.finish()
        .map_err(|e| ApiError::Internal(format!("finish send: {e}")))?;

    let resp = crate::quic::read_response(&mut recv)
        .await
        .map_err(|e| ApiError::Internal(format!("read response: {e}")))?;

    let status = resp["status"].as_str().unwrap_or("");
    if status == "rejected" {
        return Err(ApiError::Internal(format!(
            "peer rejected: {}",
            resp["reason"].as_str().unwrap_or("unknown")
        )));
    }

    // Symmetric piggyback: if the receiver advertised its fingerprint in
    // the response, learn it so we're covered for future connections in
    // case our mDNS copy of their TXT is missing too.
    if let Some(recv_fp) = resp["receiver_fingerprint"].as_str() {
        crate::peer_manager::learn_fingerprint(&host, peer_port, recv_fp, None);
    }

    Ok(rid)
}

/// Stato di una richiesta sul peer ricevente, via opcode STATUS_POLL.
pub(crate) async fn poll_status(host: &str, peer_port: u16, request_id: &str) -> Result<String, ApiError> {
    let conn = get_quic_connection(host, peer_port + 1).await?;
    let (mut send, mut recv) = conn.open_bi().await
        .map_err(|e| ApiError::Internal(format!("open_bi: {e}")))?;
    let metadata = serde_json::json!({"request_id": request_id});
    crate::quic::write_header(&mut send, crate::quic::OP_STATUS_POLL, &metadata)
        .await
        .map_err(|e| ApiError::Internal(format!("write status_poll: {e}")))?;
    send.finish()
        .map_err(|e| ApiError::Internal(format!("finish: {e}")))?;
    let resp = crate::quic::read_response(&mut recv).await
        .map_err(|e| ApiError::Internal(format!("read response: {e}")))?;
    Ok(resp["status"].as_str().unwrap_or("expired").to_string())
}

const DECISION_POLL: std::time::Duration = std::time::Duration::from_millis(500);

/// Segue una richiesta inviata finché il peer la decide, e ritorna l'esito: `accepted`, `rejected` o `expired`.
/// Un errore di rete non chiude l'attesa: si riprova fino a `REQUEST_TTL`, poi è scaduta.
pub(crate) async fn await_decision<F, Fut>(mut poll: F) -> &'static str
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<String, ApiError>>,
{
    let deadline = tokio::time::Instant::now() + crate::state::REQUEST_TTL + DECISION_POLL;
    loop {
        tokio::time::sleep(DECISION_POLL).await;
        match poll().await.as_deref() {
            Ok("accepted") => return "accepted",
            Ok("rejected") => return "rejected",
            Ok("pending") | Err(_) if tokio::time::Instant::now() < deadline => {}
            _ => return "expired",
        }
    }
}

/// Download a file from a peer (pull-based transfer).
/// Returns immediately after spawning; progress is reported via event bus.
pub fn pull_download_from_peer(
    sender_ip: &str,
    sender_port: u16,
    file_id: &str,
    file_name: &str,
    file_size: u64,
    save_path: &str,
    peer_name: &str,
) -> Result<(), ApiError> {
    // Il nome del file arriva dal peer: un `..` porta la scrittura fuori dalla cartella scelta.
    if std::path::Path::new(save_path).components().any(|c| c == std::path::Component::ParentDir) {
        return Err(ApiError::Internal("save path contains '..'".into()));
    }
    let host = sender_ip.to_string();
    let fid = file_id.to_string();
    let fname = file_name.to_string();
    let fsize = file_size;
    let spath_in = save_path.to_string();
    let pname = peer_name.to_string();
    let rt = get_runtime();

    rt.spawn(async move {
        use crate::transfer::{TransferDirection, TransferNetwork, TransferSession};

        // Resolve collision on the destination path: Swift/callers pass a full file path,
        // but if that file already exists we must save as "name (1).ext" instead of overwriting.
        // Mirrors the behaviour of HTTP upload handlers in server.rs which call unique_path().
        let (spath, final_name) = {
            let path = std::path::Path::new(&spath_in);
            let parent = path.parent().unwrap_or_else(|| std::path::Path::new(""));
            let filename = path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&fname);
            let (resolved, resolved_name) = crate::server::unique_path(parent, filename);
            (resolved.to_string_lossy().to_string(), resolved_name)
        };
        let fname = final_name;

        let transfer_id = uuid::Uuid::new_v4().to_string();
        let session = TransferSession::new(
            transfer_id, fname.clone(),
            TransferDirection::Receiving, TransferNetwork::Lan,
            fsize, Some(pname.clone()), Some(fid.clone()),
        );

        // Un temporaneo per trasferimento: due omonimi della stessa richiesta scaricano insieme.
        let dir = std::path::Path::new(&spath).parent().unwrap_or_else(|| std::path::Path::new(""));
        let tmp_spath = dir.join(format!("{}.droplink.tmp", session.transfer_id)).to_string_lossy().to_string();

        tracing::info!(
            "[PerfDiag] pull_start: file='{}' size={} peer={}:{}",
            fname, fsize, host, sender_port
        );

        match pull_file(&host, sender_port, &fid, fsize, &tmp_spath, &session).await {
            Ok(()) => {
                let total_secs = session.started_at.elapsed().as_secs_f64();
                let avg_mbps = if total_secs > 0.0 { (fsize as f64 / total_secs) / (1024.0 * 1024.0) } else { 0.0 };

                // Il nome può essere stato preso nel frattempo da un omonimo.
                let (free, fname) = crate::server::unique_path(dir, &fname);
                let spath = free.to_string_lossy().to_string();
                if let Err(e) = tokio::fs::rename(&tmp_spath, &spath).await {
                    session.complete_failed(crate::transfer::coded(crate::error_code::WRITE_FAILED, format!("pull: rename '{}' → '{}' failed: {e}", tmp_spath, spath)));
                    let _ = tokio::fs::remove_file(&tmp_spath).await;
                    return;
                }

                tracing::info!(
                    "[PerfDiag] pull_done: file='{}' bytes={} time={:.2}s avg_MBps={:.1}",
                    fname, fsize, total_secs, avg_mbps
                );

                // Emit FileReceived per il flusso QUIC pull. I path HTTP (server.rs)
                // chiamano già `record_received_file`; qui replichiamo l'emissione
                // così la UI iOS popola `receivedFiles` e mostra la card "Apri" in
                // TransferCompletedView anche per i transfer LAN direct peer.
                let state = crate::state::get_state().clone();
                crate::server::record_received_file(
                    &state,
                    &session.transfer_id,
                    fname.clone(),
                    fsize,
                    spath.clone(),
                ).await;

                session.set_save_path(spath);
                session.complete_ok();
            }
            Err(PullAttemptError::Cancelled(msg)) => {
                session.complete_cancelled(msg);
                let _ = tokio::fs::remove_file(&tmp_spath).await;
            }
            Err(PullAttemptError::Fatal(msg) | PullAttemptError::Transient(msg)) => {
                session.complete_failed(msg);
                let _ = tokio::fs::remove_file(&tmp_spath).await;
            }
        }
    });

    Ok(())
}

/// Scarica `fid` nel file `tmp_spath`, preallocato a `fsize`, sulla connessione
/// QUIC in cache. Il chiamante cancella il tmp in caso di errore.
pub(crate) async fn pull_file(
    host: &str,
    sender_port: u16,
    fid: &str,
    fsize: u64,
    tmp_spath: &str,
    session: &crate::transfer::TransferSession,
) -> Result<(), PullAttemptError> {
    // Verifica spazio disco PRIMA della preallocazione: set_len crea un
    // file sparse su APFS/ext4 e riesce anche senza spazio reale — il
    // fallimento arriverebbe solo a metà trasferimento come I/O generico.
    let parent_dir = std::path::Path::new(tmp_spath)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    crate::disk::check_space(parent_dir, fsize)
        .map_err(|msg| PullAttemptError::Fatal(format!("pull: {msg}")))?;

    let file = tokio::fs::OpenOptions::new()
        .write(true).create(true).truncate(true)
        .open(tmp_spath).await
        .map_err(|e| PullAttemptError::Fatal(crate::transfer::coded(crate::transfer::write_error_code(&e), format!("pull: create '{tmp_spath}' failed: {e}"))))?;
    file.set_len(fsize).await
        .map_err(|e| PullAttemptError::Fatal(crate::transfer::coded(crate::transfer::write_error_code(&e), format!("pull: set_len failed: {e}"))))?;
    drop(file);

    // Retry con backoff: ogni tentativo riprende dall'offset flushato su disco.
    let quic_port = sender_port + 1;
    let progress = std::sync::atomic::AtomicU64::new(0);
    let mut flushed = 0;
    let mut last_err = String::new();
    for attempt in 0..=PULL_MAX_RETRIES {
        if attempt > 0 {
            let delay = std::time::Duration::from_millis(500 * 2u64.pow(attempt - 1));
            tracing::info!(
                "[Pull] retry {}/{} after {:?} (resume from {} bytes)",
                attempt, PULL_MAX_RETRIES, delay, flushed
            );
            tokio::time::sleep(delay).await;
            if session.is_cancelled() {
                return Err(PullAttemptError::Cancelled(crate::transfer::CANCEL_LOCAL_MSG));
            }
            // Un nuovo tentativo è progresso per `sweep_stale`: l'esito del pull lo
            // decide questo ciclo, non il watchdog mentre il pull riprende.
            session.entry.tracker.add_bytes(0, std::time::Instant::now(), session.started_at);
        }
        match pull_attempt(host, quic_port, fid, fsize, tmp_spath, session, &progress, &mut flushed).await {
            Err(PullAttemptError::Transient(msg)) => {
                tracing::warn!(
                    "[Pull] attempt {}/{} failed: {} (flushed {} bytes)",
                    attempt + 1, PULL_MAX_RETRIES + 1, msg, flushed
                );
                last_err = msg;
            }
            other => return other,
        }
    }
    // Tentativi finiti su errori di rete: è una connessione persa, non un errore generico (BUG-22).
    Err(PullAttemptError::Fatal(crate::transfer::coded(crate::error_code::CONNECTION_LOST, last_err)))
}

/// Errore di un singolo tentativo di pull.
pub(crate) enum PullAttemptError {
    /// Cancel dell'utente o del mittente (reset con CANCEL_BY_LOCAL): niente retry.
    Cancelled(&'static str),
    /// Non recuperabile (file sconosciuto lato sender, I/O disco): niente retry.
    Fatal(String),
    /// Errore di rete: il chiamante ritenta con resume da `bytes_flushed`.
    Transient(String),
}

/// Un singolo tentativo di pull: connect → DOWNLOAD_REQ con range → read loop → writer.
///
/// `bytes_flushed` è l'offset di resume in ingresso e viene aggiornato con i
/// byte effettivamente scritti+flushati dal writer thread. NON si può usare
/// `metadata(tmp).len()` come offset: il tmp è preallocato con `set_len(fsize)`,
/// quindi la sua len è sempre fsize. `progress` somma i byte ricevuti.
#[allow(clippy::too_many_arguments)]
async fn pull_attempt(
    host: &str,
    quic_port: u16,
    fid: &str,
    range_end: u64,
    tmp_spath: &str,
    session: &crate::transfer::TransferSession,
    progress: &std::sync::atomic::AtomicU64,
    bytes_flushed: &mut u64,
) -> Result<(), PullAttemptError> {
    use std::sync::atomic::Ordering::Relaxed;
    use PullAttemptError::{Cancelled, Fatal, Transient};

    let range_start = *bytes_flushed;
    let tun = crate::tuning::get();
    let (accumulate_target, writer_buf) = (tun.pull_accumulate_kb * 1024, tun.pull_writer_buf_kb * 1024);

    let conn = get_quic_connection(host, quic_port).await
        .map_err(|e| Transient(format!("pull QUIC connect: {e}")))?;

    let (mut send, mut recv) = conn.open_bi().await
        .map_err(|e| Transient(format!("pull open_bi: {e}")))?;

    let metadata = serde_json::json!({
        "file_id": fid,
        "range_start": range_start,
        "range_end": range_end,
    });
    crate::quic::write_header(&mut send, crate::quic::OP_DOWNLOAD_REQ, &metadata).await
        .map_err(|e| Transient(format!("pull write header: {e}")))?;
    let _ = send.finish();

    let resp = crate::quic::read_response(&mut recv).await
        .map_err(|e| Transient(format!("pull read resp: {e}")))?;

    if resp.get("error").is_some() {
        return Err(Fatal(crate::transfer::coded(crate::error_code::FILE_UNAVAILABLE, format!("pull: {}", resp["error"]))));
    }

    // Writer thread: seek all'offset di resume, poi BufWriter su thread
    // dedicato. Ritorna i byte scritti+flushati: è l'unico conteggio
    // affidabile per il resume del tentativo successivo.
    let mut std_file = std::fs::OpenOptions::new().write(true).open(tmp_spath)
        .map_err(|e| Fatal(format!("pull open file: {e}")))?;
    if range_start > 0 {
        use std::io::Seek;
        std_file.seek(std::io::SeekFrom::Start(range_start))
            .map_err(|e| Fatal(format!("pull seek: {e}")))?;
    }

    let (tx, mut wrx) = tokio::sync::mpsc::channel::<bytes::Bytes>(tun.pull_channel_depth);
    let writer_handle = tokio::task::spawn_blocking(move || {
        use std::io::Write;
        let mut writer = std::io::BufWriter::with_capacity(writer_buf, std_file);
        let mut written: u64 = 0;
        while let Some(chunk) = wrx.blocking_recv() {
            writer.write_all(&chunk)?;
            written += chunk.len() as u64;
        }
        writer.flush()?;
        Ok::<u64, std::io::Error>(written)
    });

    // QUIC read loop: read_chunk for zero-copy, accumulate before sending to writer.
    // Progress is reported by session's background task (1/sec).
    // EOF (Ok(None)) e errore di rete sono distinti: solo il secondo è transient
    // con certezza; l'EOF prematuro viene comunque ritentato col range residuo.
    let mut accum = BytesMut::with_capacity(accumulate_target);
    let mut received: u64 = 0;
    let read_buf_size = ((range_end - range_start) as usize).clamp(256 * 1024, tun.pull_read_chunk_max_kb * 1024);
    let mut read_err: Option<String> = None;
    let mut cancelled: Option<&'static str> = None;
    let mut overflow = false;
    // pull_read_batch > 0: read_chunks con N buffer per chiamata; 0: read_chunk.
    let batch = tun.pull_read_batch;
    let mut bufs = vec![bytes::Bytes::new(); batch];

    loop {
        if session.is_cancelled() {
            let _ = recv.stop(quinn::VarInt::from_u32(crate::quic::CANCEL_BY_LOCAL));
            cancelled = Some(crate::transfer::CANCEL_LOCAL_MSG);
            break;
        }
        let res = if batch > 0 {
            recv.read_chunks(&mut bufs).await
                .map(|o| o.map(|n| bufs[..n].iter_mut().map(std::mem::take).collect::<Vec<_>>()))
        } else {
            recv.read_chunk(read_buf_size, true).await
                .map(|o| o.map(|c| vec![c.bytes]))
        };
        match res {
            Ok(Some(chunks)) => {
                let mut writer_gone = false;
                for data in chunks {
                    let n = data.len() as u64;
                    // Il mittente dichiara la dimensione: oltre quella il pull si ferma.
                    if received + n > range_end - range_start {
                        let _ = recv.stop(quinn::VarInt::from_u32(crate::quic::CANCEL_BY_LOCAL));
                        overflow = true;
                        break;
                    }
                    accum.extend_from_slice(&data);
                    received += n;
                    let total = progress.fetch_add(n, Relaxed) + n;
                    session.entry.tracker.update(total, std::time::Instant::now(), session.started_at);

                    if accum.len() >= accumulate_target
                        && tx.send(accum.split().freeze()).await.is_err() {
                            writer_gone = true; // writer morto: l'errore emerge dal join sotto
                            break;
                        }
                }
                if writer_gone || overflow {
                    break;
                }
            }
            Ok(None) => break, // EOF: il sender ha chiuso lo stream
            Err(quinn::ReadError::Reset(c)) if u64::from(c) == crate::quic::CANCEL_BY_LOCAL as u64 => {
                cancelled = Some(crate::transfer::CANCEL_BY_SENDER_MSG);
                break;
            }
            Err(e) => {
                read_err = Some(format!("pull read: {e}"));
                break;
            }
        }
    }

    if cancelled.is_none() && read_err.is_none() && !accum.is_empty() {
        let _ = tx.send(accum.freeze()).await;
    }
    drop(tx);

    let written = match writer_handle.await {
        Ok(Ok(written)) => written,
        Ok(Err(e)) => return Err(Fatal(format!("pull writer io: {e}"))),
        Err(e) => return Err(Fatal(format!("pull writer join: {e}"))),
    };
    *bytes_flushed = range_start + written;
    // I byte ricevuti ma non scritti si riscaricano al prossimo tentativo.
    progress.fetch_sub(received.saturating_sub(written), Relaxed);

    if let Some(msg) = cancelled {
        return Err(Cancelled(msg));
    }
    if overflow {
        return Err(Fatal("pull: il mittente invia più byte di quelli dichiarati".into()));
    }
    if let Some(e) = read_err {
        return Err(Transient(e));
    }
    if *bytes_flushed < range_end {
        return Err(Transient(format!("pull incomplete: got {}/{} bytes", *bytes_flushed, range_end)));
    }
    Ok(())
}

// ─── Unified Transfers ───────────────────────────────────────────

pub fn cancel_transfer(id: &str) {
    crate::transfer::cancel(id);
}

pub fn cancel_all_transfers() {
    use crate::transfer::{TransferDirection, TransferNetwork};
    // Un upload verso un peer remoto passa dal link remoto: va fermato anche lui.
    // Iroh non interrompe un upload in corso, quindi lo stop del link resta l'unico modo.
    let remote_upload = crate::transfer::snapshot_active_filtered(Some(TransferDirection::Sending), None)
        .iter()
        .any(|t| t.network != TransferNetwork::Lan);
    crate::transfer::cancel_all();
    if remote_upload {
        let _ = super::stop_remote();
    }
}

pub fn pause_lan_downloads() {
    crate::transfer::pause_downloads();
}

pub fn resume_lan_downloads() {
    crate::transfer::resume_downloads();
}

pub fn get_transfers() -> Vec<crate::transfer::TransferInfo> {
    crate::transfer::snapshot()
}

pub fn clear_transfers() {
    crate::transfer::clear_completed();
    crate::transfer::clear_rejections();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Esito dell'attesa con il peer che risponde sempre `status` (o un errore di rete).
    async fn esito(status: Result<&'static str, ()>) -> &'static str {
        await_decision(|| async move {
            status.map(String::from).map_err(|_| ApiError::Internal("rete".into()))
        })
        .await
    }

    #[tokio::test(start_paused = true)]
    async fn attesa_accettata_rifiutata_scaduta() {
        assert_eq!(esito(Ok("accepted")).await, "accepted");
        assert_eq!(esito(Ok("rejected")).await, "rejected");
        let t0 = tokio::time::Instant::now();
        assert_eq!(esito(Ok("pending")).await, "expired");
        assert!(t0.elapsed() >= crate::state::REQUEST_TTL);
        assert_eq!(esito(Err(())).await, "expired");
        assert_eq!(esito(Ok("not_found")).await, "expired");
    }

    /// Accettare una richiesta autorizza il pull, non gli upload HTTP degli altri host.
    #[test]
    fn accept_non_abilita_la_ricezione() {
        let state = get_state().clone();
        let rid = format!("test-{}", uuid::Uuid::new_v4());
        block_on_with_qos(async {
            state.write().await.pending_requests.insert(rid.clone(), TransferRequest {
                request_id: rid.clone(),
                sender_name: "peer".into(),
                sender_ip: "127.0.0.1".into(),
                sender_port: 7878,
                files: vec![],
                password_protected: false,
                status: TransferRequestStatus::Pending,
                created_at: Some(std::time::Instant::now()),
            });
        });
        let before = block_on_with_qos(async { state.read().await.receiving_enabled });

        accept_transfer(&rid, "").unwrap();

        let after = block_on_with_qos(async {
            let mut s = state.write().await;
            s.pending_requests.remove(&rid);
            s.accepted_request_ids.remove(&rid);
            s.receiving_enabled
        });
        assert_eq!(before, after);
        assert!(!after);
    }

    /// Una richiesta oltre il TTL non si accetta più: niente download, stato `Expired`.
    #[test]
    fn accept_di_richiesta_scaduta_fallisce() {
        let state = get_state().clone();
        let rid = format!("test-{}", uuid::Uuid::new_v4());
        let old = std::time::Instant::now() - crate::state::REQUEST_TTL - std::time::Duration::from_secs(1);
        block_on_with_qos(async {
            state.write().await.pending_requests.insert(rid.clone(), TransferRequest {
                request_id: rid.clone(),
                sender_name: "peer".into(),
                sender_ip: "127.0.0.1".into(),
                sender_port: 7878,
                files: vec![],
                password_protected: false,
                status: TransferRequestStatus::Pending,
                created_at: Some(old),
            });
        });

        assert!(accept_transfer(&rid, "").is_err());
        let status = block_on_with_qos(async { state.read().await.request_statuses.get(&rid).cloned() });
        assert_eq!(status, Some(TransferRequestStatus::Expired));
    }
}
