package app.droplink.android.data

import android.content.Context
import android.content.SharedPreferences
import android.os.Build
import dagger.hilt.android.qualifiers.ApplicationContext
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import javax.inject.Inject
import javax.inject.Singleton

data class DeviceNamePrefs(
    val displayName: String,
    val confirmed: Boolean,
    val dontShowAgain: Boolean,
)

/**
 * Persiste il display name annunciato in mDNS + i flag "primo setup".
 *
 * Sheet auto-prompt allo startup: visibile finché non `confirmed` o
 * `dontShowAgain`. Il nome resta sempre modificabile da Impostazioni.
 */
@Singleton
class DeviceNameRepository @Inject constructor(
    @ApplicationContext context: Context,
) {
    private val prefs: SharedPreferences =
        context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    private val defaultName: String = (Build.MODEL ?: "Android").trim().ifEmpty { "Android" }

    private val _state = MutableStateFlow(load())
    val state: StateFlow<DeviceNamePrefs> = _state.asStateFlow()

    /** Nome corrente (sync), default `Build.MODEL` se non ancora salvato. */
    val currentDisplayName: String
        get() = _state.value.displayName

    /** True quando lo sheet di setup deve apparire allo startup. */
    val shouldPromptOnStartup: Boolean
        get() = with(_state.value) { !confirmed && !dontShowAgain }

    /**
     * L'utente ha confermato un nome dal sheet (manuale da Settings o auto-prompt).
     * `dontShowAgain` opzionale: se true, lo sheet non riapparirà più allo startup.
     */
    fun confirmName(name: String, dontShowAgain: Boolean = false) {
        val sanitized = name.trim().ifEmpty { defaultName }
        prefs.edit()
            .putString(KEY_NAME, sanitized)
            .putBoolean(KEY_CONFIRMED, true)
            .putBoolean(KEY_DONT_SHOW, dontShowAgain || _state.value.dontShowAgain)
            .apply()
        _state.value = load()
    }

    /** Dismiss permanente: niente nome custom ma niente più prompt. */
    fun dismissForever() {
        prefs.edit().putBoolean(KEY_DONT_SHOW, true).apply()
        _state.value = load()
    }

    private fun load(): DeviceNamePrefs = DeviceNamePrefs(
        displayName = prefs.getString(KEY_NAME, null)?.trim()?.ifEmpty { null } ?: defaultName,
        confirmed = prefs.getBoolean(KEY_CONFIRMED, false),
        dontShowAgain = prefs.getBoolean(KEY_DONT_SHOW, false),
    )

    private companion object {
        const val PREFS_NAME = "droplink_device"
        const val KEY_NAME = "display_name"
        const val KEY_CONFIRMED = "name_confirmed"
        const val KEY_DONT_SHOW = "name_dont_show_again"
    }
}
