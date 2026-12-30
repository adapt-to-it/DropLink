#ifndef DROPLINK_CORE_H
#define DROPLINK_CORE_H

#include <stdint.h>
#include <stdbool.h>

// ─── Lifecycle ──────────────────────────────────────────────────────
int droplink_start(uint16_t port);
void droplink_stop(void);
char* droplink_version(void);
char* droplink_status(void);

// ─── File Sharing ───────────────────────────────────────────────────
char* droplink_share_file(const char* path);
char* droplink_share_files(const char* paths_json, const char* archive_name);
void droplink_stop_all_sharing(void);
char* droplink_list_shared(void);

// ─── Compression ────────────────────────────────────────────────────
char* droplink_compression_status(void);
void droplink_cancel_compression(void);

// ─── File Receiving ─────────────────────────────────────────────────
int droplink_enable_receiving(const char* save_path);
int droplink_disable_receiving(void);
char* droplink_receiving_status(void);
char* droplink_receiving_status_poll(void);

// ─── Discovery (Swift-driven on iOS) ────────────────────────────────
int droplink_set_local_ip(const char* ip);
int droplink_set_instance_id(const char* instance_id);

// ─── Transfer Request ───────────────────────────────────────────────
char* droplink_get_pending_requests(void);
int droplink_accept_transfer(const char* request_id, const char* save_dir);
int droplink_reject_transfer(const char* request_id);
void droplink_peer_send_start(const char* peer_ip, uint16_t peer_port, const char* files_json,
                              const char* sender_name, const char* peer_name);
void droplink_peer_send_cancel(void);

/// Pull-download a file from a peer. Returns 0 if spawned, -1 on error.
int droplink_pull_download_from_peer(const char* sender_ip, uint16_t sender_port,
                                     const char* file_id, const char* file_name,
                                     uint64_t file_size, const char* save_path,
                                     const char* peer_name);

// ─── Remote P2P ─────────────────────────────────────────────────────
void droplink_remote_share_start(const char* relay_url);
/// Ricezione da codice o link: esito con l'evento remote_receive_state.
void droplink_remote_receive_start(const char* relay_url, const char* code_or_url, const char* save_path);
void droplink_remote_receive_password(const char* password);
void droplink_remote_receive_retry(void);
void droplink_remote_receive_cancel(void);
int droplink_stop_remote(void);
char* droplink_remote_status(void);
char* droplink_last_remote_transport(void);


// ─── Remote Reconnect (WS control channel lifecycle) ────────────────
/// Richiede un tentativo manuale di reconnect (valido solo se state=lost).
/// 0 = avviato, -1 = non in Lost, -2 = no remote client.
int32_t droplink_remote_reconnect(void);

// ─── Web Bundle Update ──────────────────────────────────────────────
/// One-shot check+apply del web bundle (hot-update UI link LAN, WIN-04).
/// `install_dir` = base dir che contiene web-override/ (null/vuota → default core).
/// BLOCCANTE fino a ~35s di timeout rete: chiamare da queue background.
/// Ritorna JSON {"ok":true,"updated":bool,"version_from":...,"version_to":...}
/// oppure {"ok":false,"code":"...","message":"..."}.
/// Il chiamante DEVE liberare la stringa con droplink_free_string().
char* droplink_web_update_check_and_apply(const char* install_dir);

// ─── Config ─────────────────────────────────────────────────────────
int droplink_update_config(const char* config_json);
char* droplink_get_config(void);
char* droplink_network_info(void);

// ─── AP Isolation ───────────────────────────────────────────────────
char* droplink_check_ap_isolation(void);

/// Notifica il core di un cambiamento di rete rilevato da NWPathMonitor.
/// `json` è un oggetto JSON con chiavi: source, status, local_ip,
/// interface_name, connection_type, interface_types.
/// Il chiamante deve liberare la stringa risultante con droplink_free_string().
char* droplink_on_network_hint(const char* json);

/// Restituisce l'ultimo NetworkSnapshot calcolato dal core come JSON.
/// Il chiamante deve liberare la stringa con droplink_free_string().
char* droplink_get_last_snapshot(void);

