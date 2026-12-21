package app.droplink.android.ui.screens.transfer

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.droplink.android.data.TransferRepository
import app.droplink.corebridge.CoreBridge
import app.droplink.corebridge.TransferInfo
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import javax.inject.Inject

data class TransferProgressUi(
    val transferId: String = "",
    val fileName: String = "",
    val totalBytes: Long = 0L,
    val transferredBytes: Long = 0L,
    val bytesPerSecond: Long = 0L,
    val direction: TransferInfo.Direction = TransferInfo.Direction.SEND,
    val state: TransferInfo.TransferState = TransferInfo.TransferState.PENDING,
    val peerName: String = "",
    val network: String = "",
    /** Da `transfer_session_state`: velocità complessiva in byte/s. */
    val speedBps: Long = 0L,
    /** Da `transfer_session_state`: secondi residui, 0 = sconosciuto. */
    val etaSecs: Long = 0L,
    /** Da `transfer_session_state`: byte della sessione. L'anello li usa: una ripresa ha un transferId nuovo a 0. */
    val sessionBytes: Long = 0L,
    val sessionTotalBytes: Long = 0L,
)

@HiltViewModel
class TransferProgressViewModel @Inject constructor(
    private val core: CoreBridge,
    private val repo: TransferRepository,
) : ViewModel() {

    private val _state = MutableStateFlow(TransferProgressUi())
    val state: StateFlow<TransferProgressUi> = _state.asStateFlow()

    fun bind(transferId: String) {
        if (_state.value.transferId == transferId) return
        _state.update { it.copy(transferId = transferId) }
        viewModelScope.launch {
            repo.session.collect { s ->
                if (s == null || s.phase != "active") return@collect
                _state.update {
                    it.copy(
                        speedBps = s.speedBps, etaSecs = s.etaSecs,
                        sessionBytes = s.bytes, sessionTotalBytes = s.totalBytes,
                        network = known(s.network) ?: it.network,
                    )
                }
            }
        }
        viewModelScope.launch {
            repo.active.collect { map ->
                val t = map[transferId] ?: return@collect
                _state.update {
                    it.copy(
                        fileName = t.fileName,
                        totalBytes = t.totalBytes,
                        transferredBytes = t.transferredBytes,
                        bytesPerSecond = t.bytesPerSecond,
                        direction = t.direction,
                        state = t.state,
                        peerName = t.peerId, // il core mette `peer_name` in `peerId`
                        network = known(t.network) ?: it.network,
                    )
                }
            }
        }
    }

    fun cancel(transferId: String) {
        viewModelScope.launch { core.cancelTransfer(transferId) }
    }
}

/** La rete resta quella nota finché il nuovo id di una ripresa non la rileva ("unknown" all'avvio). */
private fun known(network: String): String? = network.takeIf { it.isNotEmpty() && it != "unknown" }
