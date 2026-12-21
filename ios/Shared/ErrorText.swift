import Foundation

/// Testo utente dei codici d'errore del core (campi `reason`, `error`, `code`).
/// Fonte unica: la tabella in core/src/error_code.rs. Un codice sconosciuto mostra la frase di `error`.
func errorText(_ code: String?) -> String {
    switch code {
    // Trasferimenti
    case "cancelled_by_sender": return String(localized: "Il mittente ha annullato il trasferimento.")
    case "cancelled_by_receiver": return String(localized: "Il destinatario ha annullato il trasferimento.")
    case "cancelled_by_user": return String(localized: "Hai annullato il trasferimento.")
    case "connection_lost": return String(localized: "Connessione persa con l'altro dispositivo.")
    case "disk_full": return String(localized: "Spazio su disco esaurito.")
    case "write_failed": return String(localized: "Impossibile salvare il file.")
    case "file_unavailable": return String(localized: "Il file non è più disponibile.")
    case "peer_unreachable": return String(localized: "L'altro dispositivo non è raggiungibile.")
    case "incomplete": return String(localized: "Il file è arrivato incompleto.")

    // Link remoto e condivisione
    case "no_files": return String(localized: "Nessun file da condividere.")
    case "password_required": return String(localized: "Password obbligatoria: imposta una password per condividere o ricevere in rete locale.")
    case "closed_by_local_transfer": return String(localized: "Link remoto chiuso dopo il trasferimento locale.")
    case "relay_unreachable": return String(localized: "Server non raggiungibile. Se usi un ad blocker o una VPN, prova a disattivarli.")
    case "network", "network_error": return String(localized: "Errore di rete. Controlla la connessione.")
    case "too_many_files": return String(localized: "Troppi file per un link: massimo 500.")
    case "relay_busy": return String(localized: "Il server è al completo. Riprova tra poco.")
    case "rate_limited": return String(localized: "Troppe richieste. Riprova tra poco.")
    case "sender_mismatch": return String(localized: "Il link non corrisponde al mittente. Chiedi un link nuovo.")
    case "unsupported_version": return String(localized: "Questa versione non è più supportata. Aggiorna DropLink.")
    case "password_not_applied": return String(localized: "Password non applicata: link chiuso per sicurezza.")
    case "connection": return String(localized: "Errore di connessione. Riprova.")

    // Ricezione da codice o link
    case "invalid_code": return String(localized: "Codice non valido.")
    case "not_found": return String(localized: "Codice non trovato.")
    case "gone": return String(localized: "Il link non è più attivo.")
    case "wrong_password": return String(localized: "Password errata.")
    case "relay_unconfigured": return String(localized: "Server non configurato.")
    case "invalid_response": return String(localized: "Risposta non valida dal server.")

    // Dispositivi vicini
    case "busy": return String(localized: "Il dispositivo è occupato. Riprova tra poco.")
    case "unreachable": return String(localized: "Dispositivo non raggiungibile.")
    case "not_connected": return String(localized: "Il destinatario ha accettato ma non è riuscito a collegarsi.")

    // Comandi
    case "not_running": return String(localized: "DropLink non è avviato.")
    case "rejected": return String(localized: "Il destinatario ha rifiutato il trasferimento.")
    case "request_expired": return String(localized: "La richiesta è scaduta.")
    case "file_not_found": return String(localized: "File non trovato.")
    case "invalid_setting": return String(localized: "Impostazione non valida.")
    case "compression_failed": return String(localized: "Impossibile preparare l'archivio.")
    case "receiving_disabled": return String(localized: "La ricezione è disattivata su questo dispositivo.")
    case "too_large": return String(localized: "File troppo grande.")

    default: return String(localized: "Si è verificato un errore. Riprova.")
    }
}
