package app.droplink.corebridge

import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import org.json.JSONObject

/**
 * Wrapper Kotlin del core Rust DropLink, implementato da JniCoreBridge
 * (chiamate FFI reali via libdroplink_core.so).
 */
interface CoreBridge {

    /** Versione del core Rust (es: "0.5.2"). */
    val version: String

    /** Eventi push dal core (peer add/remove, transfer progress, ecc.). */
    val events: SharedFlow<CoreEvent>

    /**
     * Stato corrente di "password obbligatoria e vuota" (ultimo
     * [CoreEvent.SharePasswordState.locked]). Resta valido anche se l'evento
     * è passato prima che un ViewModel si sottoscrivesse.
     */
    val passwordLocked: StateFlow<Boolean>

    /**
     * Inizializza il core con i path Android-specific.
     * @param tempDir dir scrivibile per i file temporanei (zip di compressione):
     *  su Android `std::env::temp_dir()` (`/tmp`) è negato dalla sandbox.
     */
    suspend fun initialize(filesDir: String, downloadDir: String, tempDir: String)

    /** Avvia HTTP server + QUIC transport sulla porta indicata. */
    suspend fun start(port: Int = 8080): Result<Unit>

    /** Ferma server + transport + discovery. */
    suspend fun stop()

    /** Annuncia il device sulla LAN (mDNS gestito lato Kotlin/NsdManager). */
    suspend fun startDiscovery(displayName: String)

    suspend fun stopDiscovery()

    /** Notifica al core di un peer scoperto da NsdManager. */
    suspend fun onPeerDiscovered(peer: PeerInfo)

    /** Comunica al core l'IPv4 LAN locale (usato da `droplink_set_local_ip`). */
    suspend fun setLocalIp(ip: String)

    /**
     * Inoltra un network hint al core (`droplink_on_network_hint`).
     * `json` è la serializzazione di `NetworkHint` (local_ip, ssid, bssid, ecc).
     */
    suspend fun onNetworkHint(json: String)

    /**
     * Imposta la password globale di sharing (`droplink_set_share_password`).
     * Stringa vuota = disattiva la richiesta di password.
     */
    suspend fun setSharePassword(password: String)

    /**
     * Imposta "Password obbligatoria" nel core (`droplink_set_require_password`).
     * Con `required` e password vuota la condivisione resta chiusa; l'esito
     * arriva via [CoreEvent.SharePasswordState].
     */
    suspend fun setRequirePassword(required: Boolean)

    /**
     * Avvia l'invio di una richiesta di trasferimento ad un peer LAN
     * (`droplink_peer_send_start`). L'esito arriva via evento
     * [CoreEvent.PeerSendState].
     *
     * @param filesJson JSON array di `FilePreview` (`{name, size, mime, file_id?}`)
     */
    suspend fun peerSendStart(
        peerIp: String,
        peerPort: Int,
        filesJson: String,
        senderName: String,
        peerName: String,
    )

    /** Annulla l'invio verso il peer in corso (`droplink_peer_send_cancel`). */
    suspend fun peerSendCancel()

    /** Ferma il client remoto (`droplink_stop_remote`). */
    suspend fun stopRemote(): Result<Unit>

    /** Stato corrente del client remoto come JSON (`droplink_remote_status`). */
    suspend fun remoteStatus(): String

    /**
     * Avvia la pubblicazione remote (iroh) dei file in share sul relay predefinito
     * (`droplink_remote_share_start`). Il risultato arriva via evento
     * [CoreEvent.RemoteShareState].
     */
    suspend fun remoteShareStart()

    /**
     * Avvia la ricezione remota verso [savePath]. [input] è il testo grezzo (codice o link): lo legge il core.
     * Senza ritorno: esito e progresso arrivano via [CoreEvent.RemoteReceiveState].
     */
    suspend fun remoteReceiveStart(input: String, savePath: String)

    /** Invia la password per lo share protetto. Esito via [CoreEvent.RemoteReceiveState]. */
    suspend fun remoteReceivePassword(password: String)

    /** Ritenta i file falliti della ricezione remota. */
    suspend fun remoteReceiveRetry()

    /** Annulla la ricezione remota in corso. */
    suspend fun remoteReceiveCancel()

    /**
     * Ritorna il SHA-256 fingerprint del certificato QUIC locale
     * (`droplink_get_quic_fingerprint`).
     */
    suspend fun getQuicFingerprint(): String

    /** Condivide un singolo file. Ritorna URL/codice di share. */
    suspend fun shareFile(path: String): Result<ShareResult>

