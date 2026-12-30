// CoreManager.swift
// Wrapper diretto al core Rust per iOS (no XPC).
// Chiama le funzioni droplink_* direttamente via C FFI.

import Foundation
import UIKit

/// Notification postata quando il core Rust emette un evento via event bus.
/// userInfo contiene "json": String con il payload JSON dell'evento.
extension Notification.Name {
    static let dropLinkEvent = Notification.Name("DropLinkCoreEvent")
}

/// Callback C chiamata dal core Rust su thread arbitrario.
/// Copia la stringa JSON e la posta su NotificationCenter (main thread).
private func onDropLinkEventCallback(_ jsonCStr: UnsafePointer<CChar>?) {
    guard let cStr = jsonCStr else { return }
    let json = String(cString: cStr) // copia — il puntatore e valido solo ora
    DispatchQueue.main.async {
        NotificationCenter.default.post(
            name: .dropLinkEvent,
            object: nil,
            userInfo: ["json": json]
        )
    }
}

/// Singleton che gestisce il ciclo di vita del core Rust su iOS.
/// Equivalente a DropLinkXPCDelegate su macOS, ma senza XPC.
final class CoreManager {
    static let shared = CoreManager()

    /// Queue seriale per operazioni mutanti (start, stop, share, configure).
    /// Le operazioni lente (es. RemoteClient::new ~10s) occupano solo questa queue.
    private let queue = DispatchQueue(
        label: "it.mabba.DropLink.iOS.core",
        qos: .userInitiated
    )

    /// Queue concorrente per polling read-only (getTransfers, getReceivingStatus,
    /// getRemoteStatus, getNetworkInfo). Non è bloccata dalle operazioni lente
    /// sulla queue seriale.
    private let pollQueue = DispatchQueue(
        label: "it.mabba.DropLink.iOS.core.poll",
        qos: .userInitiated,
        attributes: .concurrent
    )

    private var isStarted = false
    private var idleTimerDisabled = false

    private init() {}

    // MARK: - Lifecycle

    func startCore(port: UInt16 = 8080, completion: @escaping (Bool) -> Void) {
        queue.async {
            self.injectWebUIPath()
            let result = droplink_start(port)
            let ok = result == 0
            if ok {
                self.isStarted = true
                // Setta il display name nel core (iOS default: UIDevice.current.name)
                let displayName = AppSettings.shared.displayName
                displayName.withCString { droplink_set_display_name($0) }
                // Registra callback event bus per ricevere push dal core Rust
                droplink_register_event_callback(onDropLinkEventCallback)
            }
            DispatchQueue.main.async { completion(ok) }
        }
    }

