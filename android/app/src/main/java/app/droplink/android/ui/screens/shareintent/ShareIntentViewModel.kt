package app.droplink.android.ui.screens.shareintent

import android.net.Uri
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.droplink.android.data.OutgoingRequestRepository
import app.droplink.android.data.PeerRepository
import app.droplink.android.data.PendingShareIntentRepository
import app.droplink.android.data.SharePublisher
import app.droplink.corebridge.NsdDiscoveryManager
import app.droplink.corebridge.PeerInfo
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import javax.inject.Inject

data class ShareIntentUiState(
    /** Numero di item (file/cartelle) ricevuti dallo share sheet. */
    val itemCount: Int = 0,
    val peers: List<PeerInfo> = emptyList(),
    /** True una volta che un'azione (share diretto o invio peer) è partita —
     *  blocca doppi tap. */
    val dispatched: Boolean = false,
)

/**
 * ViewModel della schermata-ponte mostrata quando l'app è aperta da
 * `Intent.ACTION_SEND[_MULTIPLE]`. Espone due rotte:
 *  - **Condividi direttamente** ([shareDirectly]): pubblica i file e prosegue
 *    nel flusso `ShareScreen` (LAN/remote, QR, codice).
 *  - **Invia a un peer** ([sendToPeer]): pubblica i file e invia subito la
 *    transfer request al peer scelto, senza chiedere di riselezionare i file.
 *
 * Gli URI dell'intent restano nel [PendingShareIntentRepository] finché una
 * delle due azioni non li consuma — così rotazioni dello schermo non perdono
 * il payload.
 */
@HiltViewModel
class ShareIntentViewModel @Inject constructor(
    private val pendingShareIntent: PendingShareIntentRepository,
    private val publisher: SharePublisher,
    private val outgoing: OutgoingRequestRepository,
    private val nsd: NsdDiscoveryManager,
    peerRepo: PeerRepository,
) : ViewModel() {

    private val _state = MutableStateFlow(
        ShareIntentUiState(itemCount = pendingShareIntent.peek()?.size ?: 0),
    )
    val state: StateFlow<ShareIntentUiState> = _state.asStateFlow()

    init {
        viewModelScope.launch {
            peerRepo.peers.collect { ps ->
                _state.value = _state.value.copy(peers = ps)
            }
        }
    }

    fun rescanPeers() = nsd.forceRescan()

    /**
     * "Condividi direttamente": consuma gli URI, avvia la pubblicazione
     * (LAN + remote) e segnala al chiamante di navigare a `ShareScreen`. La
     * pubblicazione gira in background — `ShareScreen` mostrerà il file appena
     * `ActiveShareRepository` è popolato.
     */
    fun shareDirectly(onNavigate: () -> Unit) {
        val uris = pendingShareIntent.consume() ?: return
        if (_state.value.dispatched) return
        _state.value = _state.value.copy(dispatched = true)
        // bgScope singleton: la pubblicazione sopravvive alla distruzione di
        // questo ViewModel quando navighiamo via da ShareIntentScreen.
        publisher.publishInBackground(uris)
        onNavigate()
    }

    /**
     * "Invia a peer": consuma gli URI, apre la WaitingScreen in fase PREPARING
     * e delega a [SharePublisher.publishAndSendToPeer] — che gira nel suo scope
     * **singleton**, così la pubblicazione + invio non vengono cancellati
     * quando questa schermata (e quindi questo ViewModel) viene rimossa dal
     * backstack durante la nav alla WaitingScreen.
     */
    fun sendToPeer(peer: PeerInfo, onWaiting: () -> Unit) {
        val uris = pendingShareIntent.consume() ?: return
        if (_state.value.dispatched) return
        _state.value = _state.value.copy(dispatched = true)
        outgoing.startPreparing(peer)
        onWaiting()
        publisher.publishAndSendToPeer(uris, peer)
    }
}
