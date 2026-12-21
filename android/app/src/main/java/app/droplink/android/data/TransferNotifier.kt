package app.droplink.android.data

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import app.droplink.android.MainActivity
import it.adaptit.droplink.R
import app.droplink.android.ui.errorTextRes
import app.droplink.android.util.formatBytes
import app.droplink.corebridge.CoreEvent
import app.droplink.corebridge.TransferInfo
import app.droplink.corebridge.TransferRequest
import dagger.hilt.android.qualifiers.ApplicationContext
import javax.inject.Inject
import javax.inject.Singleton

/**
 * Notifiche sistema per i trasferimenti — parità funzionale con iOS:
 *
 * 1. **Transfer request**: alla ricezione di una richiesta in arrivo mostra
 *    una notifica con bottoni "Accetta" / "Rifiuta" che invocano direttamente
 *    [TransferActionReceiver]. Cancellata su accept/reject (anche da UI in app).
 *
 * 2. **Progress live**: durante un trasferimento attivo mostra una notifica
 *    ongoing con progress bar, %, file, peer e velocità — equivalente Android
 *    delle Live Activity iOS. Aggiornata in-place ad ogni `TransferProgress`,
 *    chiusa (o sostituita con una completed/failed) sui terminali.
 */
@Singleton
class TransferNotifier @Inject constructor(
    @ApplicationContext private val ctx: Context,
) {

    private val nm: NotificationManagerCompat = NotificationManagerCompat.from(ctx)

    init {
        ensureChannels()
    }

    // ─── Transfer request (incoming) ──────────────────────────────

    fun showRequest(request: TransferRequest) {
        val title = ctx.getString(
            R.string.notification_request_title_template,
            request.peerName.ifBlank { "DropLink" },
        )
        val body = if (request.files.isNotEmpty()) {
            request.files.joinToString(", ") { it.name }
        } else {
            request.fileName
        }

        val openApp = openAppIntent()
        val accept = actionPendingIntent(
            requestId = request.id,
            action = TransferActionReceiver.ACTION_ACCEPT,
        )
        val reject = actionPendingIntent(
            requestId = request.id,
            action = TransferActionReceiver.ACTION_REJECT,
        )

        val builder = NotificationCompat.Builder(ctx, CHANNEL_REQUEST)
            .setSmallIcon(R.mipmap.ic_launcher_round)
            .setContentTitle(title)
            .setContentText(body)
            .setStyle(NotificationCompat.BigTextStyle().bigText(body))
            .setContentIntent(openApp)
            .setAutoCancel(false)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setCategory(NotificationCompat.CATEGORY_MESSAGE)
            .setDefaults(NotificationCompat.DEFAULT_ALL)
            .addAction(0, ctx.getString(R.string.notification_action_reject), reject)
            .addAction(0, ctx.getString(R.string.notification_action_accept), accept)

        notifySafe(requestNotificationId(request.id), builder.build())
    }

    fun dismissRequest(requestId: String) {
        nm.cancel(requestNotificationId(requestId))
    }

    // ─── Progress (ongoing live) ──────────────────────────────────

    fun showProgress(transfer: TransferInfo) {
        notifySafe(progressNotificationId(transfer.id), buildProgress(transfer, session = null))
    }

    /** Progress live dalla session del core: percentuale e file N/M, ritmo 1 Hz. */
    fun showSession(transfer: TransferInfo, session: CoreEvent.TransferSessionState) {
        notifySafe(progressNotificationId(transfer.id), buildProgress(transfer, session))
    }

    /**
     * Notifica per `startForeground` di [TransferForegroundService]: la STESSA
     * progress notification (stesso channel/id), così gli update successivi di
     * [showProgress] la aggiornano in-place senza una seconda notifica.
     * Placeholder generico indeterminate se il transfer non è ancora nel
     * repository (race start service ↔ primo evento).
     */
    fun foregroundNotification(
        transfer: TransferInfo?,
        fallbackTransferId: String,
    ): Pair<Int, android.app.Notification> {
        if (transfer != null) {
            return progressNotificationId(transfer.id) to buildProgress(transfer, session = null)
        }
        val generic = NotificationCompat.Builder(ctx, CHANNEL_PROGRESS)
            .setSmallIcon(R.mipmap.ic_launcher_round)
            .setContentTitle(ctx.getString(R.string.notification_progress_generic))
            .setContentIntent(openAppIntent())
            .setOnlyAlertOnce(true)
            .setOngoing(true)
            .setCategory(NotificationCompat.CATEGORY_PROGRESS)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .setProgress(0, 0, true)
            .build()
        return progressNotificationId(fallbackTransferId) to generic
    }

    private fun buildProgress(
        transfer: TransferInfo,
        session: CoreEvent.TransferSessionState?,
    ): android.app.Notification {
        val totalRaw = session?.totalBytes ?: transfer.totalBytes
        val doneRaw = session?.bytes ?: transfer.transferredBytes
        val total = totalRaw.coerceAtLeast(0L)
        val done = doneRaw.coerceIn(0L, total.takeIf { it > 0 } ?: Long.MAX_VALUE)
        val pct = if (total > 0) ((done * 100.0) / total).toInt().coerceIn(0, 100) else 0

        val isUpload = transfer.direction == TransferInfo.Direction.SEND
        val title = ctx.getString(
            if (isUpload) R.string.notification_progress_upload else R.string.notification_progress_download,
        )
        val sub = "${transfer.fileName} · ${formatBytes(done)} / ${formatBytes(total)}"
        val files = if (session != null && session.filesTotal > 0) {
            " · " + ctx.getString(R.string.transfer_file_count, session.filesDone.toInt(), session.filesTotal.toInt())
        } else {
            ""
        }
        val bps = session?.speedBps ?: transfer.bytesPerSecond
        val speed = if (bps > 0) " · ${formatBytes(bps)}/s" else ""
        val body = "$pct% · $sub$files$speed"

        val builder = NotificationCompat.Builder(ctx, CHANNEL_PROGRESS)
            .setSmallIcon(R.mipmap.ic_launcher_round)
            .setContentTitle(title)
            .setContentText(body)
            .setStyle(NotificationCompat.BigTextStyle().bigText(body))
            .setContentIntent(openAppIntent())
            .setOnlyAlertOnce(true)
            .setOngoing(true)
            .setCategory(NotificationCompat.CATEGORY_PROGRESS)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .setProgress(if (total > 0) 100 else 0, pct, total <= 0)

        return builder.build()
    }

    // Completed/failed vivono su un id SEPARATO dal progress: la notifica
    // progress può essere quella del foreground service e viene rimossa da
    // stopForeground(STOP_FOREGROUND_REMOVE) — su id condiviso porterebbe
    // via anche l'esito del transfer.

    fun showCompleted(transfer: TransferInfo) {
        val isUpload = transfer.direction == TransferInfo.Direction.SEND
        val title = ctx.getString(
            if (isUpload) R.string.notification_completed_upload else R.string.notification_completed_download,
        )
        val builder = NotificationCompat.Builder(ctx, CHANNEL_PROGRESS)
            .setSmallIcon(R.mipmap.ic_launcher_round)
            .setContentTitle(title)
            .setContentText(transfer.fileName)
            .setContentIntent(openAppIntent())
            .setAutoCancel(true)
            .setOngoing(false)
            .setPriority(NotificationCompat.PRIORITY_DEFAULT)
            .setProgress(0, 0, false)

        // Cancel no-op finché il progress è la notifica FGS (la rimuove poi
        // stopForeground); pulisce subito i progress non promossi a service.
        nm.cancel(progressNotificationId(transfer.id))
        notifySafe(terminalNotificationId(transfer.id), builder.build())
    }

    fun showFailed(transferId: String, reason: String) {
        val builder = NotificationCompat.Builder(ctx, CHANNEL_PROGRESS)
            .setSmallIcon(R.mipmap.ic_launcher_round)
            .setContentTitle(ctx.getString(R.string.notification_failed_title))
            .setContentText(ctx.getString(errorTextRes(reason)))
            .setContentIntent(openAppIntent())
            .setAutoCancel(true)
            .setOngoing(false)
            .setPriority(NotificationCompat.PRIORITY_DEFAULT)
            .setProgress(0, 0, false)

        nm.cancel(progressNotificationId(transferId))
        notifySafe(terminalNotificationId(transferId), builder.build())
    }

    fun dismissProgress(transferId: String) {
        nm.cancel(progressNotificationId(transferId))
    }

    // ─── Internals ────────────────────────────────────────────────

    private fun ensureChannels() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val sysNm = ctx.getSystemService(NotificationManager::class.java) ?: return

        val request = NotificationChannel(
            CHANNEL_REQUEST,
            ctx.getString(R.string.notification_channel_request_title),
            NotificationManager.IMPORTANCE_HIGH,
        ).apply {
            description = ctx.getString(R.string.notification_channel_request_desc)
        }
        val progress = NotificationChannel(
            CHANNEL_PROGRESS,
            ctx.getString(R.string.notification_channel_progress_title),
            NotificationManager.IMPORTANCE_LOW,
        ).apply {
            description = ctx.getString(R.string.notification_channel_progress_desc)
            setShowBadge(false)
        }
        sysNm.createNotificationChannels(listOf(request, progress))
    }

    private fun openAppIntent(): PendingIntent {
        val intent = Intent(ctx, MainActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        }
        return PendingIntent.getActivity(
            ctx,
            0,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    private fun actionPendingIntent(requestId: String, action: String): PendingIntent {
        val intent = Intent(ctx, TransferActionReceiver::class.java).apply {
            this.action = action
            putExtra(TransferActionReceiver.EXTRA_REQUEST_ID, requestId)
            // Stable, request-scoped data URI: evita che intent successivi (stessa
            // action) ricicli un PendingIntent che punta a un altro requestId.
            setData(android.net.Uri.parse("droplink://request/$requestId/$action"))
        }
        return PendingIntent.getBroadcast(
            ctx,
            requestId.hashCode(),
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    private fun notifySafe(id: Int, notification: android.app.Notification) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            // Senza POST_NOTIFICATIONS la notifica non si vede comunque; evita
            // SecurityException se l'utente ha negato il runtime permission.
            val granted = ctx.checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS) ==
                android.content.pm.PackageManager.PERMISSION_GRANTED
            if (!granted) return
        }
        runCatching { nm.notify(id, notification) }
    }

    /** Hash stabile del requestId in un Int positivo. */
    private fun requestNotificationId(id: String): Int =
        REQUEST_ID_BASE + (id.hashCode() and 0x0FFFFFFF)

    private fun progressNotificationId(id: String): Int =
        PROGRESS_ID_BASE + (id.hashCode() and 0x0FFFFFFF)

    private fun terminalNotificationId(id: String): Int =
        TERMINAL_ID_BASE + (id.hashCode() and 0x0FFFFFFF)

    private companion object {
        const val CHANNEL_REQUEST = "droplink_transfer_request"
        const val CHANNEL_PROGRESS = "droplink_transfer_progress"
        // Range disgiunti per evitare collisioni tra request id e transfer id
        // (entrambi UUID stringa, hashCode può collidere).
        const val REQUEST_ID_BASE = 0x10000000
        const val PROGRESS_ID_BASE = 0x20000000
        const val TERMINAL_ID_BASE = 0x30000000
    }
}
