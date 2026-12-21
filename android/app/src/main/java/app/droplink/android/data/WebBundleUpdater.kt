package app.droplink.android.data

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.util.Log
import app.droplink.corebridge.CoreBridge
import dagger.hilt.android.qualifiers.ApplicationContext
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import javax.inject.Inject
import javax.inject.Singleton

/**
 * Trigger Android dell'updater del web bundle (WIN-04). La logica
 * manifest/download/hash/unzip/atomic-swap vive nel core Rust
 * (`droplink_web_update_check_and_apply`, PR #97): qui restano solo
 * il pre-check di connettività (NET_CAPABILITY_VALIDATED) e il
 * dispatch su Dispatchers.IO (la chiamata è bloccante fino a ~35s).
 *
 * `installDir` = `filesDir` — la base dir che contiene `web-override/`,
 * la stessa di `DROPLINK_DATA_DIR` (vedi `CoreLifecycleManager.runBoot`).
 * Il nuovo bundle viene servito al PROSSIMO avvio via
 * `resolve_web_assets_dir()`.
 *
 * Fire-and-forget: gli errori sono loggati, mai propagati.
 */
@Singleton
class WebBundleUpdater @Inject constructor(
    @ApplicationContext private val ctx: Context,
    private val core: CoreBridge,
) {

    suspend fun checkAndApply() = withContext(Dispatchers.IO) {
        if (!hasInternet()) {
            Log.i(TAG, "skip: no internet")
            return@withContext
        }
        runCatching {
            val raw = core.webUpdateCheckAndApply(ctx.filesDir.absolutePath)
            val o = JSONObject(raw)
            if (o.optBoolean("ok")) {
                if (o.optBoolean("updated")) {
                    Log.i(TAG, "applied ${o.optString("version_from")} → ${o.optString("version_to")} — serving on next launch")
                } else {
                    Log.i(TAG, "up-to-date version=${o.optString("version_to")}")
                }
            } else {
                Log.w(TAG, "update failed: ${o.optString("code")} — ${o.optString("message")}")
            }
        }.onFailure { e ->
            Log.w(TAG, "update failed: ${e.message}")
        }
        Unit
    }

    private fun hasInternet(): Boolean {
        val cm = ctx.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
            ?: return false
        val net = cm.activeNetwork ?: return false
        val caps = cm.getNetworkCapabilities(net) ?: return false
        return caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) &&
            caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)
    }

    companion object {
        private const val TAG = "WebBundleUpdater"
    }
}
