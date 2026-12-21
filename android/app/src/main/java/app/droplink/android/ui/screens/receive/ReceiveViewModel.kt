package app.droplink.android.ui.screens.receive

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.droplink.android.data.NetworkInfoProvider
import app.droplink.android.data.PeerRepository
import app.droplink.android.data.PendingShareIntentRepository
import app.droplink.android.ui.errorTextRes
import app.droplink.corebridge.CoreBridge
import app.droplink.corebridge.CoreEvent
import app.droplink.corebridge.PeerInfo
import dagger.hilt.android.lifecycle.HiltViewModel
import it.adaptit.droplink.R
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import javax.inject.Inject

data class ReceiveUiState(
    /** Testo del campo, così com'è: codice o link li legge il core. */
    val remoteInput: String = "",
    val peers: List<PeerInfo> = emptyList(),
    val ssid: String? = null,
    val lanIp: String? = null,
    val passwordRequired: Boolean = false,
    val resolving: Boolean = false,
    val codeError: String? = null,
    /** Lo share remoto è protetto: mostra il campo password. */
    val passwordPromptVisible: Boolean = false,
    val passwordError: String? = null,
)

@HiltViewModel
class ReceiveViewModel @Inject constructor(
    @dagger.hilt.android.qualifiers.ApplicationContext private val ctx: android.content.Context,
    private val core: CoreBridge,
    peerRepo: PeerRepository,
    networkInfo: NetworkInfoProvider,
    pendingIntent: PendingShareIntentRepository,
) : ViewModel() {

    private val _state = MutableStateFlow(ReceiveUiState())
    val state: StateFlow<ReceiveUiState> = _state.asStateFlow()

    /** Ultimo callback di navigazione: invocato quando la ricezione passa a `downloading`. */
    private var onStartedCallback: ((transferId: String) -> Unit)? = null

    init {
        viewModelScope.launch {
            pendingIntent.receiveLink.filterNotNull().collect { link ->
                pendingIntent.receiveLink.value = null
                onInputChange(link)
            }
        }
        viewModelScope.launch {
            peerRepo.peers.collect { ps ->
                _state.update { it.copy(peers = ps) }
            }
        }
        viewModelScope.launch {
            networkInfo.observe().collect { net ->
                _state.update { it.copy(ssid = net.ssid, lanIp = net.lanIp) }
            }
        }
        viewModelScope.launch {
            core.events.collect { e ->
                if (e is CoreEvent.RemoteReceiveState) onRemoteReceiveState(e)
            }
        }
        viewModelScope.launch {
            core.passwordLocked.collect { locked ->
                _state.update { it.copy(passwordRequired = locked) }
            }
        }
        // La ricezione lato core è sempre abilitata: la password obbligatoria
        // vincola solo lo share remoto (vedi passwordRequired).
        viewModelScope.launch {
            val saveDir = ctx.getExternalFilesDir(android.os.Environment.DIRECTORY_DOWNLOADS)
                ?.absolutePath ?: ctx.filesDir.absolutePath
            core.enableReceiving(saveDir)
        }
    }

    /** Il download remoto è partito: da qui lo segue (e lo annulla) la schermata di avanzamento. */
    private var downloadStarted = false

    override fun onCleared() {
        super.onCleared()
        // Uscendo dalla schermata si annulla solo la ricezione non ancora partita: l'avvio
        // del trasferimento toglie questa schermata dallo stack, e annullare lì chiudeva
        // il download dopo 0,4 s con un ritorno alla home senza messaggio (BUG-16).
        // Fire-and-forget su Dispatchers.IO senza viewModelScope (già cancellato).
        val cancel = !downloadStarted
        @OptIn(kotlinx.coroutines.DelicateCoroutinesApi::class)
        kotlinx.coroutines.GlobalScope.launch(Dispatchers.IO) {
            if (cancel) runCatching { core.remoteReceiveCancel() }
            runCatching { core.disableReceiving() }
        }
    }

    fun onInputChange(input: String) {
        _state.update {
            it.copy(remoteInput = input, codeError = null, passwordPromptVisible = false, passwordError = null)
        }
        viewModelScope.launch { core.remoteReceiveCancel() }
    }

    fun submitCode(onStarted: (transferId: String) -> Unit) {
        val input = _state.value.remoteInput
        if (input.isBlank()) return
        if (_state.value.resolving) return
        onStartedCallback = onStarted
        val saveDir = ctx.getExternalFilesDir(android.os.Environment.DIRECTORY_DOWNLOADS)
            ?.absolutePath ?: ctx.filesDir.absolutePath
        viewModelScope.launch {
            core.remoteReceiveStart(input, saveDir)
        }
    }

    /** Re-submit dal prompt password (share protetto). */
    fun submitPassword(password: String, onStarted: (transferId: String) -> Unit) {
        if (_state.value.resolving) return
        onStartedCallback = onStarted
        viewModelScope.launch {
            core.remoteReceivePassword(password)
        }
    }

    /** Applica al form lo stato di ricezione emesso dal core (`remote_receive_state`). */
    private fun onRemoteReceiveState(ev: CoreEvent.RemoteReceiveState) {
        when (ev.phase) {
            "resolving" -> {
                downloadStarted = false
                _state.update { it.copy(resolving = true, codeError = null, passwordError = null) }
            }
            "password" -> _state.update {
                it.copy(
                    resolving = false,
                    passwordPromptVisible = true,
                    passwordError = ev.error?.let { code -> ctx.getString(errorRes(code)) },
                )
            }
            "error" -> _state.update {
                it.copy(
                    resolving = false,
                    passwordPromptVisible = false,
                    codeError = ctx.getString(errorRes(ev.error ?: "invalid_response")),
                )
            }
            "downloading" -> {
                downloadStarted = true
                _state.update {
                    it.copy(resolving = false, codeError = null, passwordPromptVisible = false, passwordError = null)
                }
                val shareId = ev.shareId ?: return
                // Naviga subito: l'evento TransferStarted del core aggancerà la TransferProgress.
                onStartedCallback?.invoke("tx-pending-$shareId")
            }
        }
    }

    /** Mappa i codici stabili del contratto remote_receive su stringhe UI. */
    private fun errorRes(code: String): Int = when (code) {
        "wrong_password" -> R.string.receive_error_wrong_password
        else -> errorTextRes(code)
    }
}
