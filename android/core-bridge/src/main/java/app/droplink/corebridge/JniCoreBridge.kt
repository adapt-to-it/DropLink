package app.droplink.corebridge

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.withContext
import org.json.JSONObject

/**
 * Implementazione reale di [CoreBridge] basata su JNI verso libdroplink_core.so
 * (prodotta da scripts/build-android.sh).
 *
 * Convenzioni FFI:
 *  - le funzioni Rust ritornano JSON come C string; le chiamate Kotlin riallocano in `String`
 *    e Rust libera con `droplink_free_string` lato proprio (pattern: caller di FFI passa `*mut c_char`,
 *    consumatore Kotlin lo riceve come `String` via JNI conversion automatica)
 *  - eventi: registriamo un singolo callback statico; Rust emette JSON UTF-8 null-terminated
 *
 * Istanziato come Singleton dal modulo `app` via Hilt (vedi di/AppModule.kt).
 */
class JniCoreBridge : CoreBridge {

    init {
        // Nessun fallback: se libdroplink_core.so manca (scripts/build-android.sh
        // non eseguito) l'UnsatisfiedLinkError propaga e l'app fallisce subito
        // al boot con uno stack chiaro, invece di crashare alla prima `external fun`.
        System.loadLibrary(LIB_NAME)
        registerEventCallback()
    }

    override val version: String
        get() = nativeVersion()

    // Un invio di molti file produce centinaia di eventi in pochi secondi: con 128 il
    // collector più lento ne faceva perdere (BUG-12, file rimasti nella cartella privata).
    private val _events = MutableSharedFlow<CoreEvent>(extraBufferCapacity = 1024)
    override val events: SharedFlow<CoreEvent> = _events.asSharedFlow()

    private val _passwordLocked = MutableStateFlow(false)
    override val passwordLocked: StateFlow<Boolean> = _passwordLocked.asStateFlow()

    override suspend fun initialize(filesDir: String, downloadDir: String, tempDir: String) = withContext(Dispatchers.IO) {
        nativeSetDownloadDir(downloadDir)
        nativeSetTempDir(tempDir)
    }

    override suspend fun start(port: Int): Result<Unit> = withContext(Dispatchers.IO) {
        when (val rc = nativeStart(port)) {
            0 -> Result.success(Unit)
            else -> Result.failure(IllegalStateException("droplink_start returned $rc"))
        }
    }

    override suspend fun stop() = withContext(Dispatchers.IO) {
        nativeStop()
    }

    override suspend fun startDiscovery(displayName: String) = withContext(Dispatchers.IO) {
        nativeSetDisplayName(displayName)
        // La discovery mDNS effettiva è gestita da NsdDiscoveryManager Kotlin che
        // chiama onPeerDiscovered → core nativo aggiorna heartbeat.
    }

    override suspend fun stopDiscovery() {}

    override suspend fun onPeerDiscovered(peer: PeerInfo) = withContext(Dispatchers.IO) {
        nativeOnPeerDiscovered(
            peer.id, peer.ip, peer.port, peer.displayName,
            peer.os, peer.version, peer.instanceId, peer.certFp,
        )
    }

    override suspend fun setLocalIp(ip: String) = withContext(Dispatchers.IO) {
        nativeSetLocalIp(ip)
    }

    override suspend fun onNetworkHint(json: String) = withContext(Dispatchers.IO) {
        nativeOnNetworkHint(json)
        Unit
    }

    override suspend fun setSharePassword(password: String) = withContext(Dispatchers.IO) {
        nativeSetSharePassword(password)
    }

    override suspend fun setRequirePassword(required: Boolean) = withContext(Dispatchers.IO) {
        nativeSetRequirePassword(required)
    }

    override suspend fun stopRemote(): Result<Unit> = withContext(Dispatchers.IO) {
        if (nativeStopRemote() == 0) Result.success(Unit)
        else Result.failure(IllegalStateException("droplink_stop_remote != 0"))
    }