    /**
     * Condivide più file zippandoli in un unico archivio servito dal web
     * (compressione async lato core). Il progresso arriva via eventi
     * `compression_progress` / `compression_completed`. Ritorna lo status
     * iniziale JSON (`{"status":"compressing"}` se accettato).
     */
    suspend fun shareFiles(paths: List<String>, archiveName: String): Result<String>

    /** Stato corrente della compressione (`get_compression_status`). */
    suspend fun compressionStatus(): String

    /** Annulla la compressione in corso (no-op se nessuna). */
    suspend fun cancelCompression()

    /** Rimuove tutti i file dalla lista share corrente. */
    suspend fun stopAllSharing()

    /** Lista JSON dei file attualmente in share (`list_shared`). */
    suspend fun listShared(): String

    /** Abilita ricezione, salvando in [savePath]. */
    suspend fun enableReceiving(savePath: String): Result<Unit>

    /** Disabilita ricezione (mirror di [enableReceiving]). */
    suspend fun disableReceiving(): Result<Unit>

    /** Stato ricezione corrente (`get_receiving_status`). */
    suspend fun receivingStatus(): String

    suspend fun acceptTransfer(requestId: String, saveDir: String): Boolean
    suspend fun rejectTransfer(requestId: String)
    suspend fun cancelTransfer(transferId: String)

    /**
     * Avvia il pull lato receiver di un file annunciato dal sender.
     *
     * Da chiamare per ogni file della `TransferRequest` accettata. Mirror di iOS
     * `coreManager.acceptTransfer(pulls: [...])`.
     */
    suspend fun pullDownloadFromPeer(
        senderIp: String,
        senderPort: Int,
        fileId: String,
        fileName: String,
        fileSize: Long,
        savePath: String,
        peerName: String,
    ): Result<Unit>

    /** Richieste di trasferimento in attesa (`get_pending_requests`). */
    suspend fun pendingRequests(): String

    /** Tutti i transfer attivi/recenti (`get_transfers`). */
    suspend fun transfers(): String

    suspend fun cancelAllTransfers()
    suspend fun clearTransfers()
    suspend fun pauseLanDownloads()
    suspend fun resumeLanDownloads()

    suspend fun setAcceptingPeers(accepting: Boolean)
    suspend fun setZipOnlyWeb(enabled: Boolean)
    suspend fun setInstanceId(id: String)

    /** Server status JSON (`get_status`). */
    suspend fun status(): String

    /** Network info JSON. */
    suspend fun networkInfo(): String

    /** Verifica AP isolation. */
    suspend fun checkApIsolation(): String

    /** Diagnostic remote: transport, manual reconnect. */
    suspend fun lastRemoteTransport(): String
    suspend fun remoteReconnect(): Result<Int>

    /**
     * Re-emette un `peer_added` per ogni peer noto (mirror di
     * `droplink_replay_event_snapshot`). Da chiamare dopo `registerEventCallback`
     * quando si vuole popolare lo stato UI senza aspettare nuovi advert.
     */
    suspend fun replayEventSnapshot()

    /**
     * Appunti condivisi: esegue [request] e ritorna lo stato del core. Comandi e campi sono
     * descritti in `clipboard::command` e `clipboard::state` (core/src/clipboard.rs).
     */
    suspend fun clipboard(request: JSONObject): JSONObject

    /** Configurazione corrente (display name, port, accepting peers, ecc.). */
    suspend fun getConfig(): CoreConfig
    suspend fun updateConfig(config: CoreConfig): Result<Unit>

    /**
     * Cabla `web_ui_path` nella config del core (server HTTP serve la UI da
     * filesystem). Implementazione: getConfig JSON → merge `web_ui_path` →
     * updateConfig. Idempotente, no-op se già allineato.
     */
    suspend fun setWebUiPath(path: String): Result<Unit>

    /**
     * Check+apply one-shot del web bundle remoto (`droplink_web_update_check_and_apply`).
     * Bloccante fino a ~35s lato core: l'implementazione gira su Dispatchers.IO.
     *
     * @param installDir base dir che CONTIENE `web-override/` (filesDir, lo
     *  stesso di `DROPLINK_DATA_DIR`); null → default del core.
     * @return JSON del contratto: `{ok:true, updated, version_from, version_to}` /
     *  `{ok:false, code, message}` con codici stabili
     *  (`network_error|manifest_invalid|signature_invalid|hash_mismatch|bundle_invalid|io_error`).
     */
    suspend fun webUpdateCheckAndApply(installDir: String?): String
}
