// Ricezione da codice o link: dal codice all'esito, con fasi e codici d'errore.
// Le app chiamano i comandi e disegnano `DropLinkEvent::RemoteReceiveState`.

use std::sync::{Mutex, MutexGuard};

use super::remote::{download_tickets, relay_base, resolve_share};
use super::remote_share::connect_once;
use super::transfer::cancel_all_transfers;
use super::ApiError;
use crate::event_bus::{self, DropLinkEvent, RemoteReceiveFile};
use crate::remote::Ticket;

/// Share risolto: codice, relay che lo ha risolto e file nell'ordine dei ticket.
#[derive(Debug, Clone, PartialEq)]
struct Share {
    id: String,
    relay: String,
    files: Vec<RemoteReceiveFile>,
}

/// Fase della ricezione. Da `Downloading` in poi porta lo share e i suoi file.
#[derive(Debug, Clone, PartialEq)]
enum Phase {
    Off,
    Resolving,
    /// `Some("wrong_password")` dopo una password errata.
    Password(Option<&'static str>),
    Downloading { share: Share, total: u32 },
    /// `received`: ricevuti di tutti i giri; `failed`: ticket falliti dell'ultimo giro.
    Done {
        share: Share,
        received: Vec<RemoteReceiveFile>,
        failed: Vec<Ticket>,
    },
    Error(&'static str),
}

impl Phase {
    fn to_event(&self) -> DropLinkEvent {
        let mut error = None;
        let mut share = None;
        let mut total = 0;
        let mut received = Vec::new();
        let mut failed = Vec::new();
        let phase = match self {
            Phase::Off => "off",
            Phase::Resolving => "resolving",
            Phase::Password(e) => {
                error = *e;
                "password"
            }
            Phase::Downloading { share: s, total: t } => {
                share = Some(s);
                total = *t;
                "downloading"
            }
            Phase::Done {
                share: s,
                received: r,
                failed: f,
            } => {
                share = Some(s);
                received = r.clone();
                failed = f.iter().map(ticket_file).collect();
                "done"
            }
            Phase::Error(c) => {
                error = Some(*c);
                "error"
            }
        };
        DropLinkEvent::RemoteReceiveState {
            phase: phase.to_string(),
            error: error.map(str::to_string),
            share_id: share.map(|s| s.id.clone()),
            relay: share.map(|s| s.relay.clone()),
            files: share.map(|s| s.files.clone()).unwrap_or_default(),
            total,
            received,
            failed,
        }
    }
}

/// Generazione della ricezione, fase e parametri della sessione, sotto lo stesso lock.
struct Slot {
    gen: u64,
    phase: Phase,
    relay_url: String,
    input: String,
    save_path: String,
    password: Option<String>,
}

static SLOT: Mutex<Slot> = Mutex::new(Slot {
    gen: 0,
    phase: Phase::Off,
    relay_url: String::new(),
    input: String::new(),
    save_path: String::new(),
    password: None,
});

fn lock_slot() -> MutexGuard<'static, Slot> {
    SLOT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Avvia una sessione nuova (zittisce la precedente): client remoto, resolve, download in `save_path`.
/// Ritorna subito; le fasi arrivano come eventi.
pub fn remote_receive_start(relay_url: &str, input: &str, save_path: &str) {
    let (relay_url, input, save_path) = (
        relay_url.to_string(),
        input.to_string(),
        save_path.to_string(),
    );
    let gen = {
        let mut slot = lock_slot();
        slot.gen += 1;
        slot.phase = Phase::Resolving;
        slot.relay_url = relay_url.clone();
        slot.input = input.clone();
        slot.save_path = save_path.clone();
        slot.password = None;
        slot.gen
    };
    spawn_cycle(gen, relay_url, input, save_path, None);
}

/// Con fase `password`: riprova il resolve con la password. Altrimenti non fa nulla.
pub fn remote_receive_password(password: &str) {
    let job = {
        let mut slot = lock_slot();
        if !matches!(slot.phase, Phase::Password(_)) {
            return;
        }
        slot.gen += 1;
        slot.phase = Phase::Resolving;
        slot.password = Some(password.to_string());
        (
            slot.gen,
            slot.relay_url.clone(),
            slot.input.clone(),
            slot.save_path.clone(),
        )
    };
    let (gen, relay_url, input, save_path) = job;
    spawn_cycle(gen, relay_url, input, save_path, Some(password.to_string()));
}

/// Con fase `done` e falliti: riscarica solo quelli. Altrimenti non fa nulla.
pub fn remote_receive_retry() {
    let job = {
        let mut slot = lock_slot();
        let Some((share, received, failed)) = retry_slot(&mut slot) else {
            return;
        };
        (slot.gen, slot.save_path.clone(), share, received, failed)
    };
    let (gen, save_path, share, received, failed) = job;
    std::thread::spawn(move || {
        let is_current = move || lock_slot().gen == gen;
        run_round(
            &is_current,
            share,
            failed,
            received,
            |tickets| download_tickets(tickets, &save_path),
            move |phase| publish(gen, phase),
        )
    });
}

/// Chiude la sessione. Emette `off` solo da `resolving`, `password`, `downloading`;
/// da `downloading` ferma anche i trasferimenti.
pub fn remote_receive_cancel() {
    let was = {
        let mut slot = lock_slot();
        let was = cancel_slot(&mut slot);
        if was.is_some() {
            event_bus::emit(Phase::Off.to_event());
        }
        was
    };
    if matches!(was, Some(Phase::Downloading { .. })) {
        cancel_all_transfers();
    }
}

/// Logica pura di `remote_receive_cancel`: sempre nuova generazione e fase `off`.
/// Ritorna la fase precedente solo se era in corso.
fn cancel_slot(slot: &mut Slot) -> Option<Phase> {
    slot.gen += 1;
    let prev = std::mem::replace(&mut slot.phase, Phase::Off);
    slot.relay_url.clear();
    slot.input.clear();
    slot.save_path.clear();
    slot.password = None;
    matches!(
        prev,
        Phase::Resolving | Phase::Password(_) | Phase::Downloading { .. }
    )
    .then_some(prev)
}

/// Logica pura di `remote_receive_retry`: con fase `done` e falliti porta la sessione in
/// `downloading` e ritorna share, ricevuti e ticket da riprovare.
fn retry_slot(slot: &mut Slot) -> Option<(Share, Vec<RemoteReceiveFile>, Vec<Ticket>)> {
    let (share, received, failed) = match &slot.phase {
        Phase::Done {
            share,
            received,
            failed,
        } if !failed.is_empty() => (share.clone(), received.clone(), failed.clone()),
        _ => return None,
    };
    slot.gen += 1;
    slot.phase = Phase::Downloading {
        share: share.clone(),
        total: u32::try_from(failed.len()).unwrap_or(u32::MAX),
    };
    Some((share, received, failed))
}

/// Emette la fase solo se la generazione è ancora quella del ciclo.
fn publish(gen: u64, phase: Phase) {
    let mut slot = lock_slot();
    if slot.gen != gen {
        return;
    }
    slot.phase = phase.clone();
    event_bus::emit(phase.to_event());
}

fn spawn_cycle(
    gen: u64,
    relay_url: String,
    input: String,
    save_path: String,
    password: Option<String>,
) {
    std::thread::spawn(move || {
        let is_current = move || lock_slot().gen == gen;
        run_cycle(
            &is_current,
            || resolve_input(&relay_url, &input, password.as_deref()),
            |tickets| download_tickets(tickets, &save_path),
            move |phase| publish(gen, phase),
        )
    });
}

/// Legge l'input (§4.3), si connette e risolve sul relay del link o, se manca, su quello
/// configurato. L'errore è un codice per le app.
fn resolve_input(relay_url: &str, input: &str, password: Option<&str>) -> Result<Vec<Ticket>, &'static str> {
    let share = droplink_proto::parse_share_input(input).ok_or("invalid_code")?;
    let relay = share.relay.clone().unwrap_or_else(|| relay_base(relay_url));
    connect_once(&relay, false)?;
    resolve_share(&relay, &share, password)
}

fn ticket_file(ticket: &Ticket) -> RemoteReceiveFile {
    RemoteReceiveFile {
        id: ticket.file.id.clone(),
        name: ticket.file.name.clone(),
        size: ticket.file.size,
        path: None,
    }
}

/// Emette la fase solo se `is_current` è ancora vero.
fn sink_if(is_current: &impl Fn() -> bool, sink: &mut impl FnMut(Phase), phase: Phase) {
    if is_current() {
        sink(phase);
    }
}

/// Ciclo di una sessione, senza rete né event_bus: `resolve` e `download`
/// eseguono un passo, `sink` riceve le fasi. Si ferma appena `is_current` diventa falso.
fn run_cycle(
    is_current: &impl Fn() -> bool,
    resolve: impl FnOnce() -> Result<Vec<Ticket>, &'static str>,
    download: impl FnOnce(Vec<Ticket>) -> Result<(Vec<RemoteReceiveFile>, Vec<Ticket>), ApiError>,
    mut sink: impl FnMut(Phase),
) {
    sink_if(is_current, &mut sink, Phase::Resolving);
    let resolved = resolve();
    if !is_current() {
        return;
    }
    let phase = match resolved {
        Ok(tickets) => {
            let share = Share {
                id: tickets[0].share_id.clone(),
                relay: tickets[0].relay.clone(),
                files: tickets.iter().map(ticket_file).collect(),
            };
            return run_round(is_current, share, tickets, Vec::new(), download, sink);
        }
        Err("password_required") => Phase::Password(None),
        Err("wrong_password") => Phase::Password(Some("wrong_password")),
        Err(code) => Phase::Error(code),
    };
    sink_if(is_current, &mut sink, phase);
}

/// Un giro di download: scarica `tickets`, poi `done` con i ricevuti cumulati e i falliti del giro.
fn run_round(
    is_current: &impl Fn() -> bool,
    share: Share,
    tickets: Vec<Ticket>,
    mut received: Vec<RemoteReceiveFile>,
    download: impl FnOnce(Vec<Ticket>) -> Result<(Vec<RemoteReceiveFile>, Vec<Ticket>), ApiError>,
    mut sink: impl FnMut(Phase),
) {
    let total = u32::try_from(tickets.len()).unwrap_or(u32::MAX);
    sink_if(
        is_current,
        &mut sink,
        Phase::Downloading {
            share: share.clone(),
            total,
        },
    );
    if !is_current() {
        return;
    }
    let (got, failed) = match download(tickets) {
        Ok(batch) => batch,
        Err(e) => {
            tracing::warn!("[RemoteReceive] download: {}", e);
            sink_if(is_current, &mut sink, Phase::Error("network_error"));
            return;
        }
    };
    if !is_current() {
        return;
    }
    received.extend(got);
    sink_if(
        is_current,
        &mut sink,
        Phase::Done {
            share,
            received,
            failed,
        },
    );
}

#[cfg(test)]
mod tests {
    //! Fasi, retry e annullamento senza rete, event_bus né lock globale.
    use super::*;
    use std::cell::{Cell, RefCell};

