// Link remoto della condivisione: tentativi, tempi, fasi e codici d'errore.
// Le app chiamano `remote_share_start` e disegnano `DropLinkEvent::RemoteShareState`.

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use super::remote::{close_client, connect_remote, relay_base, share_remote};
use crate::event_bus::{self, DropLinkEvent};
use crate::state::{block_on_with_qos, get_state};
use droplink_proto::limits;

/// Tentativi di connessione al relay.
pub const REMOTE_SHARE_ATTEMPTS: u8 = 3;

/// Timeout del connect al relay. Lo scaduto è l'errore `relay_unreachable`.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Attese prima del tentativo 2 e del tentativo 3.
const RETRY_WAITS: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(4)];

/// Fase d'errore quando la condivisione è `locked` (password obbligatoria senza password).
const PASSWORD_REQUIRED: &str = "password_required";
/// Codice d'errore generico del link, già mostrato da tutte le app.
const CONNECTION: &str = crate::error_code::CONNECTION;

/// Fase corrente del link remoto.
#[derive(Debug, Clone, PartialEq)]
enum Phase {
    Off,
    Connecting(u8),
    Preparing,
    /// `renewed`: la riconnessione ha dato un codice nuovo.
    Active { code: String, url: String, renewed: bool },
    /// Il link attivo è caduto: `attempt` 0 appena cade, poi tentativo di recupero.
    Reconnecting { attempt: u8, max: u8, code: String, url: String },
    /// Tentativi esauriti: serve un reconnect manuale.
    Lost { code: String, url: String },
    Error(&'static str),
}

impl Phase {
    fn to_event(&self) -> DropLinkEvent {
        let (phase, attempt, max_attempts, code, url, error, renewed) = match self {
            Phase::Off => ("off", 0, REMOTE_SHARE_ATTEMPTS, None, None, None, false),
            Phase::Connecting(n) => {
                ("connecting", *n, REMOTE_SHARE_ATTEMPTS, None, None, None, false)
            }
            Phase::Preparing => ("preparing", 0, REMOTE_SHARE_ATTEMPTS, None, None, None, false),
            Phase::Active { code, url, renewed } => (
                "active",
                0,
                REMOTE_SHARE_ATTEMPTS,
                Some(code.clone()),
                Some(url.clone()),
                None,
                *renewed,
            ),
            Phase::Reconnecting { attempt, max, code, url } => (
                "reconnecting",
                *attempt,
                *max,
                Some(code.clone()),
                Some(url.clone()),
                None,
                false,
            ),
            Phase::Lost { code, url } => (
                "lost",
                0,
                REMOTE_SHARE_ATTEMPTS,
                Some(code.clone()),
                Some(url.clone()),
                None,
                false,
            ),
            Phase::Error(c) => {
                ("error", 0, REMOTE_SHARE_ATTEMPTS, None, None, Some(c.to_string()), false)
            }
        };
        DropLinkEvent::RemoteShareState {
            phase: phase.to_string(),
            attempt,
            max_attempts,
            code,
            url,
            error,
            renewed,
        }
    }
}

/// Generazione del ciclo e fase corrente, sotto lo stesso lock.
struct Slot {
    gen: u64,
    phase: Phase,
}

static SLOT: Mutex<Slot> = Mutex::new(Slot {
    gen: 0,
    phase: Phase::Off,
});

fn lock_slot() -> MutexGuard<'static, Slot> {
    SLOT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Relay dell'ultimo `remote_share_start`: il riavvio dopo `password_required` lo riusa.
static SAVED_RELAY: Mutex<Option<String>> = Mutex::new(None);

fn saved_relay() -> Option<String> {
    SAVED_RELAY.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn password_locked_now() -> bool {
    let state = get_state().clone();
    block_on_with_qos(async { state.read().await.password_locked() })
}

/// Avvia in un thread il link remoto dei file condivisi e ritorna subito.
/// Con la password obbligatoria senza password non si connette: fase `password_required`.
/// Una nuova chiamata, `stop_remote` o `end_remote_share` invalidano quella in corso.
pub fn remote_share_start(relay_url: &str) {
    let locked = password_locked_now();
    let gen = {
        let mut slot = lock_slot();
        slot.gen += 1;
        *SAVED_RELAY.lock().unwrap_or_else(|e| e.into_inner()) = Some(relay_url.to_string());
        if locked {
            slot.phase = Phase::Error(PASSWORD_REQUIRED);
            event_bus::emit(slot.phase.to_event());
            return;
        }
        slot.gen
    };
    let relay = relay_base(relay_url);
    std::thread::spawn(move || run_cycle(gen, relay));
}

/// Reazione del link remoto al cambio di "password obbligatoria" o di password,
/// chiamata da `set_require_password` e `set_share_password` a lock rilasciato.
/// `locked`: la card va in `password_required`. Libero: riparte dal relay salvato
/// se la card era in `password_required`.
pub(crate) fn password_changed(locked: bool) {
    password_changed_with(locked, remote_share_start, || block_on_with_qos(close_client(get_state())));
}

/// Se il link era aperto e va in `password_required`, il client remoto si chiude:
/// `close` e `restart` sono iniettati, così il test non usa la rete.
fn password_changed_with(locked: bool, restart: impl FnOnce(&str), close: impl FnOnce()) {
    let (relaunch, closing) = {
        let mut slot = lock_slot();
        let (emit, relaunch) = password_slot(&mut slot, locked, saved_relay());
        let closing = emit.is_some();
        if let Some(phase) = emit {
            event_bus::emit(phase.to_event());
        }
        (relaunch, closing)
    };
    if closing {
        close();
    }
    if let Some(url) = relaunch {
        restart(&url);
    }
}

/// Logica pura di `password_changed`: ritorna la fase da emettere, se c'è, e il relay
/// da riavviare, se c'è.
fn password_slot(
    slot: &mut Slot,
    locked: bool,
    relay: Option<String>,
) -> (Option<Phase>, Option<String>) {
    if locked {
        return (end_slot(slot, Some(PASSWORD_REQUIRED)), None);
    }
    if slot.phase == Phase::Error(PASSWORD_REQUIRED) {
        (None, relay)
    } else {
        (None, None)
    }
}

/// Chiude la card remota: `error` = None → `off`, Some(codice) → `error`.
/// Emette solo se la fase è `connecting`, `preparing`, `active`, `reconnecting` o `lost`.
pub(crate) fn end_remote_share(error: Option<&'static str>) {
    let mut slot = lock_slot();
    if let Some(phase) = end_slot(&mut slot, error) {
        event_bus::emit(phase.to_event());
    }
}

/// Logica pura di `end_remote_share`: ritorna la fase da emettere, se c'è.
fn end_slot(slot: &mut Slot, error: Option<&'static str>) -> Option<Phase> {
    slot.gen += 1;
    if !matches!(
        slot.phase,
        Phase::Connecting(_)
            | Phase::Preparing
            | Phase::Active { .. }
            | Phase::Reconnecting { .. }
            | Phase::Lost { .. }
    ) {
        return None;
    }
    slot.phase = match error {
        Some(code) => Phase::Error(code),
        None => Phase::Off,
    };
    Some(slot.phase.clone())
}

/// Cambio di stato del link attivo, segnalato dal canale di controllo verso il relay.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LinkEvent {
    /// Il canale è caduto: il recupero sta per partire.
    Dropped,
    /// Tentativo di recupero `attempt` di `max`.
    Retrying { attempt: u8, max: u8 },
    /// Recupero riuscito; `renewed` se il relay ha dato un codice nuovo.
    Restored { code: String, url: String, renewed: bool },
    /// Tentativi esauriti.
    Lost,
}

/// Aggiorna la fase con un evento del link; ignorato se nessun link è attivo.
pub(crate) fn link_changed(ev: LinkEvent) {
    let mut slot = lock_slot();
    if let Some(phase) = link_slot(&mut slot, ev) {
        event_bus::emit(phase.to_event());
    }
}

/// Logica pura di `link_changed`: ritorna la fase da emettere, se c'è.
/// Agisce solo da active, reconnecting o lost. `Dropped` va sempre a reconnecting
/// tentativo 0; `Retrying`, `Restored` e `Lost` agiscono solo da reconnecting o lost.
fn link_slot(slot: &mut Slot, ev: LinkEvent) -> Option<Phase> {
    let (code, url, down) = match &slot.phase {
        Phase::Active { code, url, .. } => (code.clone(), url.clone(), false),
        Phase::Reconnecting { code, url, .. } | Phase::Lost { code, url } => {
            (code.clone(), url.clone(), true)
        }
        _ => return None,
    };
    let next = match ev {
        LinkEvent::Dropped => Phase::Reconnecting {
            attempt: 0,
            max: limits::RECONNECT_DELAYS.len() as u8,
            code,
            url,
        },
        LinkEvent::Retrying { attempt, max } if down => Phase::Reconnecting {
            attempt,
            max,
            code,
            url,
        },
        LinkEvent::Restored { code, url, renewed } if down => Phase::Active {
            code,
            url,
            renewed,
        },
        LinkEvent::Lost if down => Phase::Lost { code, url },
        _ => return None,
    };
    slot.phase = next.clone();
    Some(next)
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

/// Ciclo dei tentativi, senza rete né event_bus: `connect` e `share` eseguono un passo,
/// `wait` attende, `sink` riceve le fasi. Si ferma appena `is_current` diventa falso.
fn run_attempts(
    is_current: impl Fn() -> bool,
    mut connect: impl FnMut() -> Result<(), &'static str>,
    mut share: impl FnMut() -> Result<(String, String), &'static str>,
    mut wait: impl FnMut(Duration),
    mut sink: impl FnMut(Phase),
) {
    let mut last = CONNECTION;
    for attempt in 1..=REMOTE_SHARE_ATTEMPTS {
        if !is_current() {
            return;
        }
        sink(Phase::Connecting(attempt));
        let result = match connect() {
            Ok(()) => {
                if !is_current() {
                    return;
                }
                sink(Phase::Preparing);
                share()
            }
            Err(e) => Err(e),
        };
        if !is_current() {
            return;
        }
        match result {
            Ok((code, url)) => {
                sink(Phase::Active {
                    code,
                    url,
                    renewed: false,
                });
                return;
            }
            Err(e) => {
                last = e;
                // Riprovare non cambia l'esito.
                if matches!(e, "no_files" | "too_many_files" | "unsupported_version") {
                    break;
                }
                if attempt < REMOTE_SHARE_ATTEMPTS {
                    wait(RETRY_WAITS[usize::from(attempt - 1)]);
                }
            }
        }
    }
    sink(Phase::Error(last));
}

fn run_cycle(gen: u64, relay: String) {
    run_attempts(
        move || lock_slot().gen == gen,
        || connect_once(&relay, true),
        share_once,
        std::thread::sleep,
        move |phase| publish(gen, phase),
    );
}

/// Una connessione alla volta: invio e ricezione possono partire insieme.
static CONNECTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Si connette al relay, con timeout, se il client remoto non c'è già. Per condividere
/// (`exact`) il client deve stare su quel relay; per ricevere ne basta uno qualsiasi,
/// perché `resolve` e il DERP del mittente si usano sul relay del codice.
pub(crate) fn connect_once(relay: &str, exact: bool) -> Result<(), &'static str> {
    let state = get_state().clone();
    block_on_with_qos(async {
        let connect = async {
            let _one = CONNECTING.lock().await;
            if state.read().await.remote.as_ref().is_some_and(|c| !exact || c.relay() == relay) {
                return Ok(());
            }
            connect_remote(&state, relay).await
        };
        tokio::time::timeout(CONNECT_TIMEOUT, connect).await.unwrap_or(Err("relay_unreachable"))
    })
}

/// Condivide i file; su fallimento chiude il client, senza passare da `stop_remote`.
fn share_once() -> Result<(String, String), &'static str> {
    let result = share_remote();
    if result.is_err() {
        block_on_with_qos(close_client(get_state()));
    }
    result
}