    override suspend fun remoteStatus(): String = withContext(Dispatchers.IO) {
        nativeRemoteStatus()
    }

    override suspend fun remoteShareStart() = withContext(Dispatchers.IO) {
        nativeRemoteShareStart("") // vuoto: relay predefinito del core
    }

    override suspend fun remoteReceiveStart(input: String, savePath: String) = withContext(Dispatchers.IO) {
        nativeRemoteReceiveStart("", input, savePath)
    }

    override suspend fun remoteReceivePassword(password: String) = withContext(Dispatchers.IO) {
        nativeRemoteReceivePassword(password)
    }

    override suspend fun remoteReceiveRetry() = withContext(Dispatchers.IO) {
        nativeRemoteReceiveRetry()
    }

    override suspend fun remoteReceiveCancel() = withContext(Dispatchers.IO) {
        nativeRemoteReceiveCancel()
    }

    override suspend fun getQuicFingerprint(): String = withContext(Dispatchers.IO) {
        nativeGetQuicFingerprint()
    }

    override suspend fun peerSendStart(
        peerIp: String,
        peerPort: Int,
        filesJson: String,
        senderName: String,
        peerName: String,
    ) = withContext(Dispatchers.IO) {
        nativePeerSendStart(peerIp, peerPort, filesJson, senderName, peerName)
    }

    override suspend fun peerSendCancel() = withContext(Dispatchers.IO) {
        nativePeerSendCancel()
    }

    override suspend fun shareFile(path: String): Result<ShareResult> = withContext(Dispatchers.IO) {
        val raw = nativeShareFile(path)
        runCatching { parseShareResult(raw) }
    }

    override suspend fun shareFiles(paths: List<String>, archiveName: String): Result<String> =
        withContext(Dispatchers.IO) {
            val pathsJson = org.json.JSONArray(paths).toString()
            val raw = nativeShareFiles(pathsJson, archiveName)
            runCatching {
                val o = JSONObject(raw)
                if (o.has("error")) error(o.getString("error"))
                raw
            }
        }

    override suspend fun compressionStatus(): String = withContext(Dispatchers.IO) {
        nativeCompressionStatus()
    }

    override suspend fun cancelCompression() = withContext(Dispatchers.IO) {
        nativeCancelCompression()
    }

    override suspend fun stopAllSharing() = withContext(Dispatchers.IO) {
        nativeStopAllSharing()
    }

    override suspend fun listShared(): String = withContext(Dispatchers.IO) {
        nativeListShared()
    }

    override suspend fun enableReceiving(savePath: String): Result<Unit> = withContext(Dispatchers.IO) {
        nativeEnableReceiving(savePath)
        Result.success(Unit)
    }

    override suspend fun disableReceiving(): Result<Unit> = withContext(Dispatchers.IO) {
        if (nativeDisableReceiving() == 0) Result.success(Unit)
        else Result.failure(IllegalStateException("disable_receiving failed"))
    }

    override suspend fun receivingStatus(): String = withContext(Dispatchers.IO) {
        nativeReceivingStatus()
    }

    override suspend fun acceptTransfer(requestId: String, saveDir: String): Boolean = withContext(Dispatchers.IO) {
        nativeAcceptTransfer(requestId, saveDir)
    }

    override suspend fun rejectTransfer(requestId: String) = withContext(Dispatchers.IO) {
        nativeRejectTransfer(requestId)
    }

    override suspend fun cancelTransfer(transferId: String) = withContext(Dispatchers.IO) {
        nativeCancelTransfer(transferId)
    }

    override suspend fun pullDownloadFromPeer(
        senderIp: String,
        senderPort: Int,
        fileId: String,
        fileName: String,
        fileSize: Long,
        savePath: String,
        peerName: String,
    ): Result<Unit> = withContext(Dispatchers.IO) {
        val rc = nativePullDownloadFromPeer(
            senderIp, senderPort, fileId, fileName, fileSize, savePath, peerName,
        )
        if (rc == 0) Result.success(Unit)
        else Result.failure(IllegalStateException("pull_download_from_peer rc=$rc"))
    }

