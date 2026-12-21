package app.droplink.android.ui.screens.splash

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.droplink.android.data.BootProgress
import app.droplink.android.data.CoreLifecycleManager
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import javax.inject.Inject

data class SplashStep(val id: String, val label: String, val done: Boolean = false)

data class SplashUiState(
    val steps: List<SplashStep> = listOf(
        SplashStep("cert", "Certificato di sicurezza"),
        SplashStep("perms", "Permessi"),
        SplashStep("settings", "Impostazioni"),
        SplashStep("server", "Server avviato"),
        SplashStep("radio", "Annuncio sulla rete"),
        SplashStep("events", "Collegamento eventi"),
        SplashStep("search", "Ricerca dispositivi"),
        SplashStep("keyboard", "Preparazione tastiera"),
    ),
    val complete: Boolean = false,
)

@HiltViewModel
class SplashViewModel @Inject constructor(
    coreLifecycle: CoreLifecycleManager,
) : ViewModel() {

    val state: StateFlow<SplashUiState> = coreLifecycle.progress
        .map { it.toSplashState() }
        .stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), SplashUiState())
}

private fun BootProgress.toSplashState(): SplashUiState {
    val map = mapOf(
        "cert" to cert,
        "perms" to perms,
        "settings" to settings,
        "server" to server,
        "radio" to radio,
        "events" to events,
        "search" to search,
        "keyboard" to keyboard,
    )
    return SplashUiState(
        steps = SplashUiState().steps.map { s -> s.copy(done = map[s.id] == true) },
        complete = complete,
    )
}
