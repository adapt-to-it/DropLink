package app.droplink.android.util

import android.content.ContentResolver
import android.content.Context
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import androidx.core.content.FileProvider
import app.droplink.android.ui.screens.share.SelectedFile
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * Risolve `content://` Uri in path filesystem accessibili al core Rust.
 * Il core riceve solo path, non URI: copia/zippa il contenuto in `cacheDir`
 * sotto `share/` e ritorna `SelectedFile(name, size, path)`.
 */
object FileResolver {

    /**
     * Singolo URI → file in `cacheDir/share/<name>`.
     *
     * Strategia di copia (in ordine di preferenza):
     *  1. **`FileChannel.transferTo`** quando il provider espone un FD seekable
     *     (caso normale per file locali). Internamente chiama `sendfile(2)` →
     *     copia kernel-side zero-copy, ~3-5× più veloce di buffered I/O per
     *     file grandi.
     *  2. **Loop bufferizzato** come fallback per stream non seekable (Drive
     *     remote, virtual files, pipe).
     *
     * @param onProgress (bytesCopied, totalBytes). `totalBytes` può essere 0 se
     *  il content provider non lo riporta. Callback invocata sul thread chiamante
     *  (tipicamente `Dispatchers.IO`).
     */
    fun resolveToFile(
        context: Context,
        uri: Uri,
        onStart: ((name: String, size: Long) -> Unit)? = null,
        onProgress: ((bytesCopied: Long, totalBytes: Long) -> Unit)? = null,
    ): SelectedFile? {
        val resolver = context.contentResolver
        val (name, size) = queryMeta(resolver, uri) ?: return null
        onStart?.invoke(name, size)

        val outDir = File(context.cacheDir, "share").apply { mkdirs() }
        val safeName = sanitize(name)
        val outFile = File(outDir, safeName)

        return runCatching {
            val copiedTotal = copyUriToFile(resolver, uri, outFile, size, onProgress)
            if (copiedTotal < 0) return@runCatching null
            SelectedFile(
                name = name,
                sizeBytes = size.takeIf { it > 0 } ?: outFile.length(),
                uri = outFile.absolutePath,
            )
        }.getOrNull()
    }