    const CODE: &str = "AB12CD";

    const RELAY: &str = "https://relay.example";

    fn ticket(name: &str, size: u64) -> Ticket {
        Ticket {
            relay: RELAY.into(),
            share_id: CODE.into(),
            node_id: "node".into(),
            addresses: vec![],
            password: None,
            file: droplink_proto::FileInfo { id: "ab".into(), name: name.into(), size },
        }
    }

    fn file(name: &str, size: u64, path: Option<&str>) -> RemoteReceiveFile {
        RemoteReceiveFile { id: "ab".into(), name: name.into(), size, path: path.map(str::to_string) }
    }

    type Batch = Result<(Vec<RemoteReceiveFile>, Vec<Ticket>), ApiError>;

    fn share(files: Vec<RemoteReceiveFile>) -> Share {
        Share { id: CODE.into(), relay: RELAY.into(), files }
    }

    fn slot_in(phase: Phase) -> Slot {
        Slot {
            gen: 1,
            phase,
            relay_url: "https://relay.example".into(),
            input: CODE.into(),
            save_path: "/tmp/out".into(),
            password: None,
        }
    }

    /// Esegue un ciclo con esiti scriptati e ritorna le fasi emesse.
    fn drive(resolve: Result<Vec<Ticket>, &'static str>, download: Batch) -> Vec<Phase> {
        let phases = RefCell::new(Vec::new());
        run_cycle(&|| true, || resolve, |_| download, |p| phases.borrow_mut().push(p));
        phases.into_inner()
    }