// ─── Password ───────────────────────────────────────────────────────
void droplink_set_share_password(const char* password);
void droplink_set_require_password(int required);

// ─── Transfers ──────────────────────────────────────────────────────
char* droplink_get_transfers(void);
void droplink_cancel_transfer(const char* transfer_id);
void droplink_cancel_all_transfers(void);
void droplink_clear_transfers(void);
void droplink_pause_lan_downloads(void);
void droplink_resume_lan_downloads(void);

// ─── Display Name ────────────────────────────────────────────────────
void droplink_set_display_name(const char* name);

// ─── Peer Availability ───────────────────────────────────────────────
/// Imposta se il dispositivo accetta nuove connessioni dai peer.
/// accepting=0 → /health risponde 503, peer sparisce dalle liste altrui.
/// accepting=1 → comportamento normale (default).
void droplink_set_accepting_peers(int accepting);

/// Abilita (1) o disabilita (0) la modalità ZIP-only per la web UI.
/// Quando abilitata, la pagina di download mostra solo il bottone ZIP.
void droplink_set_zip_only_web(int enabled);

// ─── Event Bus ───────────────────────────────────────────────────────

/// Registra un callback per ricevere eventi push dal core.
/// Il callback riceve un puntatore a stringa JSON UTF-8 null-terminated.
/// Il puntatore e valido solo per la durata della chiamata.
void droplink_register_event_callback(void (*callback)(const char*));

/// Deregistra il callback eventi.
void droplink_unregister_event_callback(void);

/// Forza il replay dello snapshot dello stato corrente verso il callback
/// attualmente registrato. Re-emette peer_added per ogni peer noto.
/// Usato dalla UI che si collega al bus eventi dopo che il callback era
/// gia stato registrato (es. dopo lo splash screen).
void droplink_replay_event_snapshot(void);

/// Notifica il PeerManager che mDNS/NWBrowser ha scoperto un nuovo peer.
void droplink_on_peer_discovered(const char* id, const char* ip, uint16_t port,
                                  const char* display_name, const char* os,
                                  const char* version, const char* instance_id,
                                  const char* cert_fp);

/// Variante che propaga anche lo status dichiarato al discovery (NWBrowser TXT).
/// Se `status` e NULL si comporta come droplink_on_peer_discovered.
void droplink_on_peer_discovered_with_status(const char* id, const char* ip, uint16_t port,
                                             const char* display_name, const char* os,
                                             const char* version, const char* instance_id,
                                             const char* cert_fp, const char* status);

/// Restituisce il fingerprint del certificato QUIC locale (SHA-256 hex).
/// Il chiamante deve liberare la stringa con droplink_free_string().
/// Ritorna NULL se il QUIC transport non è inizializzato.
char* droplink_get_quic_fingerprint(void);

/// Restituisce i peer confermati dal PeerManager come JSON array.
/// Usato per il replay iniziale quando la UI si collega dopo il primo discovery.
/// Il chiamante deve liberare la stringa con droplink_free_string().
char* droplink_get_confirmed_peers(void);

/// Avvia solo l'heartbeat del PeerManager (senza browse loop mDNS).
/// Da usare quando il discovery è gestito nativamente (iOS NWBrowser).
/// Chiamate successive cancellano il loop precedente.
void droplink_start_peer_heartbeat(const char* own_instance_id);

/// Cancella il loop di heartbeat del PeerManager. Idempotente.
void droplink_cancel_heartbeat(void);

/// Pausa il loop di heartbeat (usato da iOS quando l'app entra in background).
/// I tick futuri vengono saltati finche non viene chiamato droplink_resume_heartbeat.
void droplink_pause_heartbeat(void);

/// Riprende il loop di heartbeat dopo droplink_pause_heartbeat.
void droplink_resume_heartbeat(void);

// ─── Appunti condivisi ──────────────────────────────────────────────
/// Esegue il comando JSON e ritorna lo stato. Comandi: `clipboard::command` in core/src/clipboard.rs.
/// Il chiamante deve liberare la stringa con droplink_free_string().
char* droplink_clipboard(const char* json);

// ─── Utility ────────────────────────────────────────────────────────
void droplink_free_string(char* ptr);

#endif /* DROPLINK_CORE_H */
