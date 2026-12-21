package app.droplink.android.ui.screens.transfer

import androidx.lifecycle.ViewModel
import app.droplink.android.data.TransferRepository
import app.droplink.corebridge.CoreEvent
import app.droplink.corebridge.TransferInfo
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.StateFlow
import javax.inject.Inject

/** Espone i dettagli dell'ultimo transfer completato (file name, bytes). */
@HiltViewModel
class TransferCompletedViewModel @Inject constructor(
    repo: TransferRepository,
) : ViewModel() {
    val lastCompleted: Flow<TransferInfo?> = repo.lastCompleted
    val lastReceived: StateFlow<TransferRepository.ReceivedFile?> = repo.lastReceived
    val session: StateFlow<CoreEvent.TransferSessionState?> = repo.session
}