/// La password chiesta deve proteggere il link remoto: se il relay non conferma il
/// `register` entro `PASSWORD_ACK_TIMEOUT` (§5.2) il link si chiude con l'errore
/// `connection`. Gira su un thread, a lock rilasciato.
pub(crate) fn close_unless_protected(ack: tokio::sync::oneshot::Receiver<bool>) {
    std::thread::spawn(move || {
        block_on_with_qos(async {
            let wait = Duration::from_secs(limits::PASSWORD_ACK_TIMEOUT);
            if matches!(tokio::time::timeout(wait, ack).await, Ok(Ok(true))) {
                return;
            }
            tracing::warn!("[RemoteShare] Password non confermata dal relay: link remoto chiuso");
            end_remote_share(Some(CONNECTION));
            close_client(get_state()).await;
        })
    });
}

#[cfg(test)]
mod tests {
    //! Tentativi, attese, fasi e classificazione senza rete, sleep né event_bus.
    use super::*;
    use std::cell::{Cell, RefCell};

    type Share = Result<(String, String), &'static str>;

    const URL: &str = "https://share.example/t/AB12CD";

    fn ok_share() -> Share {
        Ok(("AB12CD".into(), URL.into()))
    }

    fn active() -> Phase {
        Phase::Active {
            code: "AB12CD".into(),
            url: URL.into(),
            renewed: false,
        }
    }

