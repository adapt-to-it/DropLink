package app.droplink.android.util

import android.app.Activity
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import androidx.core.content.getSystemService
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

/**
 * Pre-warm dell'IME Android: il primo EditText.requestFocus() che apre la
 * tastiera può costare 100-400ms (peggiore su MIUI/OEM custom). Eseguito a
 * fine splash per non bloccare gli step precedenti.
 *
 * Opportunistico: se l'Activity non è disponibile o IME non risponde, ritorna
 * silenziosamente senza eccezioni.
 */
object KeyboardWarmup {

    suspend fun warmup(activity: Activity?) = withContext(Dispatchers.Main) {
        if (activity == null || activity.isFinishing || activity.isDestroyed) return@withContext

        val ime = activity.getSystemService<InputMethodManager>() ?: return@withContext
        val decor = activity.window?.decorView as? ViewGroup ?: return@withContext

        val original = activity.window.attributes.softInputMode
        activity.window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_HIDDEN)

        val tf = EditText(activity).apply {
            isFocusable = true
            isFocusableInTouchMode = true
            visibility = View.INVISIBLE
        }
        decor.addView(tf, 1, 1)
        tf.requestFocus()
        runCatching { ime.showSoftInput(tf, InputMethodManager.SHOW_IMPLICIT) }
        delay(80)
        runCatching { ime.hideSoftInputFromWindow(tf.windowToken, 0) }
        decor.removeView(tf)

        activity.window.setSoftInputMode(original)
    }
}
