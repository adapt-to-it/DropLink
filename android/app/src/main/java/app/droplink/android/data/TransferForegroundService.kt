package app.droplink.android.data

import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import dagger.hilt.android.AndroidEntryPoint
import javax.inject.Inject

/**
 * Foreground service `dataSync` attivo SOLO durante i trasferimenti (AND-02):
 * impedisce al cached-app freezer / doze di congelare il processo (e quindi
 * transfer QUIC + heartbeat HTTP) quando l'app va in background con un
 * trasferimento in corso.
 *
 * Lifecycle pilotato da [TransferRouter], speculare al `service_lifecycle`
 * del core: start sul primo `TransferStarted`, stop (via `stopService`, con
 * grace 2s per i transfer back-to-back) quando il registry si svuota.
 *
 * La notifica del service È la progress notification di [TransferNotifier]
 * (stesso channel/id): gli update di `showProgress` la aggiornano in-place,
 * `stopForeground(STOP_FOREGROUND_REMOVE)` la rimuove a fine transfer.
 */
@AndroidEntryPoint
class TransferForegroundService : Service() {

    @Inject lateinit var notifier: TransferNotifier
    @Inject lateinit var transferRepository: TransferRepository

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val transferId = intent?.getStringExtra(EXTRA_TRANSFER_ID).orEmpty()
        // Il TransferRepository è eager-wired sugli stessi eventi: alla partenza
        // del service il TransferInfo mergiato è (quasi sempre) già in mappa.
        val transfer = transferRepository.active.value[transferId]
            ?: transferRepository.active.value.values.firstOrNull()
        val (id, notification) = notifier.foregroundNotification(transfer, transferId)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(id, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        } else {
            startForeground(id, notification)
        }
        return START_NOT_STICKY
    }

    /**
     * Android 14+: i FGS dataSync hanno un budget (~6h cumulative/24h). Allo
     * scadere il sistema chiama onTimeout: stop pulito invece di crash
     * (targetSdk 35 lancia altrimenti ForegroundServiceDidNotStopInTimeException).
     */
    override fun onTimeout(startId: Int) {
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    override fun onDestroy() {
        stopForeground(STOP_FOREGROUND_REMOVE)
        super.onDestroy()
    }

    companion object {
        const val EXTRA_TRANSFER_ID = "transfer_id"
    }
}
