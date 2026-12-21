package app.droplink.android.ui.screens.compression

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.droplink.android.data.PreparingRepository
import app.droplink.android.data.PreparingState
import app.droplink.corebridge.CoreBridge
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import javax.inject.Inject

@HiltViewModel
class PreparingViewModel @Inject constructor(
    private val core: CoreBridge,
    private val repo: PreparingRepository,
) : ViewModel() {

    val state: StateFlow<PreparingState> = repo.state

    fun cancel() {
        viewModelScope.launch {
            // Annulla compressione lato core (no-op se non attiva).
            runCatching { core.cancelCompression() }
            repo.reset()
        }
    }
}
