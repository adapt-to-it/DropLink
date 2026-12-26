package app.droplink.android.ui.screens.splash

import androidx.annotation.StringRes
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.droplink.android.data.BootProgress
import app.droplink.android.data.CoreLifecycleManager
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import it.adaptit.droplink.R
import javax.inject.Inject

data class SplashStep(val id: String, @StringRes val label: Int, val done: Boolean = false)

data class SplashUiState(
    val steps: List<SplashStep> = listOf(
        SplashStep("cert", R.string.splash_cert),
        SplashStep("perms", R.string.splash_perms),
        SplashStep("settings", R.string.button_settings),
        SplashStep("server", R.string.splash_server),
        SplashStep("radio", R.string.splash_radio),
        SplashStep("events", R.string.splash_events),
        SplashStep("search", R.string.splash_search),
        SplashStep("keyboard", R.string.splash_keyboard),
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