    /// Inietta `web_ui_path` nella config del core così che il server HTTP serva
    /// la UI del link LAN dal bundle iOS. Necessario dopo la rimozione degli
    /// asset embedded dal core Rust: senza questa chiamata, `/` ritorna 503.
    /// Fa merge con la config corrente — `droplink_update_config` richiede
    /// la config completa, non una patch parziale.
    private func injectWebUIPath() {
        guard let bundleWeb = Bundle.main.resourceURL?.appendingPathComponent("web").path,
              FileManager.default.fileExists(atPath: bundleWeb) else {
            return
        }
        guard let currentPtr = droplink_get_config() else { return }
        let currentJson = String(cString: currentPtr)
        droplink_free_string(currentPtr)

        guard let data = currentJson.data(using: .utf8),
              var dict = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return
        }
        if let existing = dict["web_ui_path"], !(existing is NSNull) { return }
        dict["web_ui_path"] = bundleWeb
        guard let newData = try? JSONSerialization.data(withJSONObject: dict),
              let newJson = String(data: newData, encoding: .utf8) else {
            return
        }
        _ = newJson.withCString { droplink_update_config($0) }
    }

    func stopCore(completion: @escaping () -> Void) {
        queue.async {
            droplink_unregister_event_callback()
            droplink_stop()
            self.isStarted = false
            DispatchQueue.main.async { completion() }
        }
    }

    // MARK: - File Sharing

    func shareFile(filePath: String, completion: @escaping (String) -> Void) {
        queue.async {
            let json = filePath.withCString { droplink_share_file($0) }
            let result = String(cString: json!)
            droplink_free_string(json)
            DispatchQueue.main.async { completion(result) }
        }
    }

    func shareFiles(
        filePaths: [String],
        archiveName: String,
        completion: @escaping (String) -> Void
    ) {
        queue.async {
            guard let pathsData = try? JSONSerialization.data(withJSONObject: filePaths),
                  let pathsJson = String(data: pathsData, encoding: .utf8) else {
                DispatchQueue.main.async { completion(#"{"error":"invalid paths"}"#) }
                return
            }
            let json = pathsJson.withCString { pathsCStr in
                archiveName.withCString { nameCStr in
                    droplink_share_files(pathsCStr, nameCStr)
                }
            }
            let result = String(cString: json!)
            droplink_free_string(json)
            DispatchQueue.main.async { completion(result) }
        }
    }

    func stopAllSharing(completion: @escaping () -> Void) {
        queue.async {
            droplink_stop_all_sharing()
            DispatchQueue.main.async { completion() }
        }
    }

    func listShared(completion: @escaping (String) -> Void) {
        queue.async {
            let json = droplink_list_shared()
            let result = String(cString: json!)
            droplink_free_string(json)
            DispatchQueue.main.async { completion(result) }
        }
    }


    // MARK: - File Receiving

    func enableReceiving(savePath: String, completion: @escaping (Bool) -> Void) {
        queue.async {
            let result = savePath.withCString { droplink_enable_receiving($0) }
            DispatchQueue.main.async { completion(result == 0) }
        }
    }

    func disableReceiving(completion: @escaping () -> Void) {
        queue.async {
            droplink_disable_receiving()
            DispatchQueue.main.async { completion() }
        }
    }

    func getReceivingStatus(completion: @escaping (String) -> Void) {
        pollQueue.async {
            let json = droplink_receiving_status()
            let result = String(cString: json!)
            droplink_free_string(json)
            DispatchQueue.main.async { completion(result) }
        }
    }

    // MARK: - Compression

    func cancelCompression() {
        queue.async { droplink_cancel_compression() }
    }

    // MARK: - Remote P2P

    /// Esito via evento remote_share_state, nessuna reply.
    func remoteShareStart() {
        queue.async {
            droplink_remote_share_start("") // vuoto: relay predefinito del core
        }
    }

    func setLocalIp(_ ip: String) {
        queue.async {
            _ = ip.withCString { droplink_set_local_ip($0) }
        }
    }

    func getNetworkInfo(completion: @escaping (String) -> Void) {
        pollQueue.async {
            let json = droplink_network_info()
            let result = String(cString: json!)
            droplink_free_string(json)
            DispatchQueue.main.async { completion(result) }
        }
    }

    func stopRemote(completion: @escaping () -> Void) {
        queue.async {
            droplink_stop_remote()
            DispatchQueue.main.async { completion() }
        }
    }

    func getRemoteStatus(completion: @escaping (String) -> Void) {
        pollQueue.async {
            let json = droplink_remote_status()
            let result = String(cString: json!)
            droplink_free_string(json)
            DispatchQueue.main.async { completion(result) }
        }
    }

    /// Avvia la ricezione remota; `input` è il testo grezzo (codice o link), lo legge il core.
    /// Esito via evento remote_receive_state.
    func remoteReceiveStart(input: String, savePath: String) {
        queue.async {
            droplink_remote_receive_start("", input, savePath)
        }
    }

    /// Invia la password per la share protetta; esito via evento remote_receive_state.
    func remoteReceivePassword(password: String) {
        queue.async {
            password.withCString { droplink_remote_receive_password($0) }
        }
    }

    /// Riprova i file falliti; esito via evento remote_receive_state.
    func remoteReceiveRetry() {
        queue.async {
            droplink_remote_receive_retry()
        }
    }

    /// Annulla la ricezione remota in corso; esito via evento remote_receive_state.
    func remoteReceiveCancel() {
        queue.async {
            droplink_remote_receive_cancel()
        }
    }

    func getLastRemoteTransport(completion: @escaping (String) -> Void) {
        queue.async {
            let json = droplink_last_remote_transport()
            let result = String(cString: json!)
            droplink_free_string(json)
            DispatchQueue.main.async { completion(result) }
        }
    }

    // MARK: - Remote Reconnect (WS control channel lifecycle)

    /// Stato UI del canale di controllo remoto. Allineato alle fasi
    /// reconnecting / lost / active di `remote_share_state` emesso dal core.
    enum RemoteConnectionUIState: Equatable {
        case active
        case reconnecting(attempt: Int, max: Int)
        case lost
    }

    /// Richiede al core un tentativo manuale di reconnect.
    /// Valido solo quando lo stato lato core e `Lost`; restituisce -1 negli
    /// altri casi. La chiamata e sincrona (scheduling del retry task e non
    /// bloccante lato Rust), quindi la invochiamo dal main senza hop.
    @discardableResult
    func remoteReconnect() -> Int32 {
        return droplink_remote_reconnect()
    }

    // MARK: - Transfer Accept / Reject

    /// Accetta una transfer request: il core scarica in `saveDir` i file con file_id.
    /// Completion con `false` se la richiesta è scaduta o già decisa (nessun download).
    func acceptTransfer(
        requestId: String,
        saveDir: String,
        completion: @escaping (Bool) -> Void
    ) {
        queue.async {
            let result = requestId.withCString { ridCStr in
                saveDir.withCString { dirCStr in
                    droplink_accept_transfer(ridCStr, dirCStr)
                }
            }
            DispatchQueue.main.async { completion(result == 0) }
        }
    }

    /// Rifiuta una transfer request off-main.
    func rejectTransfer(requestId: String) {
        queue.async {
            _ = requestId.withCString { droplink_reject_transfer($0) }
        }
    }

    // MARK: - Transfer Send (prepare + request)

    /// Preview di un file da inviare. `url` è la sorgente da `droplink_share_file`,
    /// `dict` è il JSON preview che accompagnerà la transfer request.
    struct TransferSendPreview {
        let url: URL
        var dict: [String: Any]
    }

    /// Prepara i file (`droplink_share_file` per ognuno per ottenere `file_id`)
    /// e avvia l'invio al peer con `peer_send_start`. Tutto off-main sulla queue seriale.
    /// `onStage` riceve (indice 1-based, totale) dopo ogni registrazione.
    /// `completion` ritorna `Result<Void, Error>`: l'esito dell'invio arriva con l'evento `peer_send_state`.
    func prepareAndSendTransferRequest(
        previews: [TransferSendPreview],
        peerIp: String,
        peerPort: UInt16,
        senderName: String,
        peerName: String,
        onStage: @escaping (Int, Int) -> Void,
        completion: @escaping (Result<Void, Error>) -> Void
    ) {
        queue.async {
            let total = previews.count
            var enriched: [[String: Any]] = []

            for (i, preview) in previews.enumerated() {
                var dict = preview.dict
                let path = preview.url.path
                let sharePtr = path.withCString { droplink_share_file($0) }
                if let ptr = sharePtr {
                    let json = String(cString: ptr)
                    droplink_free_string(ptr)
                    if let data = json.data(using: .utf8),
                       let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                       let fileId = obj["file_id"] as? String {
                        dict["file_id"] = fileId
                    }
                }
                enriched.append(dict)
                let idx = i + 1
                DispatchQueue.main.async { onStage(idx, total) }
            }

            guard let jsonData = try? JSONSerialization.data(withJSONObject: enriched),
                  let jsonStr = String(data: jsonData, encoding: .utf8) else {
                let err = NSError(domain: "DropLink.CoreManager", code: -1,
                                  userInfo: [NSLocalizedDescriptionKey: "Invalid previews JSON"])
                DispatchQueue.main.async { completion(.failure(err)) }
                return
            }

            peerIp.withCString { ipCStr in
                jsonStr.withCString { filesCStr in
                    senderName.withCString { nameCStr in
                        peerName.withCString { peerCStr in
                            droplink_peer_send_start(ipCStr, peerPort, filesCStr, nameCStr, peerCStr)
                        }
                    }
                }
            }

            DispatchQueue.main.async { completion(.success(())) }
        }
    }

    // MARK: - Transfers

    func getTransfers(completion: @escaping (String) -> Void) {
        pollQueue.async {
            let json = droplink_get_transfers()
            let result = String(cString: json!)
            droplink_free_string(json)
            DispatchQueue.main.async { completion(result) }
        }
    }

    // Le seguenti operazioni di controllo (cancel/pause/resume/clear) NON devono
    // passare dalla queue seriale: settano solo flag atomici/registry lato core
    // e devono poter interrompere un download in corso. Il core è
    // thread-safe (Mutex sul registry) → invocazione diretta su una concurrent
    // queue dedicata.
    private static let controlQueue = DispatchQueue(
        label: "it.mabba.DropLink.iOS.core.control",
        qos: .userInitiated,
        attributes: .concurrent
    )

    func cancelTransfer(id: String) {
        Self.controlQueue.async { id.withCString { droplink_cancel_transfer($0) } }
    }

    func cancelAllTransfers() {
        Self.controlQueue.async { droplink_cancel_all_transfers() }
    }

    func peerSendCancel() {
        Self.controlQueue.async { droplink_peer_send_cancel() }
    }

    func clearTransfers() {
        Self.controlQueue.async { droplink_clear_transfers() }
    }

    func pauseLanDownloads() {
        Self.controlQueue.async { droplink_pause_lan_downloads() }
    }

    func resumeLanDownloads() {
        Self.controlQueue.async { droplink_resume_lan_downloads() }
    }

    // MARK: - Password

    func setSharePassword(_ password: String) {
        queue.async { password.withCString { droplink_set_share_password($0) } }
    }

    /// Imposta nel core la regola "Password obbligatoria" (blocca share e ricezione LAN senza password).
    func setRequirePassword(_ required: Bool) {
        queue.async { droplink_set_require_password(required ? 1 : 0) }
    }

    // MARK: - Display Name

    /// Aggiorna il display name nel core off-main. La persistenza locale
    /// (`AppSettings.displayName`) va aggiornata separatamente dalla UI prima
    /// della chiamata — qui propaghiamo solo al core Rust.
    func setDisplayName(_ name: String, completion: (() -> Void)? = nil) {
        queue.async {
            name.withCString { droplink_set_display_name($0) }
            if let completion { DispatchQueue.main.async(execute: completion) }
        }
    }

    // MARK: - Idle Timer (evita sospensione durante trasferimenti attivi)

    func disableIdleTimer() {
        DispatchQueue.main.async {
            UIApplication.shared.isIdleTimerDisabled = true
            self.idleTimerDisabled = true
        }
    }

    func enableIdleTimer() {
        DispatchQueue.main.async {
            UIApplication.shared.isIdleTimerDisabled = false
            self.idleTimerDisabled = false
        }
    }

    /// Riemette `PeerAdded` per ogni peer attivo nel `PeerManager`. Usato
    /// dopo `refresh()` per ripopolare la UI con i peer noti senza dover
    /// aspettare un nuovo round mDNS.
    func replayEventSnapshot() {
        droplink_replay_event_snapshot()
    }

    // MARK: - Appunti condivisi

    /// Esegue un comando di `clipboard::command` (core/src/clipboard.rs) e ritorna lo stato sul main thread.
    func clipboard(_ request: [String: Any], completion: (([String: Any]) -> Void)? = nil) {
        queue.async {
            guard let data = try? JSONSerialization.data(withJSONObject: request),
                  let ptr = droplink_clipboard(String(decoding: data, as: UTF8.self)) else { return }
            let state = String(cString: ptr)
            droplink_free_string(ptr)
            guard let completion,
                  let dict = try? JSONSerialization.jsonObject(with: Data(state.utf8)) as? [String: Any] else { return }
            DispatchQueue.main.async { completion(dict) }
        }
    }

    // MARK: - Peer Availability

    /// Controlla se questo device accetta nuove connessioni dai peer.
    /// Quando accepting=false, /health risponde 503 e il peer sparisce
    /// dalle liste degli altri device entro ~30 secondi.
    func setAcceptingPeers(_ accepting: Bool) {
        queue.async { droplink_set_accepting_peers(accepting ? 1 : 0) }
    }

    // MARK: - ZIP-only web UI

    /// Abilita la modalità ZIP-only per la web UI: nasconde i link per
    /// i singoli file e mostra solo il bottone "Scarica ZIP".
    func setZipOnlyWeb(_ enabled: Bool) {
        queue.async { droplink_set_zip_only_web(enabled ? 1 : 0) }
    }

    // MARK: - Network Hint

    /// Invia al core un aggiornamento di rete rilevato da NWPathMonitor.
    /// `json` contiene source, status, local_ip, interface_name,
    /// connection_type, interface_types.
    func notifyNetworkHint(_ json: String) {
        let cstr = json.cString(using: .utf8)
        let result = droplink_on_network_hint(cstr)
        if let r = result { droplink_free_string(r) }
    }

    // MARK: - PeerManager Heartbeat (BUG-12)

    /// Mette in pausa il loop di heartbeat del PeerManager.
    /// Da chiamare quando l'app entra in background: evita ping QUIC mentre
    /// il socket UDP è sospeso e impedisce rimozioni spurie dei peer.
    /// Chiamato inline (non sulla queue) per minimizzare la latenza durante
    /// `willResignActive` — iOS concede ~5s prima di sospendere il processo.
    func pauseHeartbeat() {
        droplink_pause_heartbeat()
    }

    /// Riprende il loop di heartbeat dopo `pauseHeartbeat()`.
    /// Idempotente: sicuro da chiamare più volte.
    func resumeHeartbeat() {
        droplink_resume_heartbeat()
    }

}