    fn reconnecting(attempt: u8) -> Phase {
        Phase::Reconnecting {
            attempt,
            max: 3,
            code: "AB12CD".into(),
            url: URL.into(),
        }
    }

    struct Trace {
        phases: Vec<Phase>,
        waits: Vec<Duration>,
        connects: usize,
    }

    /// Esegue il ciclo con esiti scriptati. Se `bump` è vero, l'attesa cambia la generazione.
    fn drive(connects: Vec<Result<(), &'static str>>, shares: Vec<Share>, bump: bool) -> Trace {
        let gen = Cell::new(1u64);
        let phases = RefCell::new(Vec::new());
        let waits = RefCell::new(Vec::new());
        let connect_calls = Cell::new(0usize);
        let mut connects = connects.into_iter();
        let mut shares = shares.into_iter();
        run_attempts(
            || gen.get() == 1,
            || {
                connect_calls.set(connect_calls.get() + 1);
                connects.next().unwrap_or(Ok(()))
            },
            || shares.next().unwrap_or_else(|| Err("unexpected share")),
            |d| {
                waits.borrow_mut().push(d);
                if bump {
                    gen.set(2);
                }
            },
            |p| phases.borrow_mut().push(p),
        );
        Trace {
            phases: phases.into_inner(),
            waits: waits.into_inner(),
            connects: connect_calls.get(),
        }
    }

