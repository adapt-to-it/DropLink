package app.droplink.android.data

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import dagger.hilt.android.AndroidEntryPoint
import it.adaptit.droplink.BuildConfig
import javax.inject.Inject

/**
 * Riceve i tap sui bottoni "Accetta" / "Rifiuta" delle notifiche
 * [TransferNotifier]. Inoltra la decisione a [IncomingRequestRepository] —
 * stessa coda usata dal sheet in app, quindi UI e notifica restano coerenti.
 */
@AndroidEntryPoint
class TransferActionReceiver : BroadcastReceiver() {

    @Inject lateinit var incoming: IncomingRequestRepository
    @Inject lateinit var notifier: TransferNotifier

    override fun onReceive(context: Context, intent: Intent) {
        val requestId = intent.getStringExtra(EXTRA_REQUEST_ID) ?: return
        when (intent.action) {
            ACTION_ACCEPT -> incoming.accept(requestId)
            ACTION_REJECT -> incoming.reject(requestId)
        }
        notifier.dismissRequest(requestId)
    }

    companion object {
        val ACTION_ACCEPT = "${BuildConfig.APPLICATION_ID}.action.TRANSFER_ACCEPT"
        val ACTION_REJECT = "${BuildConfig.APPLICATION_ID}.action.TRANSFER_REJECT"
        const val EXTRA_REQUEST_ID = "request_id"
    }
}
