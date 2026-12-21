// Invio a un vicino: dalla richiesta all'esito, con fasi e codici d'errore.
// Le app preparano i file (accessi, zip, copie), poi chiamano `peer_send_start`
// e disegnano `DropLinkEvent::PeerSendState`.

use std::sync::{Mutex, MutexGuard};

use super::transfer::{await_decision, deliver_request, poll_status};
use crate::event_bus::{self, DropLinkEvent};
use crate::state::{block_on_with_qos, get_state};
use crate::types::FilePreview;

/// Fase dell'invio. Da `Waiting` in poi porta il `request_id`.
#[derive(Debug, Clone, PartialEq)]
enum Phase {
    Off,
    Sending,
    Waiting(String),
    Accepted(String),
    /// Il vicino ha iniziato a scaricare.
    Started(String),
    Rejected(String),
    Expired(String),
    Failed(&'static str),
}

impl Phase {
    fn to_event(&self, peer_name: &str) -> DropLinkEvent {
        let (phase, request_id, error) = match self {
            Phase::Off => ("off", None, None),
            Phase::Sending => ("sending", None, None),
            Phase::Waiting(id) => ("waiting", Some(id.clone()), None),
            Phase::Accepted(id) => ("accepted", Some(id.clone()), None),
            Phase::Started(id) => ("started", Some(id.clone()), None),
            Phase::Rejected(id) => ("rejected", Some(id.clone()), None),
            Phase::Expired(id) => ("expired", Some(id.clone()), None),
            Phase::Failed(c) => ("failed", None, Some(c.to_string())),
        };
        DropLinkEvent::PeerSendState {
            phase: phase.to_string(),
            request_id,
            peer_name: peer_name.to_string(),
            error,
        }
    }
}

/// Generazione dell'invio, fase, nome del vicino, file dell'invio e primo pull arrivato,
/// sotto lo stesso lock.
struct Slot {
    gen: u64,
    phase: Phase,
    peer_name: String,
    file_ids: Vec<String>,
    pulled: bool,
}

static SLOT: Mutex<Slot> = Mutex::new(Slot {
    gen: 0,
    phase: Phase::Off,
    peer_name: String::new(),
    file_ids: Vec::new(),
    pulled: false,
});

fn lock_slot() -> MutexGuard<'static, Slot> {
    SLOT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Nome del vicino a cui va il file, se `file_id` è dell'invio corrente: il pull del
/// vicino arriva senza nome, e il riepilogo del mittente lo mostra al posto di «Destinatario».
/// Chiamata all'inizio di ogni pull: segna anche che il vicino si è collegato.
pub(crate) fn peer_for_file(file_id: &str) -> Option<String> {
    let mut slot = lock_slot();
    let ours = !slot.peer_name.is_empty() && slot.file_ids.iter().any(|f| f == file_id);
    slot.pulled |= ours;
    ours.then(|| slot.peer_name.clone())
}

/// Attesa massima del primo pull dopo `accepted`. Il vicino rinuncia dopo
/// `PULL_MAX_RETRIES` + 1 = 3 tentativi di connect QUIC, ciascuno chiuso dall'idle
/// timeout di quinn (`quic_idle_timeout_secs` = 25 s), più 0,5 + 1 s di attesa: 76,5 s.
const FIRST_PULL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);

/// Invia la richiesta al vicino e ne segue l'esito. Ritorna subito.
/// Un nuovo avvio sostituisce l'invio in corso, che non emette più stati.
pub fn peer_send_start(peer_ip: &str, peer_port: u16, files: Vec<FilePreview>, sender_name: &str, peer_name: &str) {
    let file_ids: Vec<String> = files.iter().filter_map(|f| f.file_id.clone()).collect();
    let gen = {
        let mut slot = lock_slot();
        slot.gen += 1;
        slot.phase = Phase::Sending;
        slot.peer_name = peer_name.to_string();
        slot.file_ids = file_ids;
        slot.pulled = false;
        event_bus::emit(Phase::Sending.to_event(&slot.peer_name));
        slot.gen
    };
    // Dopo `sending`: l'app sa già che la sessione che si chiude non è quella nuova.
    crate::transfer::release_resume_holds();
    // Il totale annunciato da un invio accettato ma mai scaricato non vale per questo (BUG-38).
    crate::transfer_session::clear_expected();
    let host = peer_ip.to_string();
    let sender = sender_name.to_string();
    std::thread::spawn(move || run_cycle(gen, host, peer_port, registered_names(files), sender));
}

/// Il vicino salva il file col nome della richiesta: per un file registrato vale il
/// nome del core (`DropLink_….zip` per un archivio), non quello del file scratch.
fn registered_names(mut files: Vec<FilePreview>) -> Vec<FilePreview> {
    block_on_with_qos(async {
        let s = get_state().read().await;
        for f in &mut files {
            if let Some(sf) = f.file_id.as_ref().and_then(|id| s.shared_files.get(id)) {
                f.name = sf.entry.name.clone();
            }
        }
    });
    files
}