    #[test]
    fn success_at_first_attempt() {
        let t = drive(vec![Ok(())], vec![ok_share()], false);
        assert_eq!(t.phases, vec![Phase::Connecting(1), Phase::Preparing, active()]);
        assert!(t.waits.is_empty());
    }

    #[test]
    fn two_failures_wait_two_and_four_seconds() {
        let t = drive(
            vec![Err("relay_unreachable"), Err("relay_unreachable"), Ok(())],
            vec![ok_share()],
            false,
        );
        assert_eq!(
            t.phases,
            vec![
                Phase::Connecting(1),
                Phase::Connecting(2),
                Phase::Connecting(3),
                Phase::Preparing,
                active(),
            ]
        );
        assert_eq!(t.waits, vec![Duration::from_secs(2), Duration::from_secs(4)]);
    }

    #[test]
    fn three_failures_end_with_last_code() {
        let t = drive(
            vec![Ok(()), Ok(()), Ok(())],
            vec![
                Err("connection"),
                Err("connection"),
                Err("network"),
            ],
            false,
        );
        assert_eq!(
            t.phases,
            vec![
                Phase::Connecting(1),
                Phase::Preparing,
                Phase::Connecting(2),
                Phase::Preparing,
                Phase::Connecting(3),
                Phase::Preparing,
                Phase::Error("network"),
            ]
        );
        assert_eq!(t.waits, vec![Duration::from_secs(2), Duration::from_secs(4)]);
        assert_eq!(t.connects, 3);
    }

    #[test]
    fn no_files_stops_without_retry() {
        let t = drive(vec![Ok(())], vec![Err("no_files")], false);
        assert_eq!(
            t.phases,
            vec![Phase::Connecting(1), Phase::Preparing, Phase::Error("no_files")]
        );
        assert!(t.waits.is_empty());
        assert_eq!(t.connects, 1);
    }

    #[test]
    fn gen_change_during_wait_emits_nothing_after() {
        let t = drive(vec![Err("relay_unreachable"), Ok(())], vec![ok_share()], true);
        assert_eq!(t.phases, vec![Phase::Connecting(1)]);
        assert_eq!(t.waits, vec![Duration::from_secs(2)]);
        assert_eq!(t.connects, 1);
    }

    #[test]
    fn end_with_code_from_active_emits_error_then_end_none_is_silent() {
        let mut slot = Slot { gen: 1, phase: active() };
        assert_eq!(
            end_slot(&mut slot, Some("relay_unreachable")),
            Some(Phase::Error("relay_unreachable"))
        );
        assert_eq!(end_slot(&mut slot, None), None);
        assert_eq!(slot.gen, 3);
    }