    /**
     * Esegue la copia con la migliore strategia disponibile. Ritorna i bytes
     * scritti, o `-1` se la sorgente non è apribile.
     */
    private fun copyUriToFile(
        resolver: ContentResolver,
        uri: Uri,
        outFile: File,
        knownSize: Long,
        onProgress: ((Long, Long) -> Unit)?,
    ): Long {
        // Tentativo zero-copy via ParcelFileDescriptor + FileChannel.transferTo.
        // Funziona per provider che supportano FD seekable (la maggior parte
        // dei file locali). Per virtual/streaming providers `openFileDescriptor`
        // ritorna null o lancia → cadiamo nel fallback.
        val pfd: ParcelFileDescriptor? = runCatching {
            resolver.openFileDescriptor(uri, "r")
        }.getOrNull()

        if (pfd != null) {
            try {
                val total = if (knownSize > 0) knownSize else pfd.statSize.takeIf { it > 0 } ?: 0L
                FileInputStream(pfd.fileDescriptor).use { fis ->
                    FileOutputStream(outFile).use { fos ->
                        val src = fis.channel
                        val dst = fos.channel
                        var copied = 0L
                        var nextReport = 0L
                        // transferTo lavora a chunk: alcuni kernel limitano a
                        // ~2GB per call, e per supportare progress UI lo
                        // facciamo comunque iterativo.
                        val chunk = TRANSFER_CHUNK_BYTES
                        while (true) {
                            val n = src.transferTo(copied, chunk, dst)
                            if (n <= 0) break
                            copied += n
                            if (copied >= nextReport) {
                                onProgress?.invoke(copied, total)
                                nextReport = copied + REPORT_INTERVAL_BYTES
                            }
                        }
                        onProgress?.invoke(copied, total)
                        return copied
                    }
                }
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (_: Throwable) {
                // Cade nel fallback bufferizzato (es. FD pipe non seekable)
            } finally {
                runCatching { pfd.close() }
            }
        }

        // Fallback: stream classico per provider che non supportano FD diretto.
        resolver.openInputStream(uri).use { input ->
            if (input == null) return -1
            FileOutputStream(outFile).buffered().use { output ->
                val buf = ByteArray(BUFFER)
                var copied = 0L
                var nextReport = 0L
                while (true) {
                    val n = input.read(buf)
                    if (n <= 0) break
                    output.write(buf, 0, n)
                    copied += n
                    if (copied >= nextReport) {
                        onProgress?.invoke(copied, knownSize)
                        nextReport = copied + REPORT_INTERVAL_BYTES
                    }
                }
                onProgress?.invoke(copied, knownSize)
                return copied
            }
        }
        return -1
    }

    /**
     * Crea un file vuoto in `cacheDir/camera/<timestamp>.jpg` e ritorna l'Uri
     * `content://` esponibile via `FileProvider` per `ActivityResultContracts.TakePicture`.
     * Il `File` è restituito separatamente per poterlo successivamente convertire
     * in `SelectedFile` dopo che la foto è stata scritta.
     */
    fun newCameraOutput(context: Context): CameraOutput {
        val dir = File(context.cacheDir, "camera").apply { mkdirs() }
        val ts = SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(Date())
        val file = File(dir, "IMG_$ts.jpg")
        // Crea il file vuoto: TakePicture richiede un path scrivibile.
        runCatching { file.createNewFile() }
        val authority = context.packageName + ".fileprovider"
        val uri = FileProvider.getUriForFile(context, authority, file)
        return CameraOutput(file = file, uri = uri)
    }

    /** Wrap del file scattato dalla fotocamera in `SelectedFile`. */
    fun cameraResultToSelected(file: File): SelectedFile? {
        if (!file.exists() || file.length() == 0L) return null
        return SelectedFile(name = file.name, sizeBytes = file.length(), uri = file.absolutePath)
    }

    data class CameraOutput(val file: File, val uri: Uri)

    /**
     * Risolve gli URI di un `Intent.ACTION_SEND[_MULTIPLE]` in `File` reali su
     * disco (`cacheDir/share/`), pronti per essere passati a `core.shareFiles`.
     *
     * Gestisce tre casi per ciascun URI:
     *  1. **File semplice** (`content://` openable) → copia in `cacheDir/share/<name>`.
     *  2. **Cartella** (tree/document URI con MIME `DIRECTORY`) → ricostruisce
     *     l'intera gerarchia in `cacheDir/share/<dirName>/...`. Il core
     *     (`compression::collect_dir`) preserva poi la struttura nello zip.
     *  3. URI non leggibile → saltato.
     *
     * Un singolo `File` directory in output è valido: `core.shareFiles` lo
     * espande ricorsivamente. Lo zip va quindi creato lato core ogni volta che
     * il risultato contiene >1 elemento **oppure** una directory.
     *
     * @param onItem callback 1-based (idx, total, name) sul passaggio a ciascun
     *  URI top-level — granularità sufficiente per la UI di preparazione.
     */
    fun resolveSendUris(
        context: Context,
        uris: List<Uri>,
        onItem: ((index: Int, total: Int, name: String) -> Unit)? = null,
        onProgress: ((bytesCopied: Long, totalBytes: Long) -> Unit)? = null,
    ): List<File> {
        if (uris.isEmpty()) return emptyList()
        val resolver = context.contentResolver
        val outDir = File(context.cacheDir, "share").apply { mkdirs() }
        val usedNames = HashSet<String>()
        val out = ArrayList<File>(uris.size)

        uris.forEachIndexed { idx, uri ->
            val dirEntry = runCatching { copyTreeIfDirectory(resolver, uri, outDir, usedNames) }
                .getOrNull()
            if (dirEntry != null) {
                onItem?.invoke(idx + 1, uris.size, dirEntry.name)
                out += dirEntry
                return@forEachIndexed
            }
            // File semplice.
            val (rawName, size) = queryMeta(resolver, uri) ?: ("file_$idx" to 0L)
            onItem?.invoke(idx + 1, uris.size, rawName)
            val safeName = uniqueName(usedNames, sanitize(rawName))
            val outFile = File(outDir, safeName)
            val copied = runCatching {
                copyUriToFile(resolver, uri, outFile, size, onProgress)
            }.getOrDefault(-1L)
            if (copied >= 0) out += outFile
        }
        return out
    }

    /**
     * Se [uri] è una cartella (tree o document URI con MIME directory), ne copia
     * ricorsivamente il contenuto in `outDir/<dirName>/` e ritorna quella `File`
     * directory. Ritorna `null` se [uri] non è una directory (→ trattalo come file).
     */
    private fun copyTreeIfDirectory(
        resolver: ContentResolver,
        uri: Uri,
        outDir: File,
        usedNames: HashSet<String>,
    ): File? {
        // Un `content://` da ACTION_SEND può essere:
        //  - un tree URI (`isTreeUri` true) — sicuramente una cartella;
        //  - un document URI il cui MIME è `vnd.android.document/directory`.
        val isTree = DocumentsContract.isTreeUri(uri)
        val docId: String = when {
            isTree -> runCatching { DocumentsContract.getTreeDocumentId(uri) }.getOrNull()
            DocumentsContract.isDocumentUri(null, uri) ->
                runCatching { DocumentsContract.getDocumentId(uri) }.getOrNull()
            else -> null
        } ?: return null

        // Verifica il MIME: solo directory.
        val mime = runCatching {
            resolver.query(
                DocumentsContract.buildDocumentUriUsingTree(uri, docId),
                arrayOf(DocumentsContract.Document.COLUMN_MIME_TYPE),
                null, null, null,
            )?.use { c -> if (c.moveToFirst()) c.getString(0) else null }
        }.getOrNull()
        if (mime != DocumentsContract.Document.MIME_TYPE_DIR) return null

        val rawDirName = queryMeta(resolver, uri)?.first ?: "folder"
        val dirName = uniqueName(usedNames, sanitize(rawDirName))
        val destRoot = File(outDir, dirName).apply { mkdirs() }
        copyTreeRecursive(resolver, uri, docId, destRoot)
        return destRoot
    }

    /** DFS sul tree URI: copia ogni file e ricrea ogni sottocartella su disco. */
    private fun copyTreeRecursive(
        resolver: ContentResolver,
        treeUri: Uri,
        parentDocId: String,
        destDir: File,
    ) {
        val childrenUri = DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, parentDocId)
        resolver.query(
            childrenUri,
            arrayOf(
                DocumentsContract.Document.COLUMN_DOCUMENT_ID,
                DocumentsContract.Document.COLUMN_DISPLAY_NAME,
                DocumentsContract.Document.COLUMN_MIME_TYPE,
            ),
            null, null, null,
        )?.use { c ->
            val idIdx = c.getColumnIndexOrThrow(DocumentsContract.Document.COLUMN_DOCUMENT_ID)
            val nameIdx = c.getColumnIndexOrThrow(DocumentsContract.Document.COLUMN_DISPLAY_NAME)
            val mimeIdx = c.getColumnIndexOrThrow(DocumentsContract.Document.COLUMN_MIME_TYPE)
            val localUsed = HashSet<String>()
            while (c.moveToNext()) {
                val childId = c.getString(idIdx) ?: continue
                val childName = uniqueName(localUsed, sanitize(c.getString(nameIdx) ?: "item"))
                val childMime = c.getString(mimeIdx)
                if (childMime == DocumentsContract.Document.MIME_TYPE_DIR) {
                    val subDir = File(destDir, childName).apply { mkdirs() }
                    copyTreeRecursive(resolver, treeUri, childId, subDir)
                } else {
                    val docUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, childId)
                    val outFile = File(destDir, childName)
                    runCatching { copyUriToFile(resolver, docUri, outFile, 0L, null) }
                }
            }
        }
    }

    private fun queryMeta(resolver: ContentResolver, uri: Uri): Pair<String, Long>? {
        var name = uri.lastPathSegment ?: "file"
        var size = 0L
        runCatching {
            resolver.query(uri, null, null, null, null)?.use { c ->
                val nameIdx = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                val sizeIdx = c.getColumnIndex(OpenableColumns.SIZE)
                if (c.moveToFirst()) {
                    if (nameIdx >= 0) name = c.getString(nameIdx) ?: name
                    if (sizeIdx >= 0) size = c.getLong(sizeIdx)
                }
            }
        }
        return name to size
    }

    private fun sanitize(name: String): String =
        name.replace(Regex("[^A-Za-z0-9._-]"), "_").take(120)

    private fun uniqueName(used: HashSet<String>, base: String): String {
        if (used.add(base)) return base
        val dot = base.lastIndexOf('.')
        val stem = if (dot > 0) base.substring(0, dot) else base
        val ext = if (dot > 0) base.substring(dot) else ""
        var i = 1
        while (true) {
            val candidate = "${stem}_$i$ext"
            if (used.add(candidate)) return candidate
            i++
        }
    }

    private const val BUFFER = 64 * 1024
    private const val REPORT_INTERVAL_BYTES = 256L * 1024
    private const val TRANSFER_CHUNK_BYTES = 8L * 1024 * 1024 // 8MB per transferTo iter
}
