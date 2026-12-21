package app.droplink.android.data

import app.droplink.corebridge.CoreBridge
import app.droplink.corebridge.CoreEvent
import app.droplink.corebridge.PeerInfo
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import javax.inject.Inject
import javax.inject.Singleton

enum class WaitingPhase {
    /** Stiamo preparando il file lato app (copia content:// → cacheDir, register share lato core). */
    PREPARING,
    /** Request inviata al peer, aspettiamo l'accept. */
    WAITING,
}

data class WaitingState(
    /** Null finché siamo in PREPARING; popolato in WAITING. */
    val requestId: String?,
    val peerId: String,
    val peerName: String,
    val peerIp: String,
    val peerOs: String,
    val peerVersion: String,
    val startedAtMs: Long,
    val phase: WaitingPhase = WaitingPhase.WAITING,
)

/**
 * Stato del waiting "in attesa di accettazione" lato sender.
 *
 * Guidato dagli eventi `peer_send_state` del core: la fase `waiting` imposta il
 * `requestId` ([startWaiting]); le fasi finali (accepted, rejected, expired,
 * failed, off) svuotano lo stato. Si svuota anche con Annulla ([cancel]).
 *
 * La nav verso `transfer/progress/{id}` su `TransferStarted` è gestita dal
 * [TransferRouter] esistente, non da qui.
 */
@Singleton
class OutgoingRequestRepository @Inject constructor(
    private val core: CoreBridge,
) {
    private val _state = MutableStateFlow<WaitingState?>(null)
    val state: StateFlow<WaitingState?> = _state.asStateFlow()

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    init {
        scope.launch {
            core.events.collect { ev ->
                if (_state.value == null) return@collect
                when (ev) {
                    is CoreEvent.PeerSendState -> when (ev.phase) {
                        "waiting" -> ev.requestId?.let { startWaiting(it) }
                        "accepted", "rejected", "expired", "failed", "off" -> _state.value = null
                        else -> Unit
                    }
                    else -> Unit
                }
            }
        }
    }

    /**
     * Fase 1: preparazione locale del file (copia, share register). Mostra la
     * WaitingScreen subito così l'utente vede feedback durante la copia.
     */
    fun startPreparing(peer: PeerInfo) {
        _state.value = WaitingState(
            requestId = null,
            peerId = peer.id,
            peerName = peer.displayName,
            peerIp = peer.ip,
            peerOs = peer.os,
            peerVersion = peer.version,
            startedAtMs = System.currentTimeMillis(),
            phase = WaitingPhase.PREPARING,
        )
    }

    /**
     * Fase 2: la request è stata inviata, aspettiamo l'accept del peer.
     * Idempotente sullo stesso `requestId`. Mantiene il timer e il peer della
     * fase di preparazione.
     */
    fun startWaiting(requestId: String) {
        val cur = _state.value ?: return
        if (cur.requestId == requestId) return
        _state.value = cur.copy(requestId = requestId, phase = WaitingPhase.WAITING)
    }

    fun cancel() {
        if (_state.value == null) return
        scope.launch {
            runCatching { core.peerSendCancel() }
        }
        _state.value = null
    }

    /** Forza clear senza chiamare il core (per error path lato HomeViewModel). */
    fun clear() { _state.value = null }
}
