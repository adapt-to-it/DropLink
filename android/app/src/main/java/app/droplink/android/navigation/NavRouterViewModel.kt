package app.droplink.android.navigation

import android.net.Uri
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.droplink.android.data.PendingShareIntentRepository
import app.droplink.android.data.SharePublisher
import app.droplink.android.data.TransferNavEvent
import app.droplink.android.data.TransferRouter
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import javax.inject.Inject

/**
 * ViewModel a livello NavHost: espone gli eventi di routing dal core e
 * fornisce l'hook per resettare lo share quando l'utente torna in Home.
 *
 * Vive per tutta la durata del NavHost (single-instance, scoped al
 * `MainActivity`); separato dai VM per-screen perché deve sopravvivere alle
 * navigazioni e essere accessibile da `LaunchedEffect`-globali.
 */
@HiltViewModel
class NavRouterViewModel @Inject constructor(
    transferRouter: TransferRouter,
    private val publisher: SharePublisher,
    private val pendingShareIntent: PendingShareIntentRepository,
) : ViewModel() {

    val transferEvents: Flow<TransferNavEvent> = transferRouter.events

    /**
     * URI in attesa da `Intent.ACTION_SEND` — popolato da `MainActivity`.
     * Il NavHost osserva questo flow e naviga a `Screen.ShareIntent` quando
     * non-null. Gli URI restano nel repository: è `ShareIntentViewModel` a
     * consumarli (`consume()`) quando l'utente sceglie un'azione.
     */
    val pendingShareUris: StateFlow<List<Uri>?> = pendingShareIntent.state

    /** Link `droplink://receive/...` in attesa: il NavHost apre Ricevi, che lo consuma. */
    val receiveLink: StateFlow<String?> = pendingShareIntent.receiveLink

    /**
     * Scarta gli URI pendenti dell'intent share. Va chiamato quando l'utente
     * lascia la `ShareIntentScreen` con il tasto indietro **senza** scegliere
     * un'azione: senza questo, il `LaunchedEffect` dell'entry Home rivedrebbe
     * `pendingShareUris != null` e ri-navigherebbe a `ShareIntentScreen` in
     * loop.
     */
    fun discardPendingShareIntent() {
        pendingShareIntent.consume()
    }

    /** Reset dello share locale (UI + core stop_all_sharing). Idempotente. */
    fun clearActiveShare() {
        viewModelScope.launch { publisher.clear() }
    }
}
