package app.droplink.android.data

import android.app.AppOpsManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.os.Build
import android.os.Process
import android.os.SystemClock
import android.util.Log
import android.widget.Toast
import androidx.annotation.StringRes
import androidx.core.content.FileProvider
import app.droplink.corebridge.CoreBridge
import app.droplink.corebridge.CoreEvent
import dagger.hilt.android.qualifiers.ApplicationContext
import it.adaptit.droplink.R
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import javax.inject.Inject
import javax.inject.Singleton

/** Dispositivo abbinato, dallo stato del core (@stato). */
data class ClipboardDevice(
    val id: String,
    val name: String,
    val enabled: Boolean,
)

/** Vicino non ancora abbinato. */
data class ClipboardNearby(
    val ip: String,
    val port: Int,
    val name: String,
)

/** Abbinamento in corso: codice da confermare sul dispositivo remoto. */
data class ClipboardPairing(
    val code: String,
    val name: String,
)

/** Stato degli appunti condivisi, come restituito dal core. */
data class ClipboardState(
    val enabled: Boolean,
    val pairing: ClipboardPairing?,
    val devices: List<ClipboardDevice>,
    val nearby: List<ClipboardNearby>,
)

/**
 * Appunti condivisi tra dispositivi DropLink.
 *
 * Ogni comando al core restituisce lo stato, che viene pubblicato in [state].
 * Il contenuto degli appunti non viene mai scritto nei log.
 */