    override suspend fun pendingRequests(): String = withContext(Dispatchers.IO) {
        nativeGetPendingRequests()
    }

    override suspend fun transfers(): String = withContext(Dispatchers.IO) {
        nativeGetTransfers()
    }

    override suspend fun cancelAllTransfers() = withContext(Dispatchers.IO) {
        nativeCancelAllTransfers()
    }

    override suspend fun clearTransfers() = withContext(Dispatchers.IO) {
        nativeClearTransfers()
    }

    override suspend fun pauseLanDownloads() = withContext(Dispatchers.IO) {
        nativePauseLanDownloads()
    }

    override suspend fun resumeLanDownloads() = withContext(Dispatchers.IO) {
        nativeResumeLanDownloads()
    }

    override suspend fun setAcceptingPeers(accepting: Boolean) = withContext(Dispatchers.IO) {
        nativeSetAcceptingPeers(if (accepting) 1 else 0)
    }

    override suspend fun setZipOnlyWeb(enabled: Boolean) = withContext(Dispatchers.IO) {
        nativeSetZipOnlyWeb(if (enabled) 1 else 0)
    }

    override suspend fun setInstanceId(id: String) = withContext(Dispatchers.IO) {
        nativeSetInstanceId(id)
        // Avvia il loop di heartbeat OP-C subito dopo aver fissato l'instance id.
        // Senza questo, i peer rimangono nello state anche dopo disconnessione
        // (no fast-remove). Idempotente lato Rust: chiamate ripetute (es. start
        // dopo restart) cancellano il loop precedente.
        nativeStartPeerHeartbeat()
    }

    override suspend fun status(): String = withContext(Dispatchers.IO) { nativeStatus() }
    override suspend fun networkInfo(): String = withContext(Dispatchers.IO) { nativeNetworkInfo() }
    override suspend fun checkApIsolation(): String = withContext(Dispatchers.IO) { nativeCheckApIsolation() }

    override suspend fun lastRemoteTransport(): String = withContext(Dispatchers.IO) {
        nativeLastRemoteTransport()
    }

    override suspend fun remoteReconnect(): Result<Int> = withContext(Dispatchers.IO) {
        val rc = nativeRemoteReconnect()
        if (rc < 0) Result.failure(IllegalStateException("remote_reconnect rc=$rc"))
        else Result.success(rc)
    }

    override suspend fun replayEventSnapshot() = withContext(Dispatchers.IO) {
        nativeReplayEventSnapshot()
    }

    override suspend fun clipboard(request: JSONObject): JSONObject = withContext(Dispatchers.IO) {
        JSONObject(nativeClipboard(request.toString()))
    }

    override suspend fun getConfig(): CoreConfig = withContext(Dispatchers.IO) {
        parseConfig(nativeGetConfig())
    }

    override suspend fun updateConfig(config: CoreConfig): Result<Unit> = withContext(Dispatchers.IO) {
        val json = serializeConfig(config)
        when (nativeUpdateConfig(json)) {
            -1 -> Result.failure(IllegalStateException("droplink_update_config error"))
            else -> Result.success(Unit)
        }
    }

    override suspend fun setWebUiPath(path: String): Result<Unit> = withContext(Dispatchers.IO) {
        runCatching {
            val currentJson = nativeGetConfig()
            val obj = JSONObject(currentJson)
            val existing = obj.optString("web_ui_path", "")
            if (existing == path) return@runCatching Unit
            obj.put("web_ui_path", path)
            val rc = nativeUpdateConfig(obj.toString())
            if (rc == -1) error("droplink_update_config error")
            Unit
        }
    }

    override suspend fun webUpdateCheckAndApply(installDir: String?): String = withContext(Dispatchers.IO) {
        nativeWebUpdateCheckAndApply(installDir)
    }

