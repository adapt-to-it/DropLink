package app.droplink.android.ui.screens.share

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.droplink.android.data.ActiveShareRepository
import app.droplink.android.data.ApIsolationState
import app.droplink.android.data.NetworkInfoProvider
import app.droplink.android.data.NetworkStatusRepository
import app.droplink.android.data.PasswordRepository
import app.droplink.android.data.PeerRepository
import app.droplink.android.data.RemoteShare
import app.droplink.android.data.SharePublisher
import app.droplink.corebridge.CoreBridge
import app.droplink.corebridge.PeerInfo
import app.droplink.corebridge.ShareResult
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import javax.inject.Inject

data class SelectedFile(val name: String, val sizeBytes: Long, val uri: String)

data class ShareUiState(
    val selectedFile: SelectedFile? = null,
    val shareResult: ShareResult? = null,
    val passwordEnabled: Boolean = false,
    val password: String = "",
    val peers: List<PeerInfo> = emptyList(),
    val sending: Boolean = false,
    val ssid: String? = null,
    val lanIp: String? = null,
    val remoteConnected: Boolean = false,
    val remote: RemoteShare? = null,
    val remoteError: String? = null,
    val apIsolation: ApIsolationState = ApIsolationState(),

    /** Password obbligatoria e vuota (evento share_password_state.locked): invio link/codice bloccato. */
    val passwordRequired: Boolean = false,
)

@HiltViewModel
class ShareViewModel @Inject constructor(
    private val core: CoreBridge,
    peerRepo: PeerRepository,
    networkInfo: NetworkInfoProvider,
    networkStatus: NetworkStatusRepository,
    private val passwordRepo: PasswordRepository,
    private val activeShare: ActiveShareRepository,
    private val publisher: SharePublisher,
) : ViewModel() {

    private val _state = MutableStateFlow(ShareUiState())
    val state: StateFlow<ShareUiState> = _state.asStateFlow()

    init {
        viewModelScope.launch {
            activeShare.state.collect { active ->
                _state.update {
                    it.copy(
                        selectedFile = active?.file,
                        shareResult = active?.result,
                        remote = active?.remote,
                        remoteConnected = active?.remotePhase == "active",
                        remoteError = active?.remoteError,
                    )
                }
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
            networkStatus.apIsolation.collect { ap ->
                _state.update { it.copy(apIsolation = ap) }
            }
        }
        viewModelScope.launch {
            passwordRepo.state.collect { pwd ->
                _state.update { it.copy(passwordEnabled = pwd.enabled, password = pwd.value) }
            }
        }
        viewModelScope.launch {
            core.passwordLocked.collect { locked ->
                _state.update { it.copy(passwordRequired = locked) }
            }
        }
    }

    /**
     * Cablato dal tap della FilePreviewCard quando l'utente seleziona un file
     * direttamente da qui (non passando dalla Home). Stessa logica di
     * `HomeViewModel.onFilesPicked`: chain `shareFile + shareRemote`.
     */
    fun onFilesPicked(file: SelectedFile) {
        viewModelScope.launch { publisher.publish(file) }
    }

    fun setPasswordEnabled(on: Boolean) {
        passwordRepo.setEnabled(on)
        // TODO(core-wiring): se on, applicare a core.updateConfig
    }

    fun setPassword(value: String) {
        passwordRepo.setValue(value)
    }

    fun sendTo(peerId: String, onStarted: (transferId: String) -> Unit) {
        // TODO(core-wiring): core.send_transfer_request(peer, ...) → transferId,
        // poi navigate a TransferProgress
        _state.update { it.copy(sending = true) }
        onStarted("tx-mock-$peerId")
    }
}
