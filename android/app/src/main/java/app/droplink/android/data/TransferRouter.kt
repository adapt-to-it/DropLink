package app.droplink.android.data

import android.content.Context
import android.content.Intent
import androidx.core.content.ContextCompat
import app.droplink.android.ui.errorTextRes
import app.droplink.corebridge.CoreBridge
import app.droplink.corebridge.CoreEvent
import app.droplink.corebridge.TransferInfo
import dagger.hilt.android.qualifiers.ApplicationContext
import it.adaptit.droplink.R
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.launch
import javax.inject.Inject
import javax.inject.Singleton

/**
 * Eventi di navigazione derivati dagli eventi del core. Il NavHost li osserva
 * e naviga automaticamente:
 *
 *  - [Started] → `transfer/progress/{id}`
 *  - [Completed] → `transfer/completed/{id}`
 *  - [Failed]   → `transfer/failed/{reason}`
 *  - [Cancelled] → torna alla home
 *
 * Pattern allineato a iOS dove `currentScreen` viene cambiato dal VM in risposta
 * agli eventi push del core. Tenuto come `SharedFlow` (replay=0) perché la nav
 * è un evento singolo, non uno state.
 */
sealed class TransferNavEvent {
    data class Started(val transferId: String) : TransferNavEvent()
    data class Completed(val transferId: String) : TransferNavEvent()
    data class Failed(val reason: String) : TransferNavEvent()
    data object Cancelled : TransferNavEvent()
}

