package app.droplink.android.ui.screens.home

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.droplink.android.data.ActiveShare
import app.droplink.android.data.ActiveShareRepository
import app.droplink.android.data.DeviceNameRepository
import app.droplink.android.data.NetworkInfoProvider
import app.droplink.android.data.NetworkStatusRepository
import app.droplink.android.data.OutgoingRequestRepository
import app.droplink.android.data.PasswordRepository
import app.droplink.android.data.PeerRepository
import app.droplink.android.data.SharePublisher
import app.droplink.android.ui.screens.share.SelectedFile
import app.droplink.corebridge.CoreBridge
import app.droplink.corebridge.NsdDiscoveryManager
import app.droplink.corebridge.PeerInfo
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONArray
import org.json.JSONObject
import javax.inject.Inject


data class HomeUiState(
    val onlineCount: Int,
    val peers: List<PeerInfo>,
    val totalReceivedBytes: Long = 0L,
    val totalReceivedFiles: Int = 0,
    val ssid: String? = null,
    val lanIp: String? = null,
    val passwordEnabled: Boolean = false,
    val password: String = "",
    val activeShare: ActiveShare? = null,
    /** Verdetto AP isolation con confidence high/medium: hint nell'empty state peer. */
    val apIsolated: Boolean = false,
)

