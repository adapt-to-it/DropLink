package app.droplink.android.data

import app.droplink.corebridge.CoreBridge
import app.droplink.corebridge.CoreEvent
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import javax.inject.Inject
import javax.inject.Singleton

/**
 * Stato della fase "preparazione" pre-share. Copre due sorgenti:
 *
 * 1. **Copia URI → file locale** (Kotlin, in `FileResolver`): per file grandi
 *    selezionati dal picker (`content://...`) la copia in `cacheDir/share/`
 *    può durare diversi secondi. La UI imposta `kind=Copying`,
 *    [progress] = bytesCopied/totalBytes, [currentFile] = nome del file.
 *
 * 2. **Compressione zip multi-file** (core Rust, via eventi
 *    `compression_progress`/`compression_completed`/`compression_failed`):
 *    quando l'utente seleziona N file, `core.shareFiles(paths)` zippa lato
 *    nativo. Il subscriber qui mappa gli eventi push.
 *
 * UI consumer: `PreparingScreen`. La nav avviene dal pick callback (Home/Share)
 * via `Screen.Compression`.
 */
data class PreparingState(
    val active: Boolean = false,
    val title: String = "Preparando il file",
    val currentFile: String = "",
    val progress: Float = 0f, // 0..1
    val processed: Int = 0,
    val total: Int = 0,
    val error: String? = null,
    val completed: Boolean = false,
)

@Singleton
class PreparingRepository @Inject constructor(
    core: CoreBridge,
) {
    private val _state = MutableStateFlow(PreparingState())
    val state: StateFlow<PreparingState> = _state.asStateFlow()

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    init {
        scope.launch {
            core.events.collect { e ->
                when (e) {
                    is CoreEvent.CompressionProgress -> _state.value = PreparingState(
                        active = true,
                        title = "Preparando il file",
                        currentFile = e.currentFile,
                        progress = e.percent.coerceIn(0f, 1f),
                        processed = e.processed,
                        total = e.total,
                    )
                    is CoreEvent.CompressionCompleted -> {
                        _state.value = _state.value.copy(
                            progress = 1f,
                            completed = true,
                            active = false,
                        )
                    }
                    is CoreEvent.CompressionFailed -> {
                        _state.value = _state.value.copy(
                            active = false,
                            error = e.error.ifEmpty { "Compressione fallita" },
                        )
                    }
                    else -> Unit
                }
            }
        }
    }

    /** Inizia la fase di copia (Kotlin-side, file picker → cacheDir). */
    fun beginCopying(fileName: String, totalBytes: Long, fileCount: Int = 1) {
        _state.value = PreparingState(
            active = true,
            title = "Preparando il file",
            currentFile = fileName,
            progress = 0f,
            processed = 0,
            total = fileCount,
        )
    }

    /** Aggiorna il progress della copia. `bytes` è cumulativo, `total` può essere 0 se sconosciuto. */
    fun updateCopying(bytes: Long, total: Long, currentFile: String? = null) {
        val pct = if (total > 0) (bytes.toFloat() / total).coerceIn(0f, 1f) else 0f
        _state.value = _state.value.copy(
            progress = pct,
            currentFile = currentFile ?: _state.value.currentFile,
        )
    }

    /** Aggiorna l'avanzamento per blocchi multi-file (idx-based). */
    fun updateFileIndex(index: Int, total: Int, currentFile: String) {
        _state.value = _state.value.copy(
            processed = index,
            total = total,
            currentFile = currentFile,
            progress = if (total > 0) (index.toFloat() / total).coerceIn(0f, 1f) else 0f,
        )
    }

    fun completeCopying() {
        _state.value = _state.value.copy(progress = 1f, completed = true, active = false)
    }

    fun failCopying(reason: String) {
        _state.value = _state.value.copy(active = false, error = reason)
    }

    /** Reset (chiamato quando l'utente lascia la screen, naviga a Share o annulla). */
    fun reset() {
        _state.value = PreparingState()
    }
}