@Singleton
class TransferRouter @Inject constructor(
    @ApplicationContext private val ctx: Context,
    private val core: CoreBridge,
    private val publisher: SharePublisher,
    private val notifier: TransferNotifier,
    private val transferRepository: TransferRepository,
    private val shares: ActiveShareRepository,
) {

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val _events = MutableSharedFlow<TransferNavEvent>(extraBufferCapacity = 16)
    val events: Flow<TransferNavEvent> = _events.asSharedFlow()

    private var started = false

    /** Ultima fase della ricezione remota era `downloading`: un `error` ora va alla schermata d'errore. */
    private var remoteDownloading = false

    /**
     * Pull LAN servito caduto per rete: il core tiene aperta la sessione per RESUME_GRACE
     * (core/src/quic.rs) e il destinatario riprende con un nuovo pull. L'esito lo decide
     * `transfer_session_state finished`, non il `transfer_failed` del singolo pull (BUG-28).
     */
    private var heldPullFailure: String? = null

    /** Idempotente. Chiamato dopo il boot del core. */
    fun start() {
        if (started) return
        started = true
        scope.launch {
            core.events.collect { ev -> handle(ev) }
        }
    }

    private suspend fun handle(ev: CoreEvent) {
        when (ev) {
            is CoreEvent.RemoteReceiveState -> {
                // Prima del download l'errore resta nel form di Ricevi; dopo, la UI è già
                // sulla schermata di avanzamento e serve l'esito.
                // Un `done` senza ricevuti copre il connect fallito prima di ogni `transfer_failed`.
                val nothing = ev.phase == "done" && ev.received.isEmpty() && ev.failed.isNotEmpty()
                if (remoteDownloading && (ev.phase == "error" || nothing)) _events.emit(TransferNavEvent.Failed(ev.error ?: "error"))
                remoteDownloading = ev.phase == "downloading"
            }
            is CoreEvent.PeerSendState -> {
                // Invio nuovo: il core chiude la sessione che aspettava la ripresa, e il suo esito non è di questo invio (BUG-35).
                if (ev.phase == "sending") heldPullFailure = null
                sendFailureText(ev.phase, ev.error)?.let { _events.emit(TransferNavEvent.Failed(it)) }
            }
            is CoreEvent.TransferStarted -> {
                android.util.Log.i("TransferRouter", "TransferStarted id=${ev.transfer.id} dir=${ev.transfer.direction} → emit Started")
                startForegroundService(ev.transfer.id)
                notifier.showProgress(ev.transfer)
                if (!servesLink(ev.transfer.id)) _events.emit(TransferNavEvent.Started(ev.transfer.id))
            }
            // La notifica di progresso segue la session del core (1 Hz); il
            // transfer attivo fornisce id, direzione e nome file.
            is CoreEvent.TransferSessionState -> if (ev.phase == "active") {
                transferRepository.active.value.values.firstOrNull()?.let { notifier.showSession(it, ev) }
            } else if (ev.phase == "finished") {
                val held = heldPullFailure
                heldPullFailure = null
                // Tornato alla home la condivisione non c'è più: niente schermata di errore (BUG-35).
                if (held != null && ev.outcome == "failed" && shares.state.value != null) onFailed(held, ev.reason ?: "connection_lost", false)
            }
            // Gli eventi completed portano già direction/filename reali (FFI-07):
            // la notifica li usa direttamente.
            is CoreEvent.TransferCompleted -> {
                android.util.Log.i("TransferRouter", "TransferCompleted id=${ev.transfer.id} dir=${ev.transfer.direction} → emit Completed")
                onTransferTerminal(ev.transfer)
                notifier.showCompleted(ev.transfer)
                maybeStopForegroundService()
                if (!servesLink(ev.transfer.id)) _events.emit(TransferNavEvent.Completed(ev.transfer.id))
            }
            is CoreEvent.TransferFailed -> if (ev.reason == "connection_lost" && ev.transferId.startsWith("quic-pull-send-")) {
                // La condivisione resta: il nuovo pull del destinatario la usa per riprendere.
                android.util.Log.i("TransferRouter", "TransferFailed id=${ev.transferId} → attesa della ripresa")
                heldPullFailure = ev.transferId
            } else {
                onFailed(ev.transferId, ev.reason, ev.cancelled)
            }
            else -> Unit
        }
    }

    /**
     * Testo di errore per le fasi di invio fallito; null per le fasi senza errore.
     * La fase `failed` porta il codice del core, tradotto dalla schermata di esito.
     */
    private fun sendFailureText(phase: String, error: String?): String? = when (phase) {
        "rejected" -> "rejected"
        "expired" -> "request_expired"
        "failed" -> error ?: "error"
        else -> null
    }

    // ─── Foreground service (AND-02) ──────────────────────────────
    // Tiene vivo il processo (QUIC + heartbeat) quando l'app va in background
    // con un transfer in corso — il cached-app freezer di Android 12+ lo
    // congelerebbe. Scope speculare al `service_lifecycle` del core: start sul
    // primo TransferStarted, stop quando `transferRepository.active` si svuota,
    // con grace di 2s per i transfer back-to-back.

    private var fgsStopJob: Job? = null

    private fun startForegroundService(transferId: String) {
        fgsStopJob?.cancel()
        fgsStopJob = null
        val intent = Intent(ctx, TransferForegroundService::class.java)
            .putExtra(TransferForegroundService.EXTRA_TRANSFER_ID, transferId)
        // Android 12+: lo start FGS da background può essere negato
        // (ForegroundServiceStartNotAllowedException), es. auto-accept con app
        // in cached. Il transfer prosegue comunque, solo senza protezione freeze.
        runCatching { ContextCompat.startForegroundService(ctx, intent) }
            .onFailure { android.util.Log.w("TransferRouter", "FGS start negato: ${it.message}") }
    }

    private fun maybeStopForegroundService() {
        // Il check di vuotezza è demandato a dopo il grace: il TransferRepository
        // colleziona gli stessi eventi su un collector separato, quindi al momento
        // della chiamata potrebbe non aver ancora rimosso il transfer terminato.
        fgsStopJob?.cancel()
        fgsStopJob = scope.launch {
            delay(FGS_STOP_GRACE_MS)
            if (transferRepository.active.value.isEmpty()) {
                runCatching { ctx.stopService(Intent(ctx, TransferForegroundService::class.java)) }
            }
        }
    }

    /**
     * Download del link remoto servito da qui (id `remote-send-…` in core/src/remote.rs).
     * Il link vale per più download: chi condivide resta sulla schermata Condividi, senza
     * avanzamento né riepilogo, e il link resta aperto (BUG-31). Il progresso è nella notifica.
     */
    private fun servesLink(id: String) = id.startsWith("remote-send-")

    private suspend fun onFailed(transferId: String, reason: String, cancelled: Boolean) {
        android.util.Log.i("TransferRouter", "TransferFailed id=$transferId → emit Failed")
        // L'esito è già mostrato: il `done` senza ricevuti che segue non lo ripete (BUG-23, BUG-29).
        remoteDownloading = false
        // Un download del link fallito non chiude il link e non lascia la schermata Condividi.
        if (servesLink(transferId)) {
            notifier.dismissProgress(transferId)
            maybeStopForegroundService()
            return
        }
        publisher.clear()
        if (cancelled) notifier.dismissProgress(transferId) else notifier.showFailed(transferId, reason)
        maybeStopForegroundService()
        _events.emit(if (cancelled) TransferNavEvent.Cancelled else TransferNavEvent.Failed(reason.ifEmpty { "error" }))
    }

    private suspend fun onTransferTerminal(t: TransferInfo) {
        // Reset dello share solo per i transfer in OUT (SEND): un download
        // ricevuto NON deve azzerare la share locale, perché ricevere è un
        // canale separato (vedi requisito: ricezione multipla, share singolo).
        // Un download dal link remoto (id `remote-send-…` in core/src/remote.rs) non chiude la
        // condivisione: il link vale per più download, fino al limite e alla scadenza.
        if (t.direction == TransferInfo.Direction.SEND && !servesLink(t.id)) {
            publisher.clear()
        }
    }

    private companion object {
        const val FGS_STOP_GRACE_MS = 2_000L
    }
}