    #[test]
    fn successo_resolving_downloading_done() {
        let phases = drive(Ok(vec![ticket("a.txt", 10)]),
            Ok((vec![file("a.txt", 10, Some("/tmp/out/a.txt"))], vec![])),
        );
        let files = vec![file("a.txt", 10, None)];
        assert_eq!(
            phases,
            vec![
                Phase::Resolving,
                Phase::Downloading {
                    share: share(files.clone()),
                    total: 1,
                },
                Phase::Done {
                    share: share(files),
                    received: vec![file("a.txt", 10, Some("/tmp/out/a.txt"))],
                    failed: vec![],
                },
            ]
        );
    }

    #[test]
    fn password_richiesta_poi_errata_poi_giusta() {
        assert_eq!(
            drive(Err("password_required"), Ok((vec![], vec![]))),
            vec![Phase::Resolving, Phase::Password(None)]
        );
        assert_eq!(
            drive(Err("wrong_password"), Ok((vec![], vec![]))),
            vec![Phase::Resolving, Phase::Password(Some("wrong_password"))]
        );
        let phases = drive(Ok(vec![ticket("a.txt", 10)]),
            Ok((vec![file("a.txt", 10, Some("/p/a.txt"))], vec![])),
        );
        assert_eq!(phases.last(), Some(&Phase::Done {
            share: share(vec![file("a.txt", 10, None)]),
            received: vec![file("a.txt", 10, Some("/p/a.txt"))],
            failed: vec![],
        }));
    }

