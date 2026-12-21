package app.droplink.android.data

import android.content.Context
import android.net.Uri
import app.droplink.android.ui.screens.share.SelectedFile
import app.droplink.android.util.FileResolver
import app.droplink.corebridge.CoreBridge
import app.droplink.corebridge.CoreEvent
import app.droplink.corebridge.PeerInfo
import app.droplink.corebridge.ShareResult
import dagger.hilt.android.qualifiers.ApplicationContext
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.job
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import javax.inject.Inject
import javax.inject.Singleton

/**
 * Coordina il chain di pubblicazione di un file: registra in `core.shareFile`
 * (URL LAN), poi pubblica via `core.shareRemote` (codice 6 cifre + URL pubblico
 * via relay iroh). Aggiorna [ActiveShareRepository] step-by-step così tutte le
 * UI (Home, Share, Nearby) riflettono lo stato in modo reattivo.
 *
 * Il client remoto iroh parte lazy al primo publish;
 * `share_remote` può comunque fallire nei primi istanti post-start —
 * applichiamo un retry breve con backoff.
 */
@Singleton
class SharePublisher @Inject constructor(
    @ApplicationContext private val ctx: Context,
    private val core: CoreBridge,
    private val repo: ActiveShareRepository,
    private val preparing: PreparingRepository,
    private val outgoing: OutgoingRequestRepository,
    private val deviceName: DeviceNameRepository,
    private val cacheCleaner: CacheCleaner,
) {

    /**
     * Scope per i task asincroni del publisher (es. `share_remote` che gira
     * in parallelo). Singleton come `SharePublisher`, no cancellation a livello
     * di chiamata: il job è fire-and-forget e si auto-completa quando il
     * remote risponde o esaurisce i retry.
     */
    private val bgScope = kotlinx.coroutines.CoroutineScope(
        kotlinx.coroutines.SupervisorJob() + kotlinx.coroutines.Dispatchers.IO,
    )

    /** Preparazione in corso e relativo share remoto: [clear] li annulla. */
    @Volatile private var publishJob: Job? = null
    @Volatile private var remoteJob: Job? = null

    /**
     * Risolve uno o più URI dal picker → file locale (copia o zip), aggiornando
     * `PreparingRepository` per la UI di preparazione, e poi chiama [publish].
     * Sicuro da lanciare in `viewModelScope`: tutto IO è dispatchato.
     *
     * Ritorna `true` se la preparazione è andata a buon fine (l'UI può navigare
     * via la `LaunchedEffect` su `state.completed` della PreparingScreen).
     *
     * Se [clear] annulla la preparazione, lancia `CancellationException`: il
     * chiamante non prosegue con l'invio.
     */
    suspend fun resolveAndPublish(uris: List<Uri>): Boolean {
        if (uris.isEmpty()) return false
        // Sincrono rispetto al chiamante: la PreparingScreen non deve vedere
        // `completed`/`error` rimasti dalla condivisione precedente.
        preparing.beginCopying(fileName = "", totalBytes = 0L, fileCount = uris.size)
        return try {
            // Scope proprio: `clear()` annulla questo job, non il chiamante.
            coroutineScope {
                val job = coroutineContext.job
                publishJob?.cancel()
                publishJob = job
                withContext(Dispatchers.IO) {
                    // Caso fast-path: un solo URI che NON è una cartella → copia singola
                    // e publish diretto (nessuno zip). `resolveSendUris` farebbe lo
                    // stesso ma senza la progress fine byte-by-byte di `copySingle`.
                    if (uris.size == 1 && !isDirectoryUri(uris.first())) {
                        val selected = copySingle(uris.first(), job) ?: return@withContext false
                        preparing.completeCopying()
                        publish(selected)
                    } else {
                        publishMulti(uris, job)
                    }
                    true
                }
            }
        } catch (e: CancellationException) {
            throw e
        } catch (t: Throwable) {
            preparing.failCopying(t.message ?: "Errore preparazione")
            false
        }
    }

    /**
     * Pubblica gli [uris] nel [bgScope] **singleton** (LAN + remote, senza
     * invio a peer). Usato da "Condividi direttamente": la `ShareScreen` legge
     * lo stato da [ActiveShareRepository], quindi la pubblicazione deve poter
     * sopravvivere alla distruzione del ViewModel che l'ha avviata.
     */
    fun publishInBackground(uris: List<Uri>) {
        bgScope.launch { resolveAndPublish(uris) }
    }

    /**
     * Pubblica gli [uris] e, appena lo share è registrato lato core, invia la
     * transfer request a [peer]. Gira interamente nel [bgScope] **singleton**:
     * sopravvive alla distruzione del ViewModel chiamante (es. quando la
     * `ShareIntentScreen` viene rimossa dal backstack durante la nav alla
     * `WaitingScreen`). Senza questo, la coroutine verrebbe cancellata a metà e
     * il waiting resterebbe bloccato in PREPARING per sempre.
     *
     * Il caller deve aver già chiamato `outgoing.startPreparing(peer)` e
     * navigato alla WaitingScreen — qui ci limitiamo a far avanzare lo stato.
     */
    fun publishAndSendToPeer(uris: List<Uri>, peer: PeerInfo) {
        bgScope.launch {
            if (!resolveAndPublish(uris)) {
                outgoing.clear()
                return@launch
            }
            // Aspetta che `ActiveShare.result` sia popolato con uno shareId
            // valido (= shareFile lato core riuscito). Se la pubblicazione
            // fallisce non arriva mai → il timeout chiude il waiting.
            val ready = withTimeoutOrNull(60_000) {
                repo.state
                    .filter { it?.result != null && it.result.shareId.isNotEmpty() }
                    .first()
            }
            if (ready == null) {
                outgoing.clear()
                return@launch
            }
            sendActiveShareTo(peer)
        }
    }

    /** Costruisce il payload JSON dallo share attivo e invia la request. */
    private suspend fun sendActiveShareTo(peer: PeerInfo) {
        val active = repo.state.value ?: run {
            outgoing.clear()
            return
        }
        val files = JSONArray().apply {
            put(JSONObject().apply {
                put("name", active.file.name)
                put("size", active.file.sizeBytes)
                put("mime", active.mime)
                active.result?.shareId?.let { put("file_id", it) }
            })
        }.toString()
        // Fasi ed esito li decide il core (PeerSendState): qui si chiude solo se la chiamata fallisce.
        runCatching {
            core.peerSendStart(
                peerIp = peer.ip,
                peerPort = peer.port,
                filesJson = files,
                senderName = deviceName.currentDisplayName,
                peerName = peer.displayName,
            )
        }.onFailure { outgoing.clear() }
    }

    /** True se l'URI punta a una cartella (tree URI o document directory). */
    private fun isDirectoryUri(uri: Uri): Boolean = runCatching {
        if (android.provider.DocumentsContract.isTreeUri(uri)) return@runCatching true
        if (!android.provider.DocumentsContract.isDocumentUri(ctx, uri)) return@runCatching false
        val docId = android.provider.DocumentsContract.getDocumentId(uri)
        ctx.contentResolver.query(
            uri,
            arrayOf(android.provider.DocumentsContract.Document.COLUMN_MIME_TYPE),
            null, null, null,
        )?.use { c ->
            c.moveToFirst() &&
                c.getString(0) == android.provider.DocumentsContract.Document.MIME_TYPE_DIR
        } ?: false
    }.getOrDefault(false)

    /** [job] è la preparazione corrente: se viene annullata, la copia si ferma al chunk successivo. */
    private fun copySingle(uri: Uri, job: Job): SelectedFile? {
        return FileResolver.resolveToFile(
            context = ctx,
            uri = uri,
            onStart = { name, size -> preparing.beginCopying(name, size) },
            onProgress = { copied, total ->
                job.ensureActive()
                preparing.updateCopying(copied, total)
            },
        ) ?: run {
            if (job.isActive) preparing.failCopying("Impossibile leggere il file")
            null
        }
    }

    /**
     * Multi-file / cartelle: 2 fasi.
     *  1. **Copy** ciascun URI in `cacheDir/share/` (Kotlin). I file semplici
     *     vengono copiati diretti; le cartelle (tree URI) sono ricostruite con
     *     la loro gerarchia su disco da `FileResolver.resolveSendUris`.
     *     Necessario perché i `content://` non sono path filesystem accessibili
     *     dal core Rust. Progress riportato come "X di N item".
     *  2. **Zip via core**: `core.shareFiles(paths, archiveName)` → il core
     *     comprime in Rust (espandendo ricorsivamente le directory passate ed
     *     preservandone la struttura) ed emette `compression_progress`
     *     real-time, già ascoltati da [PreparingRepository]. Quando arriva
     *     `compression_completed` riceviamo il path dello zip + share URL.
     */
    private suspend fun publishMulti(uris: List<Uri>, job: Job) {
        // Fase 1: copia/espansione delle sorgenti (file + cartelle).
        preparing.beginCopying(fileName = "Copia file...", totalBytes = 0L, fileCount = uris.size)
        val resolvedFiles = FileResolver.resolveSendUris(
            context = ctx,
            uris = uris,
            onItem = { idx, total, name ->
                job.ensureActive()
                preparing.updateFileIndex(idx, total, name)
            },
            onProgress = { _, _ -> job.ensureActive() },
        )
        job.ensureActive()
        if (resolvedFiles.isEmpty()) {
            preparing.failCopying("Nessun file leggibile da condividere")
            return
        }
        val paths = resolvedFiles.map { it.absolutePath }

        // Fase 2: zip lato core. La completion arriverà via evento
        // `compression_completed` (PreparingRepository la marca completed=true).
        val archiveName = "DropLink_${SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(Date())}"
        val res = core.shareFiles(paths, archiveName)
        if (res.isFailure) {
            preparing.failCopying(res.exceptionOrNull()?.message ?: "Compressione fallita")
            return
        }

        // Aspettiamo `compression_completed` (timeout di sicurezza 5 min).
        // L'evento popola anche `preparing.completed=true` → la UI naviga via
        // LaunchedEffect su `state.completed`.
        val zip = withTimeoutOrNull(5 * 60_000L) {
            core.events
                .first { it is CoreEvent.CompressionCompleted || it is CoreEvent.CompressionFailed }
                .let { ev ->
                    when (ev) {
                        is CoreEvent.CompressionCompleted -> ev
                        is CoreEvent.CompressionFailed -> {
                            preparing.failCopying(ev.error.ifEmpty { "Compressione fallita" })
                            null
                        }
                        else -> null
                    }
                }
        }
        if (zip == null || zip.outputPath.isBlank()) {
            if (preparing.state.value.error == null) {
                preparing.failCopying("Compressione fallita")
            }
            return
        }

        // Registra il file zip come ActiveShare e prosegue col remote (codice).
        // La dimensione arriva dall'evento: su disco c'è solo il file scratch
        // dell'archivio virtuale, e il peer scarica i byte che dichiariamo.
        val zipFile = File(zip.outputPath)
        val selected = SelectedFile(
            name = zipFile.name,
            sizeBytes = zip.sizeBytes,
            uri = zipFile.absolutePath,
        )
        repo.set(ActiveShare(file = selected, mime = "application/zip"))
        // shareFiles ha già registrato il file lato core (file_id+url). Recuperiamo
        // i metadati LAN e poi pubblichiamo via remote per ottenere il codice.
        // shareFile è idempotente — rifarlo non costa, ed è coerente col single-file flow.
        val res2 = core.shareFile(selected.uri).getOrNull()
        repo.setResult(res2 ?: ShareResult(shareId = "", localUrl = "", code = null, passwordSet = false))
        launchRemotePublish()
    }

    suspend fun publish(file: SelectedFile) {
        currentCoroutineContext().ensureActive()
        val t0 = android.os.SystemClock.elapsedRealtime()
        // Single-share invariant: prima di pubblicare un nuovo file, scarico
        // tutto quello che era condiviso prima (LAN + remote). Allineato a iOS
        // dove `selectedFileURL` viene riassegnato e il core sostituisce
        // l'unico slot share.
        runCatching { core.stopAllSharing() }
        val t1 = android.os.SystemClock.elapsedRealtime()

        repo.set(ActiveShare(file = file, mime = guessMimeForName(file.name)))
        val t2 = android.os.SystemClock.elapsedRealtime()

        val res = core.shareFile(file.uri).getOrNull()
        val t3 = android.os.SystemClock.elapsedRealtime()
        repo.setResult(res)

        android.util.Log.i(
            "SharePublisher",
            "publish timing: stopAll=${t1 - t0}ms set=${t2 - t1}ms shareFile=${t3 - t2}ms (file=${file.name} ${file.sizeBytes}B path=${file.uri})",
        )

        launchRemotePublish()
    }

    /**
     * Remote publish in background: serve solo per ottenere il codice
     * 6-cifre + URL pubblico (share remoto). Per il send-direct LAN non
     * serve, e fare il polling con backoff (fino a 6.5s) BLOCCA la chain
     * se il caller aspetta `publish` per inviare la request. Gira su uno
     * scope separato così la `publish` ritorna subito dopo `shareFile` e il
     * sender può partire.
     */
    private fun launchRemotePublish() {
        remoteJob?.cancel()
        remoteJob = bgScope.launch {
            core.remoteShareStart()
        }
    }

    /**
     * Reset completo: annulla la preparazione in corso, ferma il core (LAN e
     * remoto) e svuota la UI repo.
     * Chiamato al ritorno in Home (vedi NavHost) e dopo Transfer Completed/Failed.
     * Idempotente: no-op se non c'è nulla da pulire.
     */
    suspend fun clear() {
        val hadShare = publishJob != null || repo.state.value != null
        publishJob?.cancel()
        publishJob = null
        remoteJob?.cancel()
        // Prima del core: la sessione che stopAllSharing chiude trova già la condivisione vuota.
        repo.clear()
        runCatching { core.cancelCompression() }
        runCatching { core.stopAllSharing() }
        if (!hadShare) return
        cacheCleaner.cleanShareDir()
        // Come `stopSharing` su iOS: senza questo lo share resta registrato al relay.
        core.stopRemote()
    }
}
