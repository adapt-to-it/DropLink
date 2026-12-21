//! Sessione di trasferimento: l'aggregato che le app disegnano.
//!
//! Una sessione nasce col primo `transfer::register` quando non ce n'è una attiva
//! e finisce quando non resta nessun trasferimento attivo né `ModeHold`. Alla fine
//! emette `transfer_session_state` con `finished` e l'esito; il `register`
//! successivo apre una sessione nuova (il riepilogo precedente si azzera).
//! Il ciclo dei dati non è toccato: si legge il registry a 1 Hz da un thread.

use crate::event_bus::DropLinkEvent;
use crate::transfer::{TransferInfo, TransferState};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Sessione aperta: ultima istantanea di ogni suo trasferimento, inizio e generazione
/// (diversa per ogni sessione, il ticker si ferma quando non corrisponde più).
/// Le istantanee restano qui anche quando il registry scarta i conclusi più vecchi
/// (`MAX_COMPLETED`): byte e file N/M non tornano indietro.
struct Session {
    known: HashMap<String, TransferInfo>,
    start: Instant,
    gen: u64,
    /// File e byte annunciati prima che i trasferimenti partano (vedi `expect`).
    expected: (u64, u64),
    /// Byte della sessione all'ultimo avanzamento, e quando.
    moved: (u64, Instant),
}

/// Sotto questa soglia una pausa è normale (fra due file, un ritocco della rete).
const STALL_SECS: u64 = 3;

static SESSION: Mutex<Option<Session>> = Mutex::new(None);
/// Attesa annunciata prima che la sessione si apra.
static PENDING: Mutex<(u64, u64)> = Mutex::new((0, 0));

/// Annuncia file e byte di un lotto che parte a gruppi (download remoto): il totale
/// della sessione è fisso dall'inizio, invece di crescere mentre i file partono.
pub fn expect(files: u64, bytes: u64) {
    let mut guard = SESSION.lock().unwrap();
    match guard.as_mut() {
        Some(s) => s.expected = (s.expected.0 + files, s.expected.1 + bytes),
        None => *PENDING.lock().unwrap() = (files, bytes),
    }
}
/// Scarta l'attesa annunciata a sessione chiusa: un invio accettato ma mai
/// scaricato non deve finire nel totale dell'invio successivo (BUG-38).
pub fn clear_expected() {
    *PENDING.lock().unwrap() = (0, 0);
}

static NEXT_GEN: AtomicU64 = AtomicU64::new(1);

/// Da chiamare dopo ogni `register` (idle = false) e in `maybe_exit_transfer_mode`
/// (idle = nessun attivo e nessun `ModeHold`). Emette lo stato aggiornato,
/// avvia il ticker a 1 Hz a inizio sessione, emette `finished` quando idle.
pub fn on_changed(idle: bool) {
    // Il registry si legge con il lock di sessione rilasciato: snapshot() può
    // completare trasferimenti scaduti e richiamare on_changed.
    let snap = crate::transfer::snapshot();
    let (transfers, finished, elapsed, expected) = {
        let mut guard = SESSION.lock().unwrap();
        if guard.is_none() {
            if idle || !snap.iter().any(|t| t.state == TransferState::Active) {
                return;
            }
            let gen = NEXT_GEN.fetch_add(1, Ordering::SeqCst);
            let expected = std::mem::take(&mut *PENDING.lock().unwrap());
            *guard = Some(Session { known: HashMap::new(), start: Instant::now(), gen, expected, moved: (0, Instant::now()) });
            spawn_ticker(gen);
        }
        let s = guard.as_mut().unwrap();
        refresh(&mut s.known, snap);
        if idle {
            // I file di un invio arrivano a turno: la sessione si chiude solo se resta
            // ferma per IDLE_GRACE, altrimenti un vuoto tra due file la spezza in due.
            // Intanto l'aggregato va aggiornato: il riepilogo non mostra «0 file» (BUG-33).
            let gen = s.gen;
            std::thread::spawn(move || {
                std::thread::sleep(IDLE_GRACE);
                close_if_idle(gen);
            });
        }
        (s.known.values().cloned().collect::<Vec<_>>(), false, s.start.elapsed().as_secs_f64(), s.expected)
    };
    crate::event_bus::emit(aggregate(&transfers, finished, elapsed, expected));
}