@HiltViewModel
class HomeViewModel @Inject constructor(
    peerRepo: PeerRepository,
    networkInfo: NetworkInfoProvider,
    networkStatus: NetworkStatusRepository,
    private val passwordRepo: PasswordRepository,
    private val activeShareRepo: ActiveShareRepository,
    private val core: CoreBridge,
    private val publisher: SharePublisher,
    private val nsd: NsdDiscoveryManager,
    private val outgoing: OutgoingRequestRepository,
    private val deviceName: DeviceNameRepository,
) : ViewModel() {

    /** Stato persistente del nome dispositivo + flag prompt iniziale. */
    val deviceNamePrefs = deviceName.state

    /** True solo al primo avvio finché l'utente non conferma o sceglie "non mostrare più". */
    val shouldPromptDeviceName: Boolean get() = deviceName.shouldPromptOnStartup

    fun confirmDeviceName(name: String, dontShowAgain: Boolean) {
        deviceName.confirmName(name, dontShowAgain)
        applyDisplayName(deviceName.currentDisplayName)
    }

    fun dismissDeviceNamePromptForever() {
        deviceName.dismissForever()
    }

    private fun applyDisplayName(name: String) {
        viewModelScope.launch {
            runCatching {
                val cfg = core.getConfig()
                if (cfg.displayName != name) core.updateConfig(cfg.copy(displayName = name))
            }
            nsd.updateDisplayName(name)
        }
    }

    /** User-triggered tap su "SCAN" della card peer: forza re-discover + re-announce. */
    fun rescanPeers() {
        nsd.forceRescan()
    }

    val state: StateFlow<HomeUiState> = combine(
        peerRepo.peers,
        networkInfo.observe(),
        passwordRepo.state,
        activeShareRepo.state,
        networkStatus.apIsolation,
    ) { peers, net, pwd, active, ap ->
        HomeUiState(
            onlineCount = peers.count { it.online },
            peers = peers,
            // TODO(core-wiring): calcolare da SettingsRepository / Room db locale storia
            totalReceivedFiles = 14,
            totalReceivedBytes = 1_240_000_000L,
            ssid = net.ssid,
            lanIp = net.lanIp,
            passwordEnabled = pwd.enabled,
            password = pwd.value,
            activeShare = active,
            apIsolated = ap.showWarning,
        )
    }.stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), HomeUiState(0, emptyList()))

    fun setPasswordEnabled(on: Boolean) = passwordRepo.setEnabled(on)
    fun setPassword(value: String) = passwordRepo.setValue(value)

    /**
     * Peer target di un send "diretto" iniziato dalla card Nearby quando NON
     * c'era ancora uno share attivo: l'utente sceglie il file dal sheet
     * sorgenti, e quando l'`ActiveShare` ha `result` (= core ha registrato lo
     * share) inviamo automaticamente la transfer request a questo peer.
     *
     * Null = nessun send pending (flusso normale: file scelto → Share screen).
     */
    private val _pendingTargetPeer = MutableStateFlow<PeerInfo?>(null)
    val pendingTargetPeer: StateFlow<PeerInfo?> = _pendingTargetPeer.asStateFlow()

    /** Apre lo sheet sorgenti per inviare a un peer specifico. */
    fun requestSendTo(peer: PeerInfo) {
        _pendingTargetPeer.value = peer
    }

    /** Chiude lo sheet sorgenti (dismiss/back) senza inviare. */
    fun cancelPendingTarget() {
        _pendingTargetPeer.value = null
    }

    /**
     * Cablato dai pulsanti File / Foto / Scatta dell'hero (e ora anche dal
     * sheet "Invia a peer"). Pubblica il file e — se è in corso un send a un
     * peer specifico — inoltra la request appena lo share ha `result`.
     */
    fun onFilesPicked(file: SelectedFile) {
        val peer = takePendingTarget()
        viewModelScope.launch {
            publisher.publish(file)
            if (peer != null) sendWhenPublished(peer)
        }
    }

    /**
     * Per pick multi-URI dal picker (file/foto): avvia la preparazione (copy
     * o zip) lato app. Se c'è un `pendingTargetPeer`, la WaitingScreen viene
     * aperta subito (in fase PREPARING) e la send parte appena lo share è
     * registrato — niente nav a PreparingScreen in questo flow.
     */
    fun onUrisPicked(uris: List<android.net.Uri>) {
        val peer = takePendingTarget()
        viewModelScope.launch {
            val published = publisher.resolveAndPublish(uris)
            if (peer == null) return@launch
            if (published) sendWhenPublished(peer) else outgoing.clear()
        }
    }

    /**
     * Consuma il peer target alla scelta del file: un annullamento successivo
     * non lascia un invio pendente che la scelta seguente erediterebbe.
     */
    private fun takePendingTarget(): PeerInfo? {
        val peer = _pendingTargetPeer.value
        _pendingTargetPeer.value = null
        if (peer != null) outgoing.startPreparing(peer)
        return peer
    }

    private suspend fun sendWhenPublished(peer: PeerInfo) {
        // Aspetta che `ActiveShare.result` sia popolato (= shareFile lato core
        // completato). Timeout-less: se la pubblicazione fallisce non c'è mai
        // un result, ma in quel caso `outgoing.clear()` libera il waiting.
        val ok = withTimeoutOrNull(30_000) {
            activeShareRepo.state
                .filter { it?.result != null && it.result.shareId.isNotEmpty() }
                .first()
        }
        if (ok == null) {
            outgoing.clear()
            return
        }
        sendActiveShareTo(peer) { /* no-op: già in WaitingScreen */ }
    }

    /**
     * Manda i file dello share attivo ad un peer LAN.
     *
     * Flow: chiama `core.peerSendStart`, segnala alla UI di navigare alla
     * schermata di attesa. Lo stato del waiting e il routing successivo (a
     * progress su accept, a failed su reject/timeout) arrivano via eventi
     * `peer_send_state` del core.
     *
     * Ritorna `false` se non c'è uno share attivo (caller apre ShareScreen).
     */
    fun sendActiveShareTo(peer: PeerInfo, onWaiting: () -> Unit): Boolean {
        val active = activeShareRepo.state.value ?: return false
        val files = JSONArray().apply {
            put(JSONObject().apply {
                put("name", active.file.name)
                put("size", active.file.sizeBytes)
                put("mime", active.mime)
                active.result?.shareId?.let { put("file_id", it) }
            })
        }.toString()
        val sender = deviceName.currentDisplayName
        // Naviga subito al waiting per dare feedback istantaneo all'utente;
        // se il send fallisce, OutgoingRequestRepository.clear() lo svuota e
        // WaitingScreen fa pop a Home automaticamente.
        viewModelScope.launch {
            runCatching {
                core.peerSendStart(
                    peerIp = peer.ip,
                    peerPort = peer.port,
                    filesJson = files,
                    senderName = sender,
                    peerName = peer.displayName,
                )
            }.onFailure { outgoing.clear() }
        }
        onWaiting()
        return true
    }
}
