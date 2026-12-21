package app.droplink.android.data

import app.droplink.android.ui.screens.share.SelectedFile
import app.droplink.corebridge.CoreBridge
import app.droplink.corebridge.CoreEvent
import app.droplink.corebridge.ShareResult
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import javax.inject.Inject
import javax.inject.Singleton

/**
 * Risultato della pubblicazione via remote (iroh + relay): contiene il codice
 * 6 cifre e il link da condividere, così come lo dà il core.
 */
data class RemoteShare(
    val code: String,
    val shareUrl: String,
)

data class ActiveShare(
    val file: SelectedFile,
    val mime: String,
    val result: ShareResult? = null,
    val remote: RemoteShare? = null,
    /** Fase remota (`remote_share_state.phase`), null se il core non ha ancora emesso stati. */
    val remotePhase: String? = null,
    /** Codice errore remote (`remote_share_state` in `error`), null se assente. */
    val remoteError: String? = null,
)

/** Mime guess da estensione, condiviso tra Home e Share VM. */
fun guessMimeForName(name: String): String = when (name.substringAfterLast('.', "").lowercase()) {
    "jpg", "jpeg" -> "image/jpeg"
    "png" -> "image/png"
    "gif" -> "image/gif"
    "webp" -> "image/webp"
    "heic", "heif" -> "image/heic"
    "mp4" -> "video/mp4"
    "mov" -> "video/quicktime"
    "pdf" -> "application/pdf"
    "zip" -> "application/zip"
    "txt" -> "text/plain"
    else -> "application/octet-stream"
}

/**
 * Stato dello share attivo, condiviso tra Home (Nearby send) e Share screen.
 *
 * Quando l'utente seleziona un file in Share screen, lo Share VM aggiorna qui;
 * il Home VM legge questo flow per abilitare il send diretto a peer.
 */
@Singleton
class ActiveShareRepository @Inject constructor(core: CoreBridge) {
    private val _state = MutableStateFlow<ActiveShare?>(null)
    val state: StateFlow<ActiveShare?> = _state.asStateFlow()

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    init {
        // Fase e codice remoti arrivano da remote_share_state: il core decide la fase,
        // qui la esponiamo. In reconnecting e lost il codice resta valido e non si tocca.
        scope.launch {
            core.events.collect { e ->
                if (e is CoreEvent.RemoteShareState) {
                    setRemotePhase(e.phase)
                    when (e.phase) {
                        "active" -> {
                            val code = e.code
                            val url = e.url
                            if (code != null && url != null) setRemote(code, url)
                        }
                        "off" -> setRemoteError(null)
                        "error" -> setRemoteError(e.error ?: "connection")
                    }
                }
            }
        }
    }

    fun set(active: ActiveShare?) { _state.value = active }
    fun setResult(result: ShareResult?) {
        _state.value = _state.value?.copy(result = result)
    }
    fun setRemote(code: String, url: String) {
        _state.update { cur -> cur?.copy(remote = RemoteShare(code = code, shareUrl = url), remoteError = null) }
    }

    private fun setRemotePhase(phase: String) {
        _state.update { cur -> cur?.copy(remotePhase = phase) }
    }

    /** Stato remote non attivo: rimuove il codice e registra il codice errore (null = off). */
    private fun setRemoteError(error: String?) {
        _state.update { cur -> cur?.copy(remote = null, remoteError = error) }
    }

    /** Cancella lo share attivo (UI side). Il caller chiama anche
     *  `core.stopAllSharing()` per allineare il core (vedi [SharePublisher.clear]). */
    fun clear() { _state.value = null }
}
