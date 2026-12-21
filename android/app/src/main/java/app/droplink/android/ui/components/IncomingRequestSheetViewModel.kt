package app.droplink.android.ui.components

import androidx.lifecycle.ViewModel
import app.droplink.android.data.IncomingRequestRepository
import app.droplink.corebridge.TransferRequest
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.StateFlow
import javax.inject.Inject

@HiltViewModel
class IncomingRequestSheetViewModel @Inject constructor(
    private val repo: IncomingRequestRepository,
) : ViewModel() {
    val first: StateFlow<TransferRequest?> = repo.first

    fun accept(id: String) = repo.accept(id)
    fun reject(id: String) = repo.reject(id)
}
