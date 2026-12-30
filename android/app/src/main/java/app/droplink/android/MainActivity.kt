package app.droplink.android

import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.core.splashscreen.SplashScreen.Companion.installSplashScreen
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import app.droplink.android.data.ClipboardRepository
import app.droplink.android.data.CoreLifecycleManager
import app.droplink.android.data.PendingShareIntentRepository
import app.droplink.android.navigation.DropLinkNavHost
import app.droplink.android.ui.components.IncomingRequestSheetHost
import app.droplink.android.ui.theme.DLTheme
import app.droplink.android.util.PermissionsManager
import dagger.hilt.android.AndroidEntryPoint
import java.lang.ref.WeakReference
import javax.inject.Inject

@AndroidEntryPoint
class MainActivity : ComponentActivity() {

    @Inject lateinit var coreLifecycle: CoreLifecycleManager
    @Inject lateinit var pendingShareIntent: PendingShareIntentRepository
    @Inject lateinit var clipboard: ClipboardRepository

    private lateinit var permissionsManager: PermissionsManager

    override fun onCreate(savedInstanceState: Bundle?) {
        // Registra ActivityResultContracts PRIMA di super.onCreate / setContent.
        permissionsManager = PermissionsManager(this)
        currentInstance = WeakReference(this)

        var composeReady = false
        installSplashScreen().setKeepOnScreenCondition { !composeReady }
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()

        coreLifecycle.setActivityProvider { currentInstance?.get() }
        coreLifecycle.boot()

        // Cold start dallo share sheet o da un link: estrai gli URI PRIMA di setContent così
        // che il NavRouter li veda al primo collect.
        handleShareIntent(intent)

        setContent {
            DropLinkRoot()
            composeReady = true
        }
    }

    override fun onStart() {
        super.onStart()
        clipboard.pull()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        // Warm start: l'app è già aperta e l'utente la sceglie dallo share
        // sheet. `singleTask`-like behaviour non è configurato nel manifest,
        // ma se in futuro lo diventa, qui catturiamo l'evento.
        setIntent(intent)
        handleShareIntent(intent)
    }

    private fun handleShareIntent(intent: Intent?) {
        if (intent == null) return
        val action = intent.action ?: return
        if (action == Intent.ACTION_VIEW) {
            pendingShareIntent.receiveLink.value = intent.dataString
            return
        }
        if (action != Intent.ACTION_SEND && action != Intent.ACTION_SEND_MULTIPLE) return
        val uris: List<Uri> = when (action) {
            Intent.ACTION_SEND -> {
                val u = getParcelableExtraCompat<Uri>(intent, Intent.EXTRA_STREAM)
                if (u != null) listOf(u) else emptyList()
            }
            Intent.ACTION_SEND_MULTIPLE -> {
                getParcelableArrayListExtraCompat<Uri>(intent, Intent.EXTRA_STREAM) ?: emptyList()
            }
            else -> emptyList()
        }
        if (uris.isNotEmpty()) pendingShareIntent.submit(uris)
    }

    @Suppress("DEPRECATION", "UNCHECKED_CAST")
    private inline fun <reified T : android.os.Parcelable> getParcelableExtraCompat(
        intent: Intent,
        name: String,
    ): T? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        intent.getParcelableExtra(name, T::class.java)
    } else {
        intent.getParcelableExtra(name) as? T
    }

    @Suppress("DEPRECATION")
    private inline fun <reified T : android.os.Parcelable> getParcelableArrayListExtraCompat(
        intent: Intent,
        name: String,
    ): ArrayList<T>? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        intent.getParcelableArrayListExtra(name, T::class.java)
    } else {
        intent.getParcelableArrayListExtra(name)
    }

    override fun onDestroy() {
        if (currentInstance?.get() === this) currentInstance = null
        super.onDestroy()
    }

    companion object {
        @Volatile
        private var currentInstance: WeakReference<MainActivity>? = null

        fun currentPermissionsManager(): PermissionsManager? =
            currentInstance?.get()?.permissionsManager
    }
}

@Composable
private fun DropLinkRoot() {
    DLTheme {
        Surface(modifier = Modifier.fillMaxSize()) {
            DropLinkNavHost()
            // Sheet globale: appare sopra qualsiasi schermata quando arriva
            // un `transfer_request` dal core.
            IncomingRequestSheetHost()
        }
    }
}
