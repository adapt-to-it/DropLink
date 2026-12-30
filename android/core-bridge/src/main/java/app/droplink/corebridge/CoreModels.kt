package app.droplink.corebridge

/** Modelli condivisi tra core-bridge e UI. Mappano 1:1 il JSON emesso dal core Rust. */

data class PeerInfo(
    val id: String,
    val displayName: String,
    val ip: String,
    val port: Int,
    val os: String,           // "iOS", "macOS", "Android", "Windows"
    val version: String,
    val instanceId: String,
    val certFp: String,
    val online: Boolean = true,
)

data class ShareResult(
    val shareId: String,
    val localUrl: String,     // http://192.168.x.x:8080/share/<id>
    val code: String?,        // 9-digit OTP per remote (null se solo LAN)
    val passwordSet: Boolean,
)

data class CoreConfig(
    val displayName: String,
    val port: Int = 8080,
    val acceptingPeers: Boolean = true,
    val requirePassword: Boolean = false,
    val discoverable: Boolean = true,
    val autoAccept: Boolean = false,
    val saveDirectory: String,
)

data class TransferInfo(
    val id: String,
    val direction: Direction,
    val peerId: String,
    val fileName: String,
    val totalBytes: Long,
    val transferredBytes: Long,
    val bytesPerSecond: Long,
    val state: TransferState,
    /** Network channel: "lan" | "p2p" | "relay" | "unknown". */
    val network: String = "",
) {
    enum class Direction { SEND, RECEIVE }
    enum class TransferState { PENDING, ACTIVE, COMPLETED, FAILED, CANCELLED }
}

/** File di una ricezione remota. [path] è null finché il file non è ricevuto. */
data class RemoteReceiveFile(
    val name: String,
    val size: Long,
    val path: String?,
)

data class TransferRequestFile(
    val name: String,
    val sizeBytes: Long,
    val fileId: String?,
    val mime: String?,
)

data class TransferRequest(
    val id: String,
    val peerId: String,
    val peerName: String,
    val fileName: String,
    val totalBytes: Long,
    val isMultiFile: Boolean,
    /** IP del sender (per il pull-download lato receiver). */
    val senderIp: String = "",
    /** Porta HTTP del sender (porta QUIC = sender_port + 1). */
    val senderPort: Int = 0,
    /** Lista file richiesti, con metadati per il pull lato receiver. */
    val files: List<TransferRequestFile> = emptyList(),
)

sealed class CoreEvent {
    data class PeerAdded(val peer: PeerInfo) : CoreEvent()
    data class PeerRemoved(val peerId: String) : CoreEvent()
    data class PeerUpdated(val peer: PeerInfo) : CoreEvent()

    data class TransferStarted(val transfer: TransferInfo) : CoreEvent()
    data class TransferProgress(val transfer: TransferInfo) : CoreEvent()
    data class TransferCompleted(val transfer: TransferInfo) : CoreEvent()
    /** [reason] è il testo per i log; [cancelled] viene dal campo `reason` del core (`cancelled_by_*`). */
    data class TransferFailed(val transferId: String, val reason: String, val cancelled: Boolean) : CoreEvent()

    data class CompressionProgress(
        val percent: Float,
        val currentFile: String,
        val processed: Int = 0,
        val total: Int = 0,
    ) : CoreEvent()
    /** `sizeBytes` è la dimensione dell'archivio: il file in `outputPath` contiene solo una parte dello zip. */
    data class CompressionCompleted(val outputPath: String, val sizeBytes: Long) : CoreEvent()
    data class CompressionFailed(val error: String) : CoreEvent()

    data class FileReceived(val path: String, val sizeBytes: Long, val fromPeer: String) : CoreEvent()

    data class TransferRequestReceived(val request: TransferRequest) : CoreEvent()
    /** Il peer ha deciso la nostra richiesta (accettata, rifiutata) o è scaduta. */
    data class TransferRequestDecided(val requestId: String) : CoreEvent()