const IDLE_GRACE: Duration = Duration::from_secs(1);

/// Chiude subito la sessione ferma, senza IDLE_GRACE: un invio nuovo non deve entrarci.
pub fn close_now() {
    let gen = SESSION.lock().unwrap().as_ref().map(|s| s.gen);
    if let Some(gen) = gen {
        close_if_idle(gen);
    }
}

/// Chiude la sessione `gen` con `finished` se nel frattempo non è ripartito nulla.
fn close_if_idle(gen: u64) {
    if !crate::transfer::is_idle() {
        return;
    }
    let snap = crate::transfer::snapshot();
    let (transfers, elapsed, expected) = {
        let mut guard = SESSION.lock().unwrap();
        match guard.take() {
            Some(mut s) if s.gen == gen => {
                refresh(&mut s.known, snap);
                (s.known.into_values().collect::<Vec<_>>(), s.start.elapsed().as_secs_f64(), s.expected)
            }
            other => {
                *guard = other;
                return;
            }
        }
    };
    crate::event_bus::emit(aggregate(&transfers, true, elapsed, expected));
}

/// Aggiorna le istantanee della sessione: quelle già note e i trasferimenti attivi nuovi.
/// Un id che il registry ha scartato resta con l'ultima istantanea (stato finale).
/// Un trasferimento nuovo dello stesso file sostituisce quello interrotto dalla rete
/// (`connection_lost`), fallito dopo i tentativi (`peer_unreachable`, download remoto)
/// o chiuso dalla ripresa stessa (`superseded`); non quello annullato dall'utente:
/// è la ripresa, e l'esito della sessione è il suo. Stesso file = stesso
/// `file_id`; senza `file_id` (remoto) stesso nome.
fn refresh(known: &mut HashMap<String, TransferInfo>, snap: Vec<TransferInfo>) {
    for t in snap {
        if !known.contains_key(&t.id) && t.state == TransferState::Active {
            known.retain(|_, k| {
                let same = match (&k.file_id, &t.file_id) {
                    (Some(a), Some(b)) => a == b,
                    _ => k.filename == t.filename,
                };
                !(same && k.direction == t.direction && matches!(reason_of(k), "connection_lost" | "peer_unreachable" | "superseded"))
            });
        }
        if t.state == TransferState::Active || known.contains_key(&t.id) {
            known.insert(t.id.clone(), t);
        }
    }
}

/// Aggregato puro dei trasferimenti della sessione (attivi e conclusi).
/// `finished`: la sessione è chiusa. `elapsed_secs`: dall'inizio della sessione.
/// `expected`: file e byte annunciati con `expect`, minimo del totale.
pub fn aggregate(transfers: &[TransferInfo], finished: bool, elapsed_secs: f64, expected: (u64, u64)) -> DropLinkEvent {
    let active: Vec<&TransferInfo> = transfers
        .iter()
        .filter(|t| t.state == TransferState::Active)
        .collect();

    let n = transfers.len() as u64;
    let completed = count_state(transfers, TransferState::Completed);
    let failed = count_state(transfers, TransferState::Failed);
    let cancelled = count_state(transfers, TransferState::Cancelled);

    let files_total = transfers
        .iter()
        .filter_map(|t| t.total_files)
        .fold(n.max(expected.0), u64::max);
    let sum_total: u64 = transfers.iter().map(|t| t.total_bytes).sum();
    let session_total = transfers
        .iter()
        .filter_map(|t| t.session_total_bytes)
        .max()
        .unwrap_or(0);
    let total_bytes = sum_total.max(session_total).max(expected.1);
    let bytes: u64 = transfers.iter().map(|t| t.bytes_transferred).sum();

    let speed_bps = if finished {
        0
    } else {
        active.iter().map(|t| t.speed_bps).sum()
    };
    let eta_secs = if speed_bps == 0 {
        0
    } else {
        total_bytes.saturating_sub(bytes) / speed_bps
    };
    let avg_speed_bps = if elapsed_secs > 0.0 {
        (bytes as f64 / elapsed_secs) as u64
    } else {
        0
    };

    // Direzione e peer dal trasferimento più vecchio della sessione.
    let oldest = transfers.iter().min_by_key(|t| t.started_at_epoch);
    let direction = oldest.map(|t| t.direction.as_str()).unwrap_or("");
    let peer_name = oldest
        .and_then(|t| t.peer_name.clone())
        .unwrap_or_default();

    // Rete e file dal trasferimento attivo più recente, altrimenti dall'ultimo.
    let recent = active
        .iter()
        .copied()
        .max_by_key(|t| t.started_at_epoch)
        .or_else(|| transfers.iter().max_by_key(|t| t.started_at_epoch));
    let network = recent.map(|t| t.network.as_str()).unwrap_or("unknown");
    let filename = recent.map(|t| t.filename.clone()).unwrap_or_default();

    let (outcome, reason, error) = if finished {
        // Un file annunciato che non è mai partito (annullato in coda) rende la sessione parziale.
        let outcome = if n > 0 && completed == n && completed >= expected.0 {
            "completed"
        } else if completed > 0 {
            "partial"
        } else if transfers.iter().any(|t| t.state == TransferState::Failed) {
            "failed"
        } else {
            "cancelled"
        };
        let first_failed = if outcome == "completed" {
            None
        } else {
            transfers
                .iter()
                .filter(|t| t.state != TransferState::Completed)
                .min_by_key(|t| t.started_at_epoch)
        };
        (
            Some(outcome.to_string()),
            first_failed.map(|t| reason_of(t).to_string()),
            first_failed.and_then(|t| t.error.clone()),
        )
    } else {
        (None, None, None)
    };

    DropLinkEvent::TransferSessionState {
        phase: if finished { "finished" } else { "active" }.into(),
        direction: direction.into(),
        peer_name,
        network: network.into(),
        filename,
        files_done: completed,
        files_total,
        bytes,
        total_bytes,
        speed_bps,
        eta_secs,
        elapsed_secs,
        avg_speed_bps,
        outcome,
        reason,
        error,
        completed,
        failed,
        cancelled,
        stalled_secs: 0,
    }
}