    #[test]
    fn ogni_altro_codice_e_error_con_quel_codice() {
        for code in ["relay_unreachable", "sender_mismatch", "unsupported_version", "rate_limited"] {
            assert_eq!(drive(Err(code), Ok((vec![], vec![]))), vec![Phase::Resolving, Phase::Error(code)]);
        }
    }

    #[test]
    fn resolve_not_found_e_error_not_found() {
        assert_eq!(
            drive(Err("not_found"), Ok((vec![], vec![]))),
            vec![Phase::Resolving, Phase::Error("not_found")]
        );
    }

    #[test]
    fn download_fallito_e_network_error() {
        assert_eq!(
            drive(Ok(vec![ticket("a.txt", 10)]),
                Err(ApiError::Internal("remote not connected".into())),
            ),
            vec![
                Phase::Resolving,
                Phase::Downloading {
                    share: share(vec![file("a.txt", 10, None)]),
                    total: 1,
                },
                Phase::Error("network_error"),
            ]
        );
    }

    #[test]
    fn gen_cambiato_durante_il_download_non_emette_done() {
        let gen = Cell::new(1u64);
        let phases = RefCell::new(Vec::new());
        run_cycle(
            &|| gen.get() == 1,
            || Ok(vec![ticket("a.txt", 10)]),
            |_| {
                gen.set(2);
                Ok((vec![file("a.txt", 10, Some("/p/a.txt"))], vec![]))
            },
            |p| phases.borrow_mut().push(p),
        );
        assert_eq!(
            phases.into_inner(),
            vec![
                Phase::Resolving,
                Phase::Downloading {
                    share: share(vec![file("a.txt", 10, None)]),
                    total: 1,
                },
            ]
        );
    }