    /** Chiamato da JNI quando il core emette un evento. JSON UTF-8 → CoreEvent. */
    @Suppress("unused") // chiamato da Rust via JNI
    private fun onCoreEvent(json: String) {
        android.util.Log.i(TAG, "onCoreEvent: $json")
        val ev = runCatching { parseEvent(json) }.getOrNull()
        if (ev == null) {
            val t = runCatching { JSONObject(json).optString("type") }.getOrNull()
            android.util.Log.w(TAG, "onCoreEvent: unparsed/null type=$t")
            return
        }
        if (ev is CoreEvent.SharePasswordState) _passwordLocked.value = ev.locked
        // tryEmit sincrono: preserva l'ordine di emissione del core (un launch
        // per evento non garantisce l'ordine) e non blocca il thread JNI grazie
        // a extraBufferCapacity. Se il buffer è pieno l'evento viene perso.
        if (!_events.tryEmit(ev)) {
            android.util.Log.w(TAG, "onCoreEvent: buffer full, dropped ${ev::class.simpleName}")
        }
    }

    // ─── Native methods ──────────────────────────────────────────────

    private external fun registerEventCallback()
    private external fun nativeVersion(): String
    private external fun nativeStart(port: Int): Int
    private external fun nativeStop()
    private external fun nativeSetDownloadDir(path: String)
    private external fun nativeSetTempDir(path: String)
    private external fun nativeSetDisplayName(name: String)
    private external fun nativeOnPeerDiscovered(
        id: String, ip: String, port: Int, displayName: String,
        os: String, version: String, instanceId: String, certFp: String,
    )
    private external fun nativeSetLocalIp(ip: String)
    private external fun nativeOnNetworkHint(json: String): String
    private external fun nativeSetSharePassword(password: String)
    private external fun nativeSetRequirePassword(required: Boolean)
    private external fun nativePeerSendStart(
        peerIp: String, peerPort: Int, filesJson: String, senderName: String, peerName: String,
    )
    private external fun nativePeerSendCancel()
    private external fun nativeStopRemote(): Int
    private external fun nativeRemoteStatus(): String
    private external fun nativeRemoteShareStart(relayUrl: String)
    private external fun nativeRemoteReceiveStart(relayUrl: String, input: String, savePath: String)
    private external fun nativeRemoteReceivePassword(password: String)
    private external fun nativeRemoteReceiveRetry()
    private external fun nativeRemoteReceiveCancel()
    private external fun nativeGetQuicFingerprint(): String
    private external fun nativeShareFile(path: String): String
    private external fun nativeShareFiles(pathsJson: String, archiveName: String): String
    private external fun nativeStopAllSharing()
    private external fun nativeListShared(): String
    private external fun nativeCompressionStatus(): String
    private external fun nativeCancelCompression()
    private external fun nativeEnableReceiving(savePath: String)
    private external fun nativeDisableReceiving(): Int
    private external fun nativeReceivingStatus(): String
    private external fun nativeAcceptTransfer(requestId: String, saveDir: String): Boolean
    private external fun nativeRejectTransfer(requestId: String)
    private external fun nativeCancelTransfer(transferId: String)
    private external fun nativePullDownloadFromPeer(
        senderIp: String,
        senderPort: Int,
        fileId: String,
        fileName: String,
        fileSize: Long,
        savePath: String,
        peerName: String,
    ): Int
    private external fun nativeGetPendingRequests(): String
    private external fun nativeGetTransfers(): String
    private external fun nativeCancelAllTransfers()
    private external fun nativeClearTransfers()
    private external fun nativePauseLanDownloads()
    private external fun nativeResumeLanDownloads()
    private external fun nativeSetAcceptingPeers(accepting: Int)
    private external fun nativeSetZipOnlyWeb(enabled: Int)
    private external fun nativeSetInstanceId(id: String)
    private external fun nativeStartPeerHeartbeat()
    private external fun nativeStatus(): String
    private external fun nativeNetworkInfo(): String
    private external fun nativeCheckApIsolation(): String
    private external fun nativeLastRemoteTransport(): String
    private external fun nativeRemoteReconnect(): Int
    private external fun nativeReplayEventSnapshot()
    private external fun nativeClipboard(json: String): String
    private external fun nativeGetConfig(): String
    private external fun nativeUpdateConfig(json: String): Int
    private external fun nativeWebUpdateCheckAndApply(installDir: String?): String

