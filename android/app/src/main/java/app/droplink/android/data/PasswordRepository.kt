package app.droplink.android.data

import android.content.Context
import android.content.SharedPreferences
import dagger.hilt.android.qualifiers.ApplicationContext
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import javax.inject.Inject
import javax.inject.Singleton

data class PasswordState(
    val enabled: Boolean = false,
    val value: String = "",
)

/**
 * Stato della "password di trasferimento" condiviso tra Home, Share, Settings.
 *
 * Persistito in SharedPreferences così sopravvive a kill/restart processo.
 * Quando `enabled == true && value.isBlank()` la UI deve bloccare gli invii
 * non-direct (Share link/codice) e la ricezione, consentendo solo il flusso
 * peer-to-peer diretto (LAN tap su peer Nearby).
 */
@Singleton
class PasswordRepository @Inject constructor(
    @ApplicationContext context: Context,
) {

    private val prefs: SharedPreferences =
        context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    private val _state = MutableStateFlow(load())
    val state: StateFlow<PasswordState> = _state.asStateFlow()

    /** True quando la password è obbligatoria ma non ancora valorizzata. */
    val isMissingValueWhileRequired: Boolean
        get() = with(_state.value) { enabled && value.isBlank() }

    fun setEnabled(on: Boolean) {
        if (_state.value.enabled == on) return
        prefs.edit().putBoolean(KEY_ENABLED, on).apply()
        _state.value = _state.value.copy(enabled = on)
    }

    fun setValue(value: String) {
        if (_state.value.value == value) return
        prefs.edit().putString(KEY_VALUE, value).apply()
        _state.value = _state.value.copy(value = value)
    }

    /** Set atomico (toggle ON + valore in un colpo solo, evita stati intermedi). */
    fun set(enabled: Boolean, value: String) {
        prefs.edit()
            .putBoolean(KEY_ENABLED, enabled)
            .putString(KEY_VALUE, value)
            .apply()
        _state.value = PasswordState(enabled = enabled, value = value)
    }

    private fun load(): PasswordState = PasswordState(
        enabled = prefs.getBoolean(KEY_ENABLED, false),
        value = prefs.getString(KEY_VALUE, "") ?: "",
    )

    private companion object {
        const val PREFS_NAME = "droplink_password"
        const val KEY_ENABLED = "enabled"
        const val KEY_VALUE = "value"
    }
}
