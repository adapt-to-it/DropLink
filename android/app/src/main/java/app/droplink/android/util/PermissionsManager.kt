package app.droplink.android.util

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlin.coroutines.resume

/**
 * Helper che chiede al boot i permessi runtime rilevanti per lo splash:
 * - POST_NOTIFICATIONS (33+) per notifiche transfer/foreground service
 * - NEARBY_WIFI_DEVICES (33+) per discovery affidabile
 *
 * Pattern: il launcher va registrato in `Activity.onCreate` PRIMA di
 * `setContent`. `requestBootPermissions()` deve essere chiamato dopo che
 * l'Activity è in stato `CREATED`.
 */
class PermissionsManager(activity: ComponentActivity) {

    private var pendingContinuation: ((Map<String, Boolean>) -> Unit)? = null

    private val launcher: ActivityResultLauncher<Array<String>> =
        activity.registerForActivityResult(
            ActivityResultContracts.RequestMultiplePermissions(),
        ) { results ->
            pendingContinuation?.invoke(results)
            pendingContinuation = null
        }

    private val ctx = activity.applicationContext

    suspend fun requestBootPermissions(): Map<String, Boolean> {
        val needed = bootPermissions().filter { perm ->
            ContextCompat.checkSelfPermission(ctx, perm) != PackageManager.PERMISSION_GRANTED
        }
        if (needed.isEmpty()) return emptyMap()

        return suspendCancellableCoroutine { cont ->
            pendingContinuation = { results -> cont.resume(results) }
            cont.invokeOnCancellation { pendingContinuation = null }
            launcher.launch(needed.toTypedArray())
        }
    }

    private fun bootPermissions(): List<String> = buildList {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            add(Manifest.permission.POST_NOTIFICATIONS)
            add(Manifest.permission.NEARBY_WIFI_DEVICES)
        }
        // Su API ≤ 28 serve WRITE_EXTERNAL_STORAGE per copiare i file
        // ricevuti in Download/DropLink (legacy public dir). Su 29+
        // MediaStore non lo richiede.
        if (Build.VERSION.SDK_INT <= Build.VERSION_CODES.P) {
            add(Manifest.permission.WRITE_EXTERNAL_STORAGE)
        }
    }
}
