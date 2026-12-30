package app.droplink.android.clipboard

import android.os.Bundle
import androidx.activity.ComponentActivity
import app.droplink.android.data.ClipboardRepository
import app.droplink.android.data.CoreLifecycleManager
import dagger.hilt.android.AndroidEntryPoint
import javax.inject.Inject

/**
 * Invio degli appunti di sistema, aperto dal riquadro rapido.
 *
 * Attività trasparente e senza cronologia: Android consente la lettura degli
 * appunti solo con la finestra in primo piano, quindi l'invio parte da
 * [onWindowFocusChanged] e l'attività si chiude subito dopo.
 */
@AndroidEntryPoint
class ClipboardSendActivity : ComponentActivity() {

    @Inject lateinit var coreLifecycle: CoreLifecycleManager
    @Inject lateinit var clipboardRepo: ClipboardRepository

    private var sent = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        coreLifecycle.boot()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (!hasFocus || sent) return
        sent = true
        clipboardRepo.sendFromClipboard()
        finish()
    }
}