/// Segna la sessione ferma da `stalled` secondi (vedi `stalled_secs`).
fn with_stall(mut ev: DropLinkEvent, stalled: u64) -> DropLinkEvent {
    if stalled >= STALL_SECS {
        if let DropLinkEvent::TransferSessionState { stalled_secs, speed_bps, eta_secs, .. } = &mut ev {
            (*stalled_secs, *speed_bps, *eta_secs) = (stalled, 0, 0);
        }
    }
    ev
}

fn count_state(transfers: &[TransferInfo], state: TransferState) -> u64 {
    transfers.iter().filter(|t| t.state == state).count() as u64
}

fn reason_of(t: &TransferInfo) -> &'static str {
    crate::transfer::failure_reason(t.state, t.error.as_deref().unwrap_or(""))
}

/// Ticker a 1 Hz: emette lo stato `active` finché la sessione `gen` è aperta.
fn spawn_ticker(gen: u64) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(1));
        let snap = crate::transfer::snapshot();
        let (transfers, elapsed, expected, stalled) = {
            let mut guard = SESSION.lock().unwrap();
            match guard.as_mut() {
                Some(s) if s.gen == gen => {
                    refresh(&mut s.known, snap);
                    let bytes = s.known.values().map(|t| t.bytes_transferred).sum();
                    if bytes != s.moved.0 {
                        s.moved = (bytes, Instant::now());
                    }
                    let stalled = s.moved.1.elapsed().as_secs();
                    (s.known.values().cloned().collect::<Vec<_>>(), s.start.elapsed().as_secs_f64(), s.expected, stalled)
                }
                _ => return,
            }
        };
        crate::event_bus::emit(with_stall(aggregate(&transfers, false, elapsed, expected), stalled));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transfer::TransferNetwork;

    fn info(
        id: &str,
        state: TransferState,
        bytes: u64,
        total: u64,
        speed: u64,
        started: u64,
        error: Option<&str>,
    ) -> TransferInfo {
        TransferInfo {
            id: id.into(),
            filename: format!("{id}.bin"),
            direction: crate::transfer::TransferDirection::Sending,
            network: TransferNetwork::Lan,
            state,
            bytes_transferred: bytes,
            total_bytes: total,
            progress: 0.0,
            speed_bps: speed,
            eta_secs: None,
            elapsed_secs: 1.0,
            peer_name: Some("Peer".into()),
            started_at_epoch: started,
            completed_at_epoch: None,
            error: error.map(Into::into),
            file_id: None,
            save_path: None,
            total_files: None,
            session_total_bytes: None,
        }
    }

    fn json(ev: DropLinkEvent) -> serde_json::Value {
        serde_json::to_value(ev).unwrap()
    }

    #[test]
    fn un_invio_mai_scaricato_non_finisce_nel_successivo() {
        use crate::transfer::{complete, register, TransferDirection};
        let _g = crate::service_lifecycle::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        close_now();
        let id = format!("bug38-{}", uuid::Uuid::new_v4());
        expect(1, 100); // invio accettato, il vicino non si collega
        clear_expected(); // peer_send_start dell'invio dopo
        // Il pull del nuovo invio arriva prima che il mittente veda `accepted`.
        let _e = register(id.clone(), "f.bin".into(), TransferDirection::Sending, TransferNetwork::Lan, 100, None, None);
        expect(1, 100);
        let expected = SESSION.lock().unwrap().as_ref().map(|s| s.expected);
        complete(&id, TransferState::Completed, None);
        assert_eq!(expected, Some((1, 100)));
    }

    #[test]
    fn un_pull_fallito_per_qualsiasi_codice_e_fallito() {
        // BUG-35: il mittente ha tolto il file durante la ripresa → file_unavailable, non «annullato».
        for code in ["file_unavailable", "disk_full", "peer_unreachable"] {
            let msg = crate::transfer::coded(code, "x");
            let ts = vec![info("a", TransferState::Failed, 10, 100, 0, 1, Some(msg.as_str()))];
            let v = json(aggregate(&ts, true, 1.0, (1, 100)));
            assert_eq!(v["data"]["outcome"], "failed", "{code}");
            assert_eq!(v["data"]["reason"], code);
        }
        let ts = vec![info("a", TransferState::Cancelled, 10, 100, 0, 1, None)];
        assert_eq!(json(aggregate(&ts, true, 1.0, (1, 100)))["data"]["outcome"], "cancelled");
    }

    #[test]
    fn il_totale_annunciato_resta_fisso_mentre_i_file_partono() {
        // 2 di 5 file annunciati sono partiti: il totale è già 5 e 500 byte.
        let ts = vec![
            info("a", TransferState::Completed, 100, 100, 0, 1, None),
            info("b", TransferState::Active, 50, 100, 10, 2, None),
        ];
        let v = json(aggregate(&ts, false, 1.0, (5, 500)));
        assert_eq!(v["data"]["files_total"], 5);
        assert_eq!(v["data"]["total_bytes"], 500);
        // Annullato con 3 file ancora in coda: parziale, non completato.
        let ts = vec![
            info("a", TransferState::Completed, 100, 100, 0, 1, None),
            info("b", TransferState::Completed, 100, 100, 0, 2, None),
        ];
        let v = json(aggregate(&ts, true, 1.0, (5, 500)));
        assert_eq!(v["data"]["outcome"], "partial");
    }

    #[test]
    fn la_ripresa_del_pull_sostituisce_quello_interrotto_dalla_rete() {
        let lost = format!("{}: copy_buf: connection lost", crate::transfer::CONNECTION_LOST_MSG);
        let mut known = HashMap::new();
        refresh(&mut known, vec![
            info("a", TransferState::Active, 0, 10, 0, 1, None),
            info("b", TransferState::Active, 0, 10, 0, 1, None),
        ]);
        refresh(&mut known, vec![
            info("a", TransferState::Failed, 4, 10, 0, 1, Some(&lost)),
            info("b", TransferState::Failed, 4, 10, 0, 1, Some("pull: disk full")),
        ]);
        // Ripresa: stesso file di "a" con un id nuovo.
        let mut resumed = info("a2", TransferState::Active, 0, 10, 0, 2, None);
        resumed.filename = "a.bin".into();
        refresh(&mut known, vec![resumed]);
        let mut ids: Vec<_> = known.keys().cloned().collect();
        ids.sort();
        assert_eq!(ids, ["a2", "b"]);

        // Omonimi in sottocartelle diverse: il file_id li distingue.
        let mut known = HashMap::new();
        let mut x = info("x", TransferState::Failed, 4, 10, 0, 1, Some(&lost));
        x.file_id = Some("f1".into());
        known.insert("x".to_string(), x);
        let mut y = info("y", TransferState::Active, 0, 10, 0, 2, None);
        y.filename = "x.bin".into();
        y.file_id = Some("f2".into());
        refresh(&mut known, vec![y]);
        assert_eq!(known.len(), 2);
    }

    #[test]
    fn la_ripresa_sostituisce_il_superato_ma_non_l_annullato_dall_utente() {
        for (msg, files) in [(crate::transfer::SUPERSEDED_MSG, 1), (crate::transfer::CANCEL_LOCAL_MSG, 2)] {
            let mut known = HashMap::new();
            known.insert("s".to_string(), info("s", TransferState::Cancelled, 60, 100, 0, 1, Some(msg)));
            let mut again = info("s2", TransferState::Active, 60, 100, 0, 2, None);
            again.filename = "s.bin".into();
            refresh(&mut known, vec![again]);
            assert_eq!(known.len(), files, "{msg}");
        }
    }

    #[test]
    fn il_nuovo_tentativo_remoto_dopo_peer_unreachable_e_lo_stesso_file() {
        let unreachable = crate::transfer::coded(crate::error_code::PEER_UNREACHABLE, "last error");
        let mut known = HashMap::new();
        refresh(&mut known, vec![info("r", TransferState::Active, 0, 100, 0, 1, None)]);
        refresh(&mut known, vec![info("r", TransferState::Failed, 40, 100, 0, 1, Some(&unreachable))]);
        // Nuovo tentativo: id nuovo, riparte dai 40 byte già su disco.
        let mut again = info("r2", TransferState::Active, 40, 100, 0, 2, None);
        again.filename = "r.bin".into();
        refresh(&mut known, vec![again]);
        let all: Vec<_> = known.into_values().collect();
        let ev = json(aggregate(&all, false, 1.0, (0, 0)));
        assert_eq!(ev["data"]["files_total"], 1);
        assert_eq!(ev["data"]["total_bytes"], 100);
        assert_eq!(ev["data"]["bytes"], 40);
    }

    #[test]
    fn aggregate_active_session_of_three_files() {
        let ts = vec![
            info("a", TransferState::Completed, 100, 100, 0, 1, None),
            info("b", TransferState::Completed, 50, 50, 0, 2, None),
            info("c", TransferState::Active, 30, 100, 10, 3, None),
        ];
        let v = json(aggregate(&ts, false, 2.0, (0, 0)));
        assert_eq!(v["type"], "transfer_session_state");
        assert_eq!(v["data"]["phase"], "active");
        assert_eq!(v["data"]["direction"], "sending");
        assert_eq!(v["data"]["peer_name"], "Peer");
        assert_eq!(v["data"]["network"], "lan");
        assert_eq!(v["data"]["filename"], "c.bin");
        assert_eq!(v["data"]["files_done"], 2);
        assert_eq!(v["data"]["files_total"], 3);
        assert_eq!(v["data"]["bytes"], 180);
        assert_eq!(v["data"]["total_bytes"], 250);
        assert_eq!(v["data"]["speed_bps"], 10);
        assert_eq!(v["data"]["eta_secs"], 7);
        assert_eq!(v["data"]["avg_speed_bps"], 90);
        assert!(v["data"]["outcome"].is_null());
        assert!(v["data"]["reason"].is_null());
        assert_eq!(v["data"]["completed"], 2);
        assert_eq!(v["data"]["failed"], 0);
        assert_eq!(v["data"]["cancelled"], 0);
    }

    /// Più file di quanti conclusi il registry conservi (MAX_COMPLETED = 50): una cartella
    /// da 60 file inviati uno alla volta. Il registry vede solo l'attivo e gli ultimi 50
    /// conclusi; la sessione deve contarli tutti e il progresso non deve calare.
    #[test]
    fn session_over_registry_limit_keeps_totals() {
        const N: u64 = 60;
        const KEPT: usize = 50;
        let mut known = HashMap::new();
        let mut done: Vec<TransferInfo> = Vec::new();
        let mut last_bytes = 0u64;
        for i in 0..N {
            let id = format!("f{i}");
            // Snapshot del registry a metà file: attivo + ultimi 50 conclusi.
            let mut snap: Vec<TransferInfo> = done.iter().rev().take(KEPT).cloned().collect();
            snap.push(info(&id, TransferState::Active, 50, 100, 10, i, None));
            refresh(&mut known, snap);
            let ts: Vec<TransferInfo> = known.values().cloned().collect();
            let v = json(aggregate(&ts, false, 1.0, (0, 0)));
            let bytes = v["data"]["bytes"].as_u64().unwrap();
            assert!(bytes >= last_bytes, "file {i}: byte da {last_bytes} a {bytes}");
            last_bytes = bytes;
            assert_eq!(v["data"]["files_total"], i + 1);
            done.push(info(&id, TransferState::Completed, 100, 100, 0, i, None));
        }
        // Fine sessione: il registry ha solo gli ultimi 50 conclusi.
        let snap: Vec<TransferInfo> = done.iter().rev().take(KEPT).cloned().collect();
        refresh(&mut known, snap);
        let ts: Vec<TransferInfo> = known.values().cloned().collect();
        let v = json(aggregate(&ts, true, 1.0, (0, 0)));
        assert_eq!(v["data"]["outcome"], "completed");
        assert_eq!(v["data"]["files_done"], N);
        assert_eq!(v["data"]["files_total"], N);
        assert_eq!(v["data"]["bytes"], N * 100);
        assert_eq!(v["data"]["total_bytes"], N * 100);
    }

    #[test]
    fn aggregate_finished_partial() {
        let ts = vec![
            info("a", TransferState::Completed, 100, 100, 0, 1, None),
            info("b", TransferState::Cancelled, 10, 100, 0, 2, None),
            info("c", TransferState::Failed, 0, 100, 0, 3, Some("boom")),
        ];
        let v = json(aggregate(&ts, true, 4.0, (0, 0)));
        assert_eq!(v["data"]["phase"], "finished");
        assert_eq!(v["data"]["speed_bps"], 0);
        assert_eq!(v["data"]["eta_secs"], 0);
        assert_eq!(v["data"]["outcome"], "partial");
        assert_eq!(v["data"]["reason"], "cancelled_by_user");
        assert_eq!(v["data"]["completed"], 1);
        assert_eq!(v["data"]["failed"], 1);
        assert_eq!(v["data"]["cancelled"], 1);
    }

    #[test]
    fn aggregate_finished_cancelled() {
        let ts = vec![
            info("a", TransferState::Cancelled, 0, 100, 0, 1, None),
            info("b", TransferState::Cancelled, 0, 100, 0, 2, None),
        ];
        let v = json(aggregate(&ts, true, 1.0, (0, 0)));
        assert_eq!(v["data"]["outcome"], "cancelled");
        assert_eq!(v["data"]["reason"], "cancelled_by_user");
    }

    #[test]
    fn aggregate_finished_failed() {
        let ts = vec![
            info("a", TransferState::Failed, 0, 100, 0, 1, Some("disco pieno")),
            info("b", TransferState::Cancelled, 0, 100, 0, 2, None),
        ];
        let v = json(aggregate(&ts, true, 1.0, (0, 0)));
        assert_eq!(v["data"]["outcome"], "failed");
        assert_eq!(v["data"]["reason"], "error");
    }

    #[test]
    fn aggregate_files_total_from_total_files() {
        let mut a = info("a", TransferState::Active, 10, 100, 5, 1, None);
        a.total_files = Some(5);
        let v = json(aggregate(&[a], false, 1.0, (0, 0)));
        assert_eq!(v["data"]["files_total"], 5);
        assert_eq!(v["data"]["files_done"], 0);
    }

    #[test]
    fn la_sessione_ferma_azzera_velocita_ed_eta() {
        let t = [info("a", TransferState::Active, 400, 1000, 50, 1, None)];
        let ev = |stalled| serde_json::to_value(with_stall(aggregate(&t, false, 10.0, (0, 0)), stalled)).unwrap()["data"].clone();
        let v = ev(STALL_SECS - 1);
        assert_eq!((v["stalled_secs"].as_u64(), v["speed_bps"].as_u64(), v["eta_secs"].as_u64()), (Some(0), Some(50), Some(12)));
        let v = ev(25);
        assert_eq!((v["stalled_secs"].as_u64(), v["speed_bps"].as_u64(), v["eta_secs"].as_u64()), (Some(25), Some(0), Some(0)));
        assert_eq!(v["phase"], "active", "ferma non vuol dire finita: la ripresa resta possibile");
    }
}