    companion object {
        private const val TAG = "JniCoreBridge"
        private const val LIB_NAME = "droplink_core"
    }
}

private fun parseShareResult(json: String): ShareResult {
    val o = JSONObject(json)
    if (o.has("error")) error(o.getString("error"))
    // Il core ritorna `{url, file_id}` — `share_id` è il payload di share_remote
    // (codice 6 cifre via iroh), tenuto come fallback.
    return ShareResult(
        shareId = o.optString("file_id").ifEmpty { o.optString("share_id") },
        localUrl = o.optString("url"),
        code = o.optString("code").ifEmpty { null },
        passwordSet = o.optBoolean("password_set", false),
    )
}

private fun parseConfig(json: String): CoreConfig {
    val o = JSONObject(json)
    return CoreConfig(
        displayName = o.optString("display_name", "DropLink"),
        port = o.optInt("port", 8080),
        acceptingPeers = o.optBoolean("accepting_peers", true),
        requirePassword = o.optBoolean("require_password", false),
        discoverable = o.optBoolean("discoverable", true),
        autoAccept = o.optBoolean("auto_accept", false),
        saveDirectory = o.optString("save_directory"),
    )
}

private fun serializeConfig(c: CoreConfig): String = JSONObject().apply {
    put("display_name", c.displayName)
    put("port", c.port)
    put("accepting_peers", c.acceptingPeers)
    put("require_password", c.requirePassword)
    put("discoverable", c.discoverable)
    put("auto_accept", c.autoAccept)
    put("save_directory", c.saveDirectory)
}.toString()

/**
 * Il core serializza gli eventi via serde con `#[serde(tag = "type", content = "data")]`,
 * quindi il payload reale è SEMPRE in `data` (oggetto annidato), non flat.
 * Esempio: `{"type":"peer_added","data":{"id":"...","name":"...",...}}`.
 *
 * Nota su `TransferStarted`/`TransferProgress`/`TransferCompleted`/`TransferFailed`:
 * il core emette campi flat (id, filename, total_bytes, speed_bps, direction,
 * peer_name, ...) derivati dalla stessa entry di registry — direction/filename
 * sono sempre popolati, `peer_name` può essere vuoto (transfer remoti, lato
 * send del pull QUIC): il `TransferRepository` fa fallback all'entry esistente
 * solo per quei campi.
 */
