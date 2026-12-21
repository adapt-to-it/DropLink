package app.droplink.android.data

import android.content.Context
import android.os.Environment
import app.droplink.corebridge.CoreBridge
import app.droplink.corebridge.CoreEvent
import app.droplink.corebridge.TransferRequest
import dagger.hilt.android.qualifiers.ApplicationContext
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import javax.inject.Inject
import javax.inject.Singleton

/**
 * Coda FIFO delle richieste di trasferimento in arrivo.
 *
 * Il sheet globale osserva [first] e mostra la prima richiesta in coda;
 * accept/reject la rimuovono, il successivo appare automaticamente.
 *
 * Auto-cleanup: se per un `requestId` arriva un `TransferStarted`
 * (autoAccept lato core), `TransferFailed` o `TransferRequestDecided`
 * (accettata/rifiutata/scaduta lato core), lo togliamo per evitare
 * sheet "fantasma".
 */
@Singleton
class IncomingRequestRepository @Inject constructor(
    @ApplicationContext private val ctx: Context,
    private val core: CoreBridge,
    private val notifier: TransferNotifier,
) {
    private val _queue = MutableStateFlow<List<TransferRequest>>(emptyList())
    val queue: StateFlow<List<TransferRequest>> = _queue.asStateFlow()

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    val first: StateFlow<TransferRequest?> = _queue
        .map { it.firstOrNull() }
        .stateIn(scope, SharingStarted.Eagerly, null)

    init {
        scope.launch {
            core.events.collect { ev ->
                when (ev) {
                    is CoreEvent.TransferRequestReceived -> {
                        _queue.update { list ->
                            if (list.any { it.id == ev.request.id }) list
                            else list + ev.request
                        }
                        notifier.showRequest(ev.request)
                    }
                    is CoreEvent.TransferStarted -> {
                        _queue.update { list -> list.filterNot { it.id == ev.transfer.id } }
                        notifier.dismissRequest(ev.transfer.id)
                    }
                    is CoreEvent.TransferFailed -> {
                        _queue.update { list -> list.filterNot { it.id == ev.transferId } }
                        notifier.dismissRequest(ev.transferId)
                    }
                    is CoreEvent.TransferRequestDecided -> {
                        _queue.update { list -> list.filterNot { it.id == ev.requestId } }
                        notifier.dismissRequest(ev.requestId)
                    }
                    else -> Unit
                }
            }
        }
    }

    fun accept(requestId: String) {
        scope.launch {
            val saveDir = (ctx.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS)
                ?: ctx.filesDir).absolutePath
            // Accept lato core: il core avvia il download. Se torna false
            // (o errore) non si scarica nulla e la richiesta esce dalla coda.
            runCatching { core.acceptTransfer(requestId, saveDir) }

            _queue.update { list -> list.filterNot { it.id == requestId } }
            notifier.dismissRequest(requestId)
        }
    }

    fun reject(requestId: String) {
        scope.launch {
            runCatching { core.rejectTransfer(requestId) }
            _queue.update { list -> list.filterNot { it.id == requestId } }
            notifier.dismissRequest(requestId)
        }
    }
}