    #[test]
    fn retry_scarica_solo_i_falliti_e_cumula_i_ricevuti() {
        let mut slot = slot_in(Phase::Done {
            share: share(vec![file("a.txt", 10, None), file("b.txt", 20, None)]),
            received: vec![file("a.txt", 10, Some("/p/a.txt"))],
            failed: vec![ticket("b.txt", 20)],
        });
        let (sh, received, failed) = retry_slot(&mut slot).expect("retry da done");
        assert_eq!(slot.phase, Phase::Downloading {
            share: sh.clone(),
            total: 1,
        });
        assert_eq!(failed, vec![ticket("b.txt", 20)]);

        let asked = RefCell::new(Vec::new());
        let phases = RefCell::new(Vec::new());
        run_round(
            &|| true,
            sh,
            failed,
            received,
            |tickets| {
                *asked.borrow_mut() = tickets;
                Ok((vec![file("b.txt", 20, Some("/p/b.txt"))], vec![]))
            },
            |p| phases.borrow_mut().push(p),
        );
        assert_eq!(asked.into_inner(), vec![ticket("b.txt", 20)]);
        assert_eq!(
            phases.into_inner().last(),
            Some(&Phase::Done {
                share: share(vec![file("a.txt", 10, None), file("b.txt", 20, None)]),
                received: vec![
                    file("a.txt", 10, Some("/p/a.txt")),
                    file("b.txt", 20, Some("/p/b.txt")),
                ],
                failed: vec![],
            })
        );
    }

    #[test]
    fn retry_fuori_da_done_non_fa_nulla() {
        let mut off = slot_in(Phase::Off);
        assert!(retry_slot(&mut off).is_none());
        assert_eq!(off.gen, 1);

        let mut done_ok = slot_in(Phase::Done {
            share: share(vec![file("a.txt", 10, None)]),
            received: vec![file("a.txt", 10, Some("/p/a.txt"))],
            failed: vec![],
        });
        assert!(retry_slot(&mut done_ok).is_none());
        assert_eq!(done_ok.gen, 1);
    }

    #[test]
    fn cancel_da_downloading_emette_off_poi_nulla() {
        let mut s = slot_in(Phase::Downloading {
            share: share(vec![file("a.txt", 10, None)]),
            total: 1,
        });
        assert!(matches!(cancel_slot(&mut s), Some(Phase::Downloading { .. })));
        assert_eq!(s.phase, Phase::Off);
        assert_eq!(s.gen, 2);
        assert!(s.relay_url.is_empty() && s.input.is_empty() && s.save_path.is_empty());
        assert_eq!(cancel_slot(&mut s), None);
        assert_eq!(s.gen, 3);
    }

    #[test]
    fn cancel_da_resolving_e_password_emette_off_senza_fermare_trasferimenti() {
        for phase in [Phase::Resolving, Phase::Password(None)] {
            let mut s = slot_in(phase);
            let was = cancel_slot(&mut s);
            assert!(matches!(was, Some(Phase::Resolving) | Some(Phase::Password(_))));
            assert_eq!(s.phase, Phase::Off);
        }
    }

    #[test]
    fn cancel_da_done_non_emette() {
        let mut s = slot_in(Phase::Done {
            share: share(vec![file("a.txt", 10, None)]),
            received: vec![file("a.txt", 10, Some("/p/a.txt"))],
            failed: vec![],
        });
        assert_eq!(cancel_slot(&mut s), None);
        assert_eq!(s.phase, Phase::Off);
        assert_eq!(s.gen, 2);
    }
}
