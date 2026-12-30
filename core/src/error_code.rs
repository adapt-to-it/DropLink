//! Codici d'errore stabili verso le UI.
//!
//! Il core manda alle app solo questi codici (campi `reason`, `error`, `code`). Il testo
//! tecnico resta nel log. Ogni app traduce il codice con la propria tabella, in tutte
//! le sue lingue. Un codice sconosciuto mostra la frase di `ERROR`.
//!
//! Frase italiana di ciascun codice (fonte unica per le tabelle delle app):
//!
//! | codice | frase |
//! |---|---|
//! | cancelled_by_sender | Il mittente ha annullato il trasferimento. |
//! | cancelled_by_receiver | Il destinatario ha annullato il trasferimento. |
//! | cancelled_by_user | Hai annullato il trasferimento. |
//! | connection_lost | Connessione persa con l'altro dispositivo. |
//! | disk_full | Spazio su disco esaurito. |
//! | write_failed | Impossibile salvare il file. |
//! | file_unavailable | Il file non è più disponibile. |
//! | peer_unreachable | L'altro dispositivo non è raggiungibile. |
//! | incomplete | Il file è arrivato incompleto. |
//! | no_files | Nessun file da condividere. |
//! | password_required | Password obbligatoria: imposta una password per condividere o ricevere in rete locale. |
//! | closed_by_local_transfer | Link remoto chiuso dopo il trasferimento locale. |
//! | relay_unreachable | Server non raggiungibile. Se usi un ad blocker o una VPN, prova a disattivarli. |
//! | network | Errore di rete. Controlla la connessione. |
//! | network_error | Errore di rete. Controlla la connessione. |
//! | too_many_files | Troppi file per un link: massimo 500. |
//! | relay_busy | Il server è al completo. Riprova tra poco. |
//! | rate_limited | Troppe richieste. Riprova tra poco. |
//! | password_not_applied | Password non applicata: link chiuso per sicurezza. |
//! | connection | Errore di connessione. Riprova. |
//! | invalid_code | Codice non valido. |
//! | not_found | Codice non trovato. |
//! | gone | Il link non è più attivo. |
//! | wrong_password | Password errata. |
//! | sender_mismatch | Il link non corrisponde al mittente. |
//! | unsupported_version | Aggiorna DropLink per usare i link remoti. |
//! | invalid_response | Risposta non valida dal server. |
//! | busy | Il dispositivo è occupato. Riprova tra poco. |
//! | unreachable | Dispositivo non raggiungibile. |
//! | not_connected | Il destinatario ha accettato ma non è riuscito a collegarsi. |
//! | not_running | DropLink non è avviato. |
//! | rejected | Il destinatario ha rifiutato il trasferimento. |
//! | request_expired | La richiesta è scaduta. |
//! | file_not_found | File non trovato. |
//! | is_directory | (nessuna: l'app passa all'archivio) |
//! | invalid_setting | Impostazione non valida. |
//! | port_in_use | Porta già in uso da un'altra app. |
//! | compression_failed | Impossibile preparare l'archivio. |
//! | receiving_disabled | La ricezione è disattivata su questo dispositivo. |
//! | too_large | File troppo grande. |
//! | error | Si è verificato un errore. Riprova. |

// Trasferimenti (`reason` di transfer_failed / transfer_session_state).
pub const CANCELLED_BY_SENDER: &str = "cancelled_by_sender";
pub const CANCELLED_BY_RECEIVER: &str = "cancelled_by_receiver";
pub const CANCELLED_BY_USER: &str = "cancelled_by_user";
pub const CONNECTION_LOST: &str = "connection_lost";
pub const DISK_FULL: &str = "disk_full";
pub const WRITE_FAILED: &str = "write_failed";
pub const FILE_UNAVAILABLE: &str = "file_unavailable";
pub const PEER_UNREACHABLE: &str = "peer_unreachable";
pub const INCOMPLETE: &str = "incomplete";
/// Pull-send chiuso dal nuovo pull dello stesso file (ripresa LAN): non è un esito per l'utente.
pub const SUPERSEDED: &str = "superseded";

// Link remoto della condivisione (`error` di remote_share_state).
pub const CONNECTION: &str = "connection";

// Invio a un vicino (`error` di peer_send_state).
/// Il vicino ha accettato ma non ha iniziato a scaricare entro il tempo dei suoi tentativi.
pub const NOT_CONNECTED: &str = "not_connected";

// Comandi (`code` di ApiError verso FFI e Tauri).
pub const NOT_RUNNING: &str = "not_running";
pub const REQUEST_EXPIRED: &str = "request_expired";
pub const FILE_NOT_FOUND: &str = "file_not_found";
pub const IS_DIRECTORY: &str = "is_directory";
pub const INVALID_SETTING: &str = "invalid_setting";
pub const PORT_IN_USE: &str = "port_in_use";
pub const COMPRESSION_FAILED: &str = "compression_failed";

/// Codice generico: nessuna causa più precisa.
pub const ERROR: &str = "error";
