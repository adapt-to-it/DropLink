package app.droplink.android.data

import android.net.Uri
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import javax.inject.Inject
import javax.inject.Singleton

/**
 * Veicola gli URI provenienti da `Intent.ACTION_SEND` / `ACTION_SEND_MULTIPLE`
 * dalla `MainActivity` al NavHost, che li passa a `SharePublisher` e naviga
 * verso `ShareScreen`. Singleton perché vive oltre la prima Compose pass: se
 * l'app è cold-started dallo share sheet, il NavHost parte dallo Splash e
 * consuma l'intent solo dopo il primo recompose della Home.
 *
 * Consume-once: dopo `consume()` lo stato torna `null` così rotazioni o
 * resume dell'activity non rilanciano la stessa pubblicazione.
 */
@Singleton
class PendingShareIntentRepository @Inject constructor() {
    private val _state = MutableStateFlow<List<Uri>?>(null)
    val state: StateFlow<List<Uri>?> = _state.asStateFlow()

    /** Link `droplink://receive/...` che ha aperto l'app, così com'è. Lo consuma la schermata Ricevi. */
    val receiveLink = MutableStateFlow<String?>(null)

    fun submit(uris: List<Uri>) {
        if (uris.isEmpty()) return
        _state.value = uris
    }

    /** Legge gli URI senza svuotare lo stato (il NavHost decide quando navigare). */
    fun peek(): List<Uri>? = _state.value

    fun consume(): List<Uri>? {
        val v = _state.value ?: return null
        _state.value = null
        return v
    }
}
