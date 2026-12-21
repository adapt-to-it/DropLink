// Testo di un codice d'errore del core, tradotto con T(). Tabella codice→frase presa da
// core/src/error_code.rs (fonte unica per le app). Codice sconosciuto → frase di `error`.
(function () {
  'use strict';

  const PHRASES = {
    cancelled_by_sender: 'Il mittente ha annullato il trasferimento.',
    cancelled_by_receiver: 'Il destinatario ha annullato il trasferimento.',
    cancelled_by_user: 'Hai annullato il trasferimento.',
    connection_lost: 'Connessione persa con l\'altro dispositivo.',
    disk_full: 'Spazio su disco esaurito.',
    write_failed: 'Impossibile salvare il file.',
    file_unavailable: 'Il file non è più disponibile.',
    peer_unreachable: 'L\'altro dispositivo non è raggiungibile.',
    incomplete: 'Il file è arrivato incompleto.',
    no_files: 'Nessun file da condividere.',
    password_required: 'Password obbligatoria: imposta una password per condividere o ricevere in rete locale.',
    closed_by_local_transfer: 'Link remoto chiuso dopo il trasferimento locale.',
    relay_unreachable: 'Server non raggiungibile. Se usi un ad blocker o una VPN, prova a disattivarli.',
    network: 'Errore di rete. Controlla la connessione.',
    network_error: 'Errore di rete. Controlla la connessione.',
    too_many_files: 'Troppi file per un link: massimo 500.',
    relay_busy: 'Il server è al completo. Riprova tra poco.',
    rate_limited: 'Troppe richieste. Riprova tra poco.',
    sender_mismatch: 'Il link non corrisponde al mittente. Chiedi un link nuovo.',
    unsupported_version: 'Questa versione non è più supportata. Aggiorna DropLink.',
    password_not_applied: 'Password non applicata: link chiuso per sicurezza.',
    connection: 'Errore di connessione. Riprova.',
    invalid_code: 'Codice non valido.',
    not_found: 'Codice non trovato.',
    gone: 'Il link non è più attivo.',
    wrong_password: 'Password errata.',
    relay_unconfigured: 'Server non configurato.',
    invalid_response: 'Risposta non valida dal server.',
    busy: 'Il dispositivo è occupato. Riprova tra poco.',
    unreachable: 'Dispositivo non raggiungibile.',
    not_connected: 'Il destinatario ha accettato ma non è riuscito a collegarsi.',
    not_running: 'DropLink non è avviato.',
    rejected: 'Il destinatario ha rifiutato il trasferimento.',
    request_expired: 'La richiesta è scaduta.',
    file_not_found: 'File non trovato.',
    invalid_setting: 'Impostazione non valida.',
    port_in_use: 'Porta già in uso da un\'altra app.',
    compression_failed: 'Impossibile preparare l\'archivio.',
    receiving_disabled: 'La ricezione è disattivata su questo dispositivo.',
    too_large: 'File troppo grande.',
    error: 'Si è verificato un errore. Riprova.',
  };

  window.DL = window.DL || {};
  DL.errorText = (code) => T(Object.prototype.hasOwnProperty.call(PHRASES, code) ? PHRASES[code] : PHRASES.error);
})();