private fun parseEvent(json: String): CoreEvent? {
    val o = JSONObject(json)
    val type = o.optString("type")
    val d = o.optJSONObject("data") ?: JSONObject()
    return when (type) {
        "peer_added" -> CoreEvent.PeerAdded(parsePeer(d))
        "peer_removed" -> CoreEvent.PeerRemoved(d.optString("id"))
        "peer_updated" -> CoreEvent.PeerUpdated(parsePeer(d))

        "transfer_started" -> CoreEvent.TransferStarted(
            TransferInfo(
                id = d.optString("id"),
                direction = parseDirection(d.optString("direction")),
                peerId = d.optString("peer_name"),
                fileName = d.optString("filename"),
                totalBytes = d.optLong("total_bytes"),
                transferredBytes = 0L,
                bytesPerSecond = 0L,
                state = TransferInfo.TransferState.ACTIVE,
                network = d.optString("network"),
            )
        )
        "transfer_progress" -> CoreEvent.TransferProgress(
            TransferInfo(
                id = d.optString("id"),
                direction = parseDirection(d.optString("direction")),
                peerId = d.optString("peer_name"),
                fileName = d.optString("filename"),
                totalBytes = d.optLong("total_bytes"),
                transferredBytes = d.optLong("bytes_transferred"),
                bytesPerSecond = d.optLong("speed_bps"),
                state = TransferInfo.TransferState.ACTIVE,
                network = d.optString("network"),
            )
        )
        "transfer_completed" -> CoreEvent.TransferCompleted(
            TransferInfo(
                id = d.optString("id"),
                direction = parseDirection(d.optString("direction")),
                peerId = d.optString("peer_name"),
                fileName = d.optString("filename"),
                totalBytes = d.optLong("bytes_transferred"),
                transferredBytes = d.optLong("bytes_transferred"),
                bytesPerSecond = 0L,
                state = TransferInfo.TransferState.COMPLETED,
            )
        )
        "transfer_failed" -> CoreEvent.TransferFailed(
            d.optString("id"),
            d.optString("reason", ""),
            // Solo l'annullamento di chi usa questo dispositivo: `cancelled_by_sender` e
            // `cancelled_by_receiver` sono esiti da mostrare (BUG-29).
            d.optString("reason") == "cancelled_by_user",
        )
        "transfer_session_state" -> CoreEvent.TransferSessionState(
            phase = d.optString("phase"),
            direction = d.optString("direction"),
            peerName = d.optString("peer_name"),
            network = d.optString("network"),
            filename = d.optString("filename"),
            filesDone = d.optLong("files_done"),
            filesTotal = d.optLong("files_total"),
            bytes = d.optLong("bytes"),
            totalBytes = d.optLong("total_bytes"),
            speedBps = d.optLong("speed_bps"),
            etaSecs = d.optLong("eta_secs"),
            elapsedSecs = d.optDouble("elapsed_secs", 0.0),
            avgSpeedBps = d.optLong("avg_speed_bps"),
            outcome = if (d.isNull("outcome")) null else d.optString("outcome"),
            reason = if (d.isNull("reason")) null else d.optString("reason"),
            completed = d.optLong("completed"),
            failed = d.optLong("failed"),
            cancelled = d.optLong("cancelled"),
        )

        "compression_progress" -> CoreEvent.CompressionProgress(
            d.optDouble("progress", 0.0).toFloat(),
            d.optString("current_file"),
            d.optInt("processed", 0),
            d.optInt("total", 0),
        )
        "compression_completed" -> CoreEvent.CompressionCompleted(d.optString("file_path"), d.optLong("size"))
        "compression_failed" -> CoreEvent.CompressionFailed(d.optString("error"))

        "file_received" -> CoreEvent.FileReceived(
            d.optString("path"),
            d.optLong("size"),
            d.optString("filename"), // il core non emette `from_peer`; usiamo filename come fallback identificativo
        )

        "transfer_request" -> CoreEvent.TransferRequestReceived(
            TransferRequest(
                id = d.optString("request_id"),
                peerId = d.optString("sender_ip"),
                peerName = d.optString("sender_name"),
                fileName = d.optJSONArray("files")?.optJSONObject(0)?.optString("name").orEmpty(),
                totalBytes = sumFileSizes(d.optJSONArray("files")),
                isMultiFile = (d.optJSONArray("files")?.length() ?: 0) > 1,
                senderIp = d.optString("sender_ip"),
                senderPort = d.optInt("sender_port"),
                files = parseFileList(d.optJSONArray("files")),
            )
        )

        "transfer_request_accepted", "transfer_request_rejected", "transfer_request_expired" ->
            CoreEvent.TransferRequestDecided(d.optString("request_id"))

        "peer_send_state" -> CoreEvent.PeerSendState(
            phase = d.optString("phase"),
            requestId = d.optString("request_id").ifEmpty { null },
            peerName = d.optString("peer_name"),
            error = d.optString("error").ifEmpty { null },
        )

        "remote_share_state" -> CoreEvent.RemoteShareState(
            phase = d.optString("phase"),
            attempt = d.optInt("attempt"),
            maxAttempts = d.optInt("max_attempts"),
            code = d.optString("code").ifEmpty { null },
            url = d.optString("url").ifEmpty { null },
            renewed = d.optBoolean("renewed"),
            error = d.optString("error").ifEmpty { null },
        )

        "remote_receive_state" -> CoreEvent.RemoteReceiveState(
            phase = d.optString("phase"),
            error = if (d.isNull("error")) null else d.optString("error"),
            shareId = if (d.isNull("share_id")) null else d.optString("share_id"),
            files = parseRemoteReceiveFiles(d.optJSONArray("files")),
            total = d.optInt("total"),
            received = parseRemoteReceiveFiles(d.optJSONArray("received")),
            failed = parseRemoteReceiveFiles(d.optJSONArray("failed")),
        )

        "service_suspend_requested" -> CoreEvent.ServiceSuspendRequested
        "service_resume_requested" -> CoreEvent.ServiceResumeRequested

        "network_snapshot_changed" -> CoreEvent.NetworkChanged

        "clipboard_pair_state" -> CoreEvent.ClipboardPairState(
            phase = d.optString("phase"),
            peerName = d.optString("peer_name"),
            code = if (d.isNull("code")) null else d.optString("code"),
            error = if (d.isNull("error")) null else d.optString("error"),
        )
        "clipboard_sent" -> CoreEvent.ClipboardSent(d.optString("peer_name"), d.optBoolean("ok"))
        "clipboard_received" -> CoreEvent.ClipboardReceived(d.optString("kind"), d.optString("path"))

        "ap_isolation_changed" -> CoreEvent.ApIsolationChanged(
            status = d.optString("status"),
            confidence = d.optString("confidence"),
            changeReason = d.optString("change_reason"),
            suggestRemote = d.optBoolean("suggest_remote"),
        )

        "share_password_state" -> CoreEvent.SharePasswordState(
            required = d.optBoolean("required"),
            locked = d.optBoolean("locked"),
        )

        else -> null
    }
}