    #[test]
    fn end_from_off_emits_nothing() {
        let mut slot = Slot { gen: 1, phase: Phase::Off };
        assert_eq!(end_slot(&mut slot, None), None);
        assert_eq!(slot.gen, 2);
    }

    #[test]
    fn end_from_reconnecting_goes_off() {
        let mut slot = Slot { gen: 1, phase: reconnecting(1) };
        assert_eq!(end_slot(&mut slot, None), Some(Phase::Off));
        assert_eq!(slot.phase, Phase::Off);
    }

    #[test]
    fn dropped_from_active_goes_reconnecting_zero_with_same_code() {
        let mut slot = Slot { gen: 1, phase: active() };
        assert_eq!(link_slot(&mut slot, LinkEvent::Dropped), Some(reconnecting(0)));
        assert_eq!(slot.phase, reconnecting(0));
    }

    #[test]
    fn retrying_sets_attempt() {
        let mut slot = Slot { gen: 1, phase: reconnecting(0) };
        assert_eq!(
            link_slot(&mut slot, LinkEvent::Retrying { attempt: 2, max: 3 }),
            Some(reconnecting(2))
        );
    }

    #[test]
    fn restored_with_renewed_goes_active_with_new_code() {
        let mut slot = Slot { gen: 1, phase: reconnecting(2) };
        let restored = LinkEvent::Restored {
            code: "ZZ99YY".into(),
            url: "https://share.example/t/ZZ99YY".into(),
            renewed: true,
        };
        assert_eq!(
            link_slot(&mut slot, restored),
            Some(Phase::Active {
                code: "ZZ99YY".into(),
                url: "https://share.example/t/ZZ99YY".into(),
                renewed: true,
            })
        );
    }

    #[test]
    fn lost_keeps_code_and_url() {
        let mut slot = Slot { gen: 1, phase: reconnecting(3) };
        assert_eq!(
            link_slot(&mut slot, LinkEvent::Lost),
            Some(Phase::Lost {
                code: "AB12CD".into(),
                url: URL.into(),
            })
        );
    }

    #[test]
    fn link_changed_from_off_emits_nothing() {
        let mut slot = Slot { gen: 1, phase: Phase::Off };
        assert_eq!(link_slot(&mut slot, LinkEvent::Dropped), None);
        assert_eq!(slot.phase, Phase::Off);
    }

    #[test]
    fn password_locked_from_active_goes_error_password_required() {
        let mut slot = Slot { gen: 1, phase: active() };
        let (emit, relaunch) = password_slot(&mut slot, true, Some(URL.into()));
        assert_eq!(emit, Some(Phase::Error(PASSWORD_REQUIRED)));
        // Emissione da fase aperta = chiusura del client remoto (close in password_changed_with).
        assert!(emit.is_some(), "da fase aperta va chiuso il client");
        assert_eq!(relaunch, None);
        assert_eq!(slot.phase, Phase::Error(PASSWORD_REQUIRED));
    }

    #[test]
    fn password_free_from_password_required_restarts_with_saved_relay() {
        let mut slot = Slot { gen: 1, phase: Phase::Error(PASSWORD_REQUIRED) };
        assert_eq!(
            password_slot(&mut slot, false, Some(URL.into())),
            (None, Some(URL.into()))
        );
    }

    #[test]
    fn password_free_from_other_error_does_not_restart() {
        let mut slot = Slot { gen: 1, phase: Phase::Error("connection") };
        assert_eq!(password_slot(&mut slot, false, Some(URL.into())), (None, None));
        assert_eq!(slot.phase, Phase::Error("connection"));
    }

    #[test]
    fn password_changed_restart_is_injected() {
        // Unico test che tocca lo stato globale del link. Il riavvio è iniettato: nessuna rete.
        *lock_slot() = Slot { gen: 1, phase: Phase::Error(PASSWORD_REQUIRED) };
        *SAVED_RELAY.lock().unwrap() = Some(URL.into());
        let restarted = RefCell::new(Vec::new());
        let closed = Cell::new(false);
        password_changed_with(
            false,
            |u| restarted.borrow_mut().push(u.to_string()),
            || closed.set(true),
        );
        assert_eq!(restarted.into_inner(), vec![URL.to_string()]);
        assert!(!closed.get());
    }
}
