package app.droplink.android.data

import app.droplink.corebridge.CoreBridge
import app.droplink.corebridge.CoreEvent
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import javax.inject.Inject
import javax.inject.Singleton

/** Ultimo verdetto AP isolation del core (evento `ap_isolation_changed`). */
data class ApIsolationState(
    val isolated: Boolean = false,
    val confidence: String = "low",
    val suggestRemote: Boolean = false,
) {
    /** Warning forte solo con confidence high/medium: Isolated/Low (rule 8) è troppo rumoroso. */
    val showWarning: Boolean get() = isolated && !confidence.equals("low", ignoreCase = true)
}

/**
 * Tiene l'ultimo verdetto AP isolation emesso dal core. Eager-wired in
 * CoreLifecycleManager (come PeerRepository) per non perdere l'evento
 * `initial_boot` emesso prima che le ViewModel si sottoscrivano.
 */
@Singleton
class NetworkStatusRepository @Inject constructor(core: CoreBridge) {

    private val _apIsolation = MutableStateFlow(ApIsolationState())
    val apIsolation: StateFlow<ApIsolationState> = _apIsolation.asStateFlow()

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    init {
        scope.launch {
            core.events.collect { e ->
                if (e is CoreEvent.ApIsolationChanged) {
                    _apIsolation.value = ApIsolationState(
                        isolated = e.status.equals("isolated", ignoreCase = true),
                        confidence = e.confidence,
                        suggestRemote = e.suggestRemote,
                    )
                }
            }
        }
    }
}