/// Annulla l'invio in corso. Solo da `sending` o `waiting` emette `off` e toglie
/// i file solo-diretti della richiesta; da qualsiasi altra fase non tocca nulla,
/// perché il vicino potrebbe stare scaricando.
pub fn peer_send_cancel() {
    let file_ids = {
        let mut slot = lock_slot();
        match cancel_slot(&mut slot) {
            Some(ids) => {
                event_bus::emit(Phase::Off.to_event(&slot.peer_name));
                ids
            }
            None => return,
        }
    };
    drop_peer_only(file_ids);
}

/// Logica pura di `peer_send_cancel`: sempre nuova generazione e fase `off`.
/// Ritorna i file dell'invio da togliere solo se l'invio era in corso.
fn cancel_slot(slot: &mut Slot) -> Option<Vec<String>> {
    slot.gen += 1;
    let in_corso = matches!(slot.phase, Phase::Sending | Phase::Waiting(_));
    slot.phase = Phase::Off;
    if in_corso {
        Some(std::mem::take(&mut slot.file_ids))
    } else {
        None
    }
}

/// Toglie da `shared_files` i file dell'invio che erano solo per il direct-send.
fn drop_peer_only(file_ids: Vec<String>) {
    let state = get_state().clone();
    block_on_with_qos(async {
        let mut s = state.write().await;
        for id in &file_ids {
            if s.shared_files.get(id).is_some_and(|sf| sf.peer_only) {
                s.shared_files.remove(id);
            }
        }
    });
}

/// Emette la fase solo se la generazione è ancora quella del ciclo.
fn publish(gen: u64, phase: Phase) {
    let mut slot = lock_slot();
    if slot.gen != gen {
        return;
    }
    slot.phase = phase.clone();
    event_bus::emit(phase.to_event(&slot.peer_name));
}

/// Codice d'errore della consegna dal messaggio del core.
fn classify(error: &str) -> &'static str {
    if error.contains("too_many_requests") || error.contains("429") {
        "busy"
    } else {
        "unreachable"
    }
}

/// Ciclo dell'invio, senza rete né event_bus: `deliver` consegna la richiesta,
/// `decide` attende l'esito dato il `request_id`, `first_pull` attende il primo pull
/// dopo `accepted` (falso se non arriva), `sink` riceve le fasi.
/// Si ferma appena `is_current` diventa falso.
fn run_send(
    is_current: impl Fn() -> bool,
    deliver: impl FnOnce() -> Result<String, String>,
    decide: impl FnOnce(String) -> &'static str,
    first_pull: impl FnOnce() -> bool,
    mut sink: impl FnMut(Phase),
) {
    let rid = match deliver() {
        Ok(rid) => rid,
        Err(e) => {
            if is_current() {
                sink(Phase::Failed(classify(&e)));
            }
            return;
        }
    };
    if !is_current() {
        return;
    }
    sink(Phase::Waiting(rid.clone()));
    if !is_current() {
        return;
    }
    let outcome = decide(rid.clone());
    let phase = match outcome {
        "accepted" => Phase::Accepted(rid.clone()),
        "rejected" => Phase::Rejected(rid.clone()),
        _ => Phase::Expired(rid.clone()),
    };
    if !is_current() {
        return;
    }
    let accepted = matches!(phase, Phase::Accepted(_));
    sink(phase);
    if !accepted {
        return;
    }
    // Accettato ma il vicino non si collega (rete cambiata, firewall): senza questo il
    // mittente non lo saprebbe mai, il vicino non ha modo di avvisarlo (BUG-38).
    let pulled = first_pull();
    if is_current() {
        sink(if pulled { Phase::Started(rid) } else { Phase::Failed(crate::error_code::NOT_CONNECTED) });
    }
}

fn run_cycle(gen: u64, host: String, peer_port: u16, files: Vec<FilePreview>, sender_name: String) {
    // Il vicino scarica i file a turno: senza il totale annunciato, il riepilogo del
    // mittente conta solo i pull già partiti (W14: «1 di 1» su 60 file).
    let pulled = files.iter().filter(|f| f.file_id.is_some());
    let expected = (pulled.clone().count() as u64, pulled.map(|f| f.size).sum::<u64>());
    run_send(
        move || lock_slot().gen == gen,
        || block_on_with_qos(deliver_request(&host, peer_port, files, &sender_name))
            .map_err(|e| e.to_string()),
        |rid| block_on_with_qos(await_decision(|| poll_status(&host, peer_port, &rid))),
        || wait_first_pull(gen),
        move |phase| {
            if matches!(phase, Phase::Accepted(_)) {
                crate::transfer_session::expect(expected.0, expected.1);
            }
            publish(gen, phase)
        },
    );
    // Rifiutato, scaduto o non consegnato: nessuno scaricherà i file solo-diretti.
    let ids = {
        let slot = lock_slot();
        let finito = matches!(slot.phase, Phase::Rejected(_) | Phase::Expired(_) | Phase::Failed(_));
        if slot.gen == gen && finito { slot.file_ids.clone() } else { Vec::new() }
    };
    drop_peer_only(ids);
}

