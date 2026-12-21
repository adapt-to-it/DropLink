package app.droplink.android.ui.screens.waiting

import androidx.lifecycle.ViewModel
import app.droplink.android.data.OutgoingRequestRepository
import app.droplink.android.data.WaitingState
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.StateFlow
import javax.inject.Inject

@HiltViewModel
class WaitingViewModel @Inject constructor(
    private val outgoing: OutgoingRequestRepository,
) : ViewModel() {

    val state: StateFlow<WaitingState?> = outgoing.state

    fun cancel() = outgoing.cancel()
}