private fun parseDirection(s: String): TransferInfo.Direction = when (s.lowercase()) {
    "send", "sending", "upload" -> TransferInfo.Direction.SEND
    "receive", "receiving", "download" -> TransferInfo.Direction.RECEIVE
    else -> TransferInfo.Direction.RECEIVE
}

private fun sumFileSizes(arr: org.json.JSONArray?): Long {
    if (arr == null) return 0L
    var s = 0L
    for (i in 0 until arr.length()) {
        s += arr.optJSONObject(i)?.optLong("size") ?: 0L
    }
    return s
}

private fun parseFileList(arr: org.json.JSONArray?): List<TransferRequestFile> {
    if (arr == null) return emptyList()
    val out = ArrayList<TransferRequestFile>(arr.length())
    for (i in 0 until arr.length()) {
        val o = arr.optJSONObject(i) ?: continue
        out += TransferRequestFile(
            name = o.optString("name"),
            sizeBytes = o.optLong("size"),
            fileId = o.optString("file_id").ifEmpty { null },
            mime = o.optString("mime").ifEmpty { null },
        )
    }
    return out
}

private fun parseRemoteReceiveFiles(arr: org.json.JSONArray?): List<RemoteReceiveFile> {
    if (arr == null) return emptyList()
    val out = ArrayList<RemoteReceiveFile>(arr.length())
    for (i in 0 until arr.length()) {
        val o = arr.optJSONObject(i) ?: continue
        out += RemoteReceiveFile(
            name = o.optString("name"),
            size = o.optLong("size"),
            path = if (o.isNull("path")) null else o.optString("path"),
        )
    }
    return out
}

private fun parsePeer(o: JSONObject) = PeerInfo(
    id = o.optString("id"),
    displayName = o.optString("display_name").ifEmpty { o.optString("name") },
    ip = o.optString("ip"),
    port = o.optInt("port"),
    os = o.optString("os"),
    version = o.optString("version"),
    instanceId = o.optString("instance_id"),
    certFp = o.optString("cert_fp"),
    // Il core emette status "available"|"busy" (peer_manager): trattiamo come
    // online tutto ciò che non è "busy", coerente con parse_device_status core.
    online = !o.optString("status").equals("busy", ignoreCase = true),
)