/// Attende il primo pull dell'invio `gen` fino a `FIRST_PULL_TIMEOUT`.
/// Ritorna subito se l'invio è stato sostituito o annullato.
fn wait_first_pull(gen: u64) -> bool {
    let deadline = std::time::Instant::now() + FIRST_PULL_TIMEOUT;
    loop {
        let slot = lock_slot();
        if slot.pulled || slot.gen != gen || std::time::Instant::now() >= deadline {
            return slot.pulled;
        }
        drop(slot);
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

#[cfg(test)]
mod tests {
    //! Fasi dell'invio e annullamento senza rete, sleep né event_bus.
    use super::*;
    use std::cell::{Cell, RefCell};

    /// Esegue l'invio con esiti scriptati; il vicino si collega dopo `accepted`.
    /// Se `bump` è vero, la consegna cambia la generazione.
    fn drive(deliver: Result<&'static str, &'static str>, outcome: &'static str, bump: bool) -> Vec<Phase> {
        drive_pull(deliver, outcome, bump, true)
    }

    fn drive_pull(deliver: Result<&'static str, &'static str>, outcome: &'static str, bump: bool, pulled: bool) -> Vec<Phase> {
        let gen = Cell::new(1u64);
        let phases = RefCell::new(Vec::new());
        run_send(
            || gen.get() == 1,
            || {
                if bump {
                    gen.set(2);
                }
                deliver.map(String::from).map_err(String::from)
            },
            |_| outcome,
            || pulled,
            |p| phases.borrow_mut().push(p),
        );
        phases.into_inner()
    }

    fn slot_in(phase: Phase) -> Slot {
        Slot {
            gen: 1,
            phase,
            peer_name: "vicino".into(),
            file_ids: vec!["f1".into()],
            pulled: false,
        }
    }

    #[test]
    fn percorso_pieno_fino_a_started() {
        assert_eq!(
            drive(Ok("rid-1"), "accepted", false),
            vec![Phase::Waiting("rid-1".into()), Phase::Accepted("rid-1".into()), Phase::Started("rid-1".into())]
        );
    }

    #[test]
    fn accettata_senza_pull_e_not_connected() {
        assert_eq!(
            drive_pull(Ok("r"), "accepted", false, false),
            vec![Phase::Waiting("r".into()), Phase::Accepted("r".into()), Phase::Failed("not_connected")]
        );
    }

    #[test]
    fn coda_piena_e_busy() {
        assert_eq!(
            drive(Err("peer rejected: too_many_requests"), "accepted", false),
            vec![Phase::Failed("busy")]
        );
    }

    #[test]
    fn errore_di_rete_e_unreachable() {
        assert_eq!(
            drive(Err("QUIC connect failed: timeout"), "accepted", false),
            vec![Phase::Failed("unreachable")]
        );
    }

    #[test]
    fn rifiutata_ed_expired() {
        assert_eq!(
            drive(Ok("r"), "rejected", false),
            vec![Phase::Waiting("r".into()), Phase::Rejected("r".into())]
        );
        assert_eq!(
            drive(Ok("r"), "expired", false),
            vec![Phase::Waiting("r".into()), Phase::Expired("r".into())]
        );
    }

    #[test]
    fn nuovo_avvio_rende_muto_il_vecchio() {
        assert!(drive(Ok("r"), "accepted", true).is_empty());
        assert!(drive(Err("boom"), "accepted", true).is_empty());
    }

    #[test]
    fn cancel_durante_waiting_emette_off_poi_nulla() {
        let mut s = slot_in(Phase::Waiting("r".into()));
        assert_eq!(cancel_slot(&mut s), Some(vec!["f1".to_string()]));
        assert_eq!(s.phase, Phase::Off);
        assert_eq!(s.gen, 2);
        assert_eq!(cancel_slot(&mut s), None);
        assert_eq!(s.gen, 3);
    }

    #[test]
    fn cancel_da_off_non_emette_nulla() {
        let mut s = slot_in(Phase::Off);
        assert_eq!(cancel_slot(&mut s), None);
        assert_eq!(s.gen, 2);
    }

    #[test]
    fn cancel_dopo_accepted_non_tocca_i_file() {
        let mut s = slot_in(Phase::Accepted("r".into()));
        assert_eq!(cancel_slot(&mut s), None);
        assert_eq!(s.phase, Phase::Off);
        assert_eq!(s.gen, 2);
        assert_eq!(s.file_ids, vec!["f1".to_string()]);
    }

    #[test]
    fn classify_consegna_busy_e_unreachable() {
        assert_eq!(classify("too_many_requests"), "busy");
        assert_eq!(classify("HTTP 429"), "busy");
        assert_eq!(classify("connection refused"), "unreachable");
    }
}