    /**
     * Stato dell'invio lato sender (`peer_send_state`). [phase]:
     * `sending` | `waiting` | `accepted` | `rejected` | `expired` | `failed` | `off`.
     * [requestId] ed [error] possono essere null.
     */
    data class PeerSendState(
        val phase: String,
        val requestId: String?,
        val peerName: String,
        val error: String?,
    ) : CoreEvent()

    data object NetworkChanged : CoreEvent()

    /** Abbinamento per gli appunti condivisi. [phase]: `code` (con [code]) | `done` | `error` (con [error]). */
    data class ClipboardPairState(val phase: String, val peerName: String, val code: String?, val error: String?) : CoreEvent()
    /** Esito di un invio degli appunti; [peerName] vuoto se non è partito verso nessuno. */
    data class ClipboardSent(val peerName: String, val ok: Boolean) : CoreEvent()
    /** Appunti ricevuti nel file [path]; [kind]: `text` | `png`. */
    data class ClipboardReceived(val kind: String, val path: String) : CoreEvent()

    /**
     * Verdetto AP isolation dal core (`ap_isolation_changed`). Emesso solo al
     * cambio di (status, confidence) + replay a ogni register_callback.
     * status: "isolated" | "not_isolated" | "unknown"; confidence: "high" | "medium" | "low".
     */
    data class ApIsolationChanged(
        val status: String,
        val confidence: String,
        val changeReason: String,
        val suggestRemote: Boolean,
    ) : CoreEvent()

    /**
     * Stato della pubblicazione remote (`remote_share_state`). [phase]:
     * `off` | `connecting` | `preparing` | `active` | `reconnecting` | `lost` | `error`.
     * Con `active`, `reconnecting` e `lost` [code]/[url] valorizzati; con `active`
     * [renewed] è true se la riconnessione ha dato un codice nuovo; con `error`
     * [error] è il codice di errore.
     */
    data class RemoteShareState(
        val phase: String,
        val attempt: Int,
        val maxAttempts: Int,
        val code: String?,
        val url: String?,
        val renewed: Boolean,
        val error: String?,
    ) : CoreEvent()

    /**
     * Stato della ricezione remota (`remote_receive_state`). [phase]:
     * `off` | `resolving` | `password` | `downloading` | `done` | `error`.
     * [error] è valorizzato con `password` (`wrong_password`) e con `error`
     * (codice di errore). [shareId] e [files] da `downloading` in poi.
     * [path] di ogni file è null fuori da [received].
     */
    data class RemoteReceiveState(
        val phase: String,
        val error: String?,
        val shareId: String?,
        val files: List<RemoteReceiveFile>,
        val total: Int,
        val received: List<RemoteReceiveFile>,
        val failed: List<RemoteReceiveFile>,
    ) : CoreEvent()

    /**
     * Stato della password di sharing (`share_password_state`). [locked] è true
     * quando [required] è attiva e la password è vuota.
     */
    data class SharePasswordState(val required: Boolean, val locked: Boolean) : CoreEvent()

    /**
     * Stato della sessione di trasferimento (`transfer_session_state`), unica fonte per
     * schermate di progresso, riepilogo e notifica. [phase]: `active` | `finished`.
     * [outcome] (`completed` | `partial` | `cancelled` | `failed`) e [reason] sono
     * valorizzati solo con `finished`; [reason] solo se outcome != `completed`.
     */
    data class TransferSessionState(
        val phase: String,
        val direction: String,
        val peerName: String,
        val network: String,
        val filename: String,
        val filesDone: Long,
        val filesTotal: Long,
        val bytes: Long,
        val totalBytes: Long,
        val speedBps: Long,
        val etaSecs: Long,
        val elapsedSecs: Double,
        val avgSpeedBps: Long,
        val outcome: String?,
        val reason: String?,
        val completed: Long,
        val failed: Long,
        val cancelled: Long,
    ) : CoreEvent()

    /** Il core chiede di sospendere/riprendere i servizi di discovery durante un transfer. */
    data object ServiceSuspendRequested : CoreEvent()
    data object ServiceResumeRequested : CoreEvent()
}