@Singleton
class ClipboardRepository @Inject constructor(
    @ApplicationContext private val context: Context,
    private val core: CoreBridge,
) {

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val clipboard = context.getSystemService(ClipboardManager::class.java)
    private val dir: File = File(context.cacheDir, DIR_NAME)

    private val _state = MutableStateFlow<ClipboardState?>(null)
    val state: StateFlow<ClipboardState?> = _state.asStateFlow()

    private val _pair = MutableStateFlow<CoreEvent.ClipboardPairState?>(null)
    val pair: StateFlow<CoreEvent.ClipboardPairState?> = _pair.asStateFlow()

    private var started = false

    /** Vero dopo `listen`: prima il core non è pronto e i comandi aspettano (riquadro rapido ad app chiusa). */
    private val ready = MutableStateFlow(false)

    /**
     * Avvia l'ascolto degli appunti in arrivo: svuota la cartella di ricezione,
     * raccoglie gli eventi del core e richiede lo stato. Chiamata una sola volta.
     */
    fun start() {
        if (started) return
        started = true
        dir.deleteRecursively()
        dir.mkdirs()
        scope.launch {
            core.events.collect { onEvent(it) }
        }
        scope.launch {
            core.clipboard(JSONObject().put("cmd", "listen").put("dir", dir.absolutePath))
            ready.value = true
        }
    }

    /** Copia ricevuta in background dove il sistema vieta la scrittura (MIUI), con l'ora di arrivo. */
    @Volatile private var pending: Pair<ClipData, Long>? = null

    /**
     * App aperta: scrive la copia in attesa, poi chiede l'ultima ai dispositivi.
     * Non va chiamata dal riquadro rapido: coprirebbe ciò che l'utente sta inviando.
     */
    fun pull() {
        scope.launch {
            ready.first { it }
            pending?.let { (clip, at) ->
                pending = null
                if (SystemClock.elapsedRealtime() - at < PENDING_MS) setPrimary(clip)
            }
            run(JSONObject().put("cmd", "pull"))
        }
    }

    fun setEnabled(on: Boolean) = command(JSONObject().put("cmd", "enable").put("on", on))

    fun setDeviceEnabled(id: String, on: Boolean) =
        command(JSONObject().put("cmd", "device").put("id", id).put("on", on))

    fun unpair(id: String) = command(JSONObject().put("cmd", "unpair").put("id", id))

    fun setPairing(on: Boolean) = command(JSONObject().put("cmd", "pairing").put("on", on))

    fun pairWith(ip: String, port: Int) =
        command(JSONObject().put("cmd", "pair").put("ip", ip).put("port", port))

    fun answer(on: Boolean) = command(JSONObject().put("cmd", "answer").put("on", on))

    /** Riprova l'abbinamento dopo un errore: azzera l'esito e riattiva la modalità abbinamento. */
    fun retryPairing() {
        _pair.value = null
        setPairing(true)
    }

    /**
     * Invia il contenuto degli appunti di sistema.
     * La lettura di ClipData e dell'URI è sincrona: il permesso sull'URI scade quando
     * l'attività che lo riceve si chiude. Codifica e invio avvengono in background.
     */
    fun sendFromClipboard() {
        pending = null
        val clip = clipboard?.primaryClip
        if (clip == null || clip.itemCount == 0) {
            sendFailed()
            return
        }
        if (clip.description.extras?.getBoolean(EXTRA_SENSITIVE) == true) {
            sendFailed()
            return
        }
        val item = clip.getItemAt(0)
        val uri = item.uri
        if (uri != null && clip.description.hasMimeType("image/*")) {
            val bytes = runCatching {
                context.contentResolver.openInputStream(uri)?.use { it.readBytes() }
            }.onFailure { Log.w(TAG, "lettura immagine non riuscita: ${it.javaClass.simpleName}") }
                .getOrNull()
            if (bytes == null || bytes.isEmpty()) {
                sendFailed()
                return
            }
            scope.launch { sendImage(bytes) }
            return
        }
        val text = item.coerceToText(context)?.toString()
        if (text.isNullOrBlank()) {
            sendFailed()
            return
        }
        command(JSONObject().put("cmd", "send").put("text", text))
    }

    private suspend fun sendImage(bytes: ByteArray) {
        val png = withContext(Dispatchers.IO) {
            val bitmap = BitmapFactory.decodeByteArray(bytes, 0, bytes.size) ?: return@withContext null
            try {
                ByteArrayOutputStream().use { out ->
                    if (bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)) out.toByteArray() else null
                }
            } finally {
                bitmap.recycle()
            }
        }
        if (png == null) {
            toast(R.string.clip_send_failed)
            return
        }
        ready.first { it } // start() svuota la cartella
        withContext(Dispatchers.IO) {
            File(dir, "send-${System.currentTimeMillis()}.png").also { it.writeBytes(png) }
        }.let { file ->
            run(JSONObject().put("cmd", "send").put("path", file.absolutePath))
        }
    }

    private fun sendFailed() {
        scope.launch { toast(R.string.clip_send_failed) }
    }

    private fun command(request: JSONObject) {
        scope.launch { run(request) }
    }

    private suspend fun run(request: JSONObject) {
        ready.first { it }
        runCatching { core.clipboard(request) }
            .onSuccess { _state.value = it.toClipboardState() }
            .onFailure { Log.w(TAG, "comando appunti non riuscito: ${it.javaClass.simpleName}") }
    }

    private suspend fun onEvent(event: CoreEvent) {
        when (event) {
            is CoreEvent.ClipboardPairState -> {
                _pair.value = event
                if (event.phase == PHASE_DONE) command(JSONObject().put("cmd", "state"))
            }
            is CoreEvent.ClipboardReceived -> receive(event)
            is CoreEvent.ClipboardSent ->
                toast(if (event.ok) R.string.clip_sent else R.string.clip_send_failed)
            is CoreEvent.PeerAdded,
            is CoreEvent.PeerRemoved,
            is CoreEvent.PeerUpdated -> command(JSONObject().put("cmd", "state"))
            else -> Unit
        }
    }

    private suspend fun receive(event: CoreEvent.ClipboardReceived) {
        val file = File(event.path)
        // Il percorso arriva dal core: accettiamo solo file dentro la cartella di ricezione.
        if (!file.canonicalPath.startsWith(dir.canonicalPath + File.separator)) {
            Log.w(TAG, "percorso di ricezione fuori dalla cartella")
            return
        }
        when (event.kind) {
            KIND_TEXT -> {
                val text = withContext(Dispatchers.IO) {
                    runCatching { file.readText() }.getOrNull().also { file.delete() }
                } ?: return
                setPrimary(ClipData.newPlainText(LABEL, text))
            }
            KIND_PNG -> {
                withContext(Dispatchers.IO) {
                    dir.listFiles()?.forEach { other ->
                        if (other != file && other.extension == "png") other.delete()
                    }
                }
                val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file)
                setPrimary(ClipData.newUri(context.contentResolver, LABEL, uri))
            }
            else -> return
        }
    }

    /** Se manca il permesso, `setPrimaryClip` non fa nulla e non dà errore: va chiesto prima. */
    private fun canWrite(): Boolean =
        Build.VERSION.SDK_INT < Build.VERSION_CODES.Q ||
            context.getSystemService(AppOpsManager::class.java).unsafeCheckOpNoThrow(
                "android:write_clipboard", Process.myUid(), context.packageName,
            ) == AppOpsManager.MODE_ALLOWED

    private suspend fun setPrimary(clip: ClipData) {
        if (!canWrite()) {
            pending = clip to SystemClock.elapsedRealtime()
            return
        }
        pending = null
        withContext(Dispatchers.Main) {
            try {
                clipboard?.setPrimaryClip(clip)
                if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
                    Toast.makeText(context, R.string.clip_copied, Toast.LENGTH_SHORT).show()
                }
            } catch (e: Exception) {
                Log.w(TAG, "setPrimaryClip non riuscito: ${e.javaClass.simpleName}")
            }
        }
    }

    private suspend fun toast(@StringRes id: Int) {
        withContext(Dispatchers.Main) {
            Toast.makeText(context, id, Toast.LENGTH_SHORT).show()
        }
    }

    private fun JSONObject.toClipboardState(): ClipboardState {
        val pairingJson = optJSONObject("pairing")
        val devices = optJSONArray("devices")?.let { array ->
            (0 until array.length()).mapNotNull { i ->
                array.optJSONObject(i)?.let { d ->
                    ClipboardDevice(
                        id = d.optString("id"),
                        name = d.optString("name"),
                        enabled = d.optBoolean("enabled"),
                    )
                }
            }
        }.orEmpty()
        val nearby = optJSONArray("nearby")?.let { array ->
            (0 until array.length()).mapNotNull { i ->
                array.optJSONObject(i)?.let { n ->
                    ClipboardNearby(
                        ip = n.optString("ip"),
                        port = n.optInt("port"),
                        name = n.optString("name"),
                    )
                }
            }
        }.orEmpty()
        return ClipboardState(
            enabled = optBoolean("enabled"),
            pairing = pairingJson?.let {
                ClipboardPairing(code = it.optString("code"), name = it.optString("name"))
            },
            devices = devices,
            nearby = nearby,
        )
    }

    private companion object {
        const val TAG = "ClipboardRepository"
        const val DIR_NAME = "clipboard"
        const val PENDING_MS = 120_000L // come il limite di `pull` nel core
        const val LABEL = "DropLink"
        const val EXTRA_SENSITIVE = "android.content.extra.IS_SENSITIVE"
        const val PHASE_DONE = "done"
        const val KIND_TEXT = "text"
        const val KIND_PNG = "png"
    }
}
