package app.droplink.android.ui.screens.settings

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.droplink.android.data.ClipboardNearby
import app.droplink.android.data.ClipboardRepository
import app.droplink.android.data.DeviceNameRepository
import app.droplink.android.data.NetworkInfoProvider
import app.droplink.android.data.PasswordRepository
import app.droplink.corebridge.CoreBridge
import app.droplink.corebridge.CoreConfig
import app.droplink.corebridge.NsdDiscoveryManager
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import javax.inject.Inject

@HiltViewModel
class SettingsViewModel @Inject constructor(
    private val core: CoreBridge,
    private val nsd: NsdDiscoveryManager,
    private val deviceName: DeviceNameRepository,
    private val passwordRepo: PasswordRepository,
    private val clipboard: ClipboardRepository,
    networkInfo: NetworkInfoProvider,
) : ViewModel() {

    private val _config = MutableStateFlow<CoreConfig?>(null)
    val config: StateFlow<CoreConfig?> = _config.asStateFlow()

    val network = networkInfo.observe()
        .stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), networkInfo.snapshot())

    private val _fingerprint = MutableStateFlow<String?>(null)
    val fingerprint: StateFlow<String?> = _fingerprint.asStateFlow()

    /** Sheet "modifica nome dispositivo". */
    private val _nameSheetVisible = MutableStateFlow(false)
    val nameSheetVisible: StateFlow<Boolean> = _nameSheetVisible.asStateFlow()

    /** Sheet "imposta password predefinita". */
    private val _passwordSheetVisible = MutableStateFlow(false)
    val passwordSheetVisible: StateFlow<Boolean> = _passwordSheetVisible.asStateFlow()

    val deviceNamePrefs = deviceName.state
    val passwordState = passwordRepo.state

    val clipboardState = clipboard.state
    val clipboardPair = clipboard.pair

    val version: String = core.version

    init {
        viewModelScope.launch { _config.value = core.getConfig() }
        viewModelScope.launch { _fingerprint.value = core.getQuicFingerprint().ifBlank { null } }
    }

    fun update(transform: (CoreConfig) -> CoreConfig) {
        val current = _config.value ?: return
        val next = transform(current)
        _config.value = next
        viewModelScope.launch {
            core.updateConfig(next)
        }
    }

    fun openNameSheet() { _nameSheetVisible.value = true }
    fun closeNameSheet() { _nameSheetVisible.value = false }

    fun confirmName(name: String, dontShowAgain: Boolean = false) {
        deviceName.confirmName(name, dontShowAgain)
        val final = deviceName.currentDisplayName
        _config.value = _config.value?.copy(displayName = final)
        viewModelScope.launch {
            runCatching {
                val cfg = core.getConfig()
                if (cfg.displayName != final) core.updateConfig(cfg.copy(displayName = final))
            }
            nsd.updateDisplayName(final)
        }
        _nameSheetVisible.value = false
    }

    // ─── Password predefinita ────────────────────────────────────

    /**
     * Toggle "Password predefinita".
     *  - ON con pwd vuota → apre sheet per inserirla; finché l'utente non
     *    conferma con un valore non vuoto, la password resta OFF.
     *  - ON con pwd già impostata → riabilita istantaneamente.
     *  - OFF → disabilita, conserva il valore (così riattivare non costringe
     *    a ridigitarla).
     */
    fun togglePassword(on: Boolean) {
        if (on) {
            if (passwordRepo.state.value.value.isBlank()) {
                _passwordSheetVisible.value = true
            } else {
                passwordRepo.setEnabled(true)
            }
        } else {
            passwordRepo.setEnabled(false)
        }
    }

    fun openPasswordSheet() { _passwordSheetVisible.value = true }
    fun closePasswordSheet() { _passwordSheetVisible.value = false }

    /**
     * Conferma password dal sheet. Se `value` non vuoto attiva e persiste,
     * altrimenti chiude senza modifiche.
     */
    fun confirmPassword(value: String) {
        val trimmed = value.trim()
        if (trimmed.isEmpty()) {
            _passwordSheetVisible.value = false
            return
        }
        passwordRepo.set(enabled = true, value = trimmed)
        _passwordSheetVisible.value = false
    }

    // ─── Appunti condivisi ───────────────────────────────────────

    fun setClipboardEnabled(on: Boolean) = clipboard.setEnabled(on)
    fun setClipboardDeviceEnabled(id: String, on: Boolean) = clipboard.setDeviceEnabled(id, on)
    fun unpairClipboardDevice(id: String) = clipboard.unpair(id)
    fun setClipboardPairing(on: Boolean) = clipboard.setPairing(on)
    fun pairClipboardWith(peer: ClipboardNearby) = clipboard.pairWith(peer.ip, peer.port)
    fun answerClipboardPair(on: Boolean) = clipboard.answer(on)
    fun retryClipboardPairing() = clipboard.retryPairing()

    // ─── Visibile sulla rete (discoverable) ──────────────────────

    /**
     * Toggle "Visibile sulla rete":
     *  - OFF → spegne mDNS register + discovery (`nsd.stop`), aggiorna
     *    `discoverable=false` in core. Il device sparisce dai peer LAN.
     *  - ON → riavvia NSD col display name corrente, aggiorna config.
     */
    fun toggleDiscoverable(on: Boolean) {
        update { it.copy(discoverable = on) }
        viewModelScope.launch {
            if (on) {
                nsd.start(displayName = deviceName.currentDisplayName, port = 8080)
            } else {
                nsd.stop()
            }
        }
    }
}
