package app.droplink.android.data

import android.content.Context
import android.os.Environment
import app.droplink.corebridge.CoreBridge
import app.droplink.corebridge.CoreEvent
import app.droplink.corebridge.TransferInfo
import dagger.hilt.android.qualifiers.ApplicationContext
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import java.io.File
import javax.inject.Inject
import javax.inject.Singleton

@Singleton
class TransferRepository @Inject constructor(
    @ApplicationContext private val ctx: Context,
    private val core: CoreBridge,
) {
    private val _active = MutableStateFlow<Map<String, TransferInfo>>(emptyMap())
    val active: StateFlow<Map<String, TransferInfo>> = _active.asStateFlow()

    /** Sessione corrente dal core (`transfer_session_state`): unica fonte per progresso e riepilogo. */
    private val _session = MutableStateFlow<CoreEvent.TransferSessionState?>(null)
    val session: StateFlow<CoreEvent.TransferSessionState?> = _session.asStateFlow()

    private val _lastCompleted = MutableStateFlow<TransferInfo?>(null)
    val lastCompleted: StateFlow<TransferInfo?> = _lastCompleted.asStateFlow()

    private val _lastFailed = MutableStateFlow<Pair<String, String>?>(null)
    val lastFailed: StateFlow<Pair<String, String>?> = _lastFailed.asStateFlow()

    /**
     * Path filesystem dell'ultimo file ricevuto + dimensione, popolato dall'
     * evento `file_received` del core. Riazzerato quando inizia un nuovo
     * transfer in entrata (per evitare di mostrare il file di un transfer
     * precedente come se fosse il corrente).
     */
    data class ReceivedFile(
        val path: String,
        val sizeBytes: Long,
        val fromPeer: String,
        /** URI MediaStore (Downloads) per i file pubblicati post-receive; null se
         *  non disponibile o se il file vive ancora nel save dir scoped. */
        val contentUri: String? = null,
    )

    private val _lastReceived = MutableStateFlow<ReceivedFile?>(null)
    val lastReceived: StateFlow<ReceivedFile?> = _lastReceived.asStateFlow()

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    init {
        scope.launch {
            core.events.collect { e ->
                when (e) {
                    is CoreEvent.TransferStarted -> {
                        _active.update { it + (e.transfer.id to e.transfer) }
                    }
                    is CoreEvent.TransferSessionState -> { _session.value = e }
                    is CoreEvent.TransferProgress -> _active.update { current ->
                        // L'evento porta già direction/filename/peer_name (FFI-07):
                        // fallback all'entry esistente solo per i campi che possono
                        // arrivare vuoti (peer_name sui transfer remoti, total/network).
                        val prev = current[e.transfer.id]
                        val merged = e.transfer.copy(
                            totalBytes = e.transfer.totalBytes.takeIf { it > 0 } ?: prev?.totalBytes ?: 0L,
                            peerId = e.transfer.peerId.ifEmpty { prev?.peerId.orEmpty() },
                            network = e.transfer.network.ifEmpty { prev?.network.orEmpty() },
                        )
                        current + (e.transfer.id to merged)
                    }
                    is CoreEvent.TransferCompleted -> {
                        val prev = _active.value[e.transfer.id]
                        val total = if (e.transfer.totalBytes > 0) e.transfer.totalBytes
                            else prev?.totalBytes ?: 0L
                        // L'evento completed non porta network: fallback all'entry.
                        val merged = e.transfer.copy(
                            totalBytes = total,
                            peerId = e.transfer.peerId.ifEmpty { prev?.peerId.orEmpty() },
                            network = prev?.network.orEmpty(),
                        )
                        _active.update { it - e.transfer.id }
                        _lastCompleted.value = merged

                        // Per i transfer in RECEIVE: sposta il file dal save dir
                        // scoped (Android/data/.../files/Download — invisibile
                        // all'utente) verso Downloads/DropLink pubblico via
                        // MediaStore, così è raggiungibile da File Manager/Gallery.
                        // Il core non emette `file_received` per i pull QUIC,
                        // quindi facciamo qui il publish + il popolamento di
                        // `lastReceived` con il path user-visible.
                        // La copia gira fuori dal collector: un collector lento riempie il buffer
                        // degli eventi e fa perdere i `transfer_completed` dei file successivi.
                        if (merged.direction == TransferInfo.Direction.RECEIVE) scope.launch(Dispatchers.IO) {
                            val fname = merged.fileName.takeIf { it.isNotBlank() }
                            if (fname != null) {
                                val saveDir = ctx.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS)
                                    ?: ctx.filesDir
                                val source = File(saveDir, fname)
                                val published = DownloadsPublisher.publishToDownloads(ctx, source, fname)
                                _lastReceived.value = ReceivedFile(
                                    path = published?.displayPath ?: source.absolutePath,
                                    sizeBytes = total,
                                    fromPeer = merged.peerId,
                                    contentUri = published?.contentUri?.toString(),
                                )
                            }
                        }
                    }
                    is CoreEvent.TransferFailed -> {
                        _active.update { it - e.transferId }
                        _lastFailed.value = e.transferId to e.reason
                    }
                    is CoreEvent.FileReceived -> {
                        _lastReceived.value = ReceivedFile(
                            path = e.path,
                            sizeBytes = e.sizeBytes,
                            fromPeer = e.fromPeer,
                        )
                    }
                    else -> Unit
                }
            }
        }
    }
}
