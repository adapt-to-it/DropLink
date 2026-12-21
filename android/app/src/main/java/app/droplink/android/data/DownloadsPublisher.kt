package app.droplink.android.data

import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import android.util.Log
import android.webkit.MimeTypeMap
import java.io.File

/**
 * Sposta i file ricevuti dallo scoped storage privato dell'app
 * (`Android/data/<pkg>/files/Download/`) verso la cartella pubblica
 * `Downloads/DropLink/`, dove sono visibili da File Manager e dalle
 * app utente.
 *
 * - API 29+ (Q): MediaStore Downloads con `RELATIVE_PATH = Download/DropLink`.
 * - API ≤ 28: copia diretta in `Environment.getExternalStoragePublicDirectory`.
 *
 * In caso di errore restituisce `null` e lascia il file nel save dir scoped:
 * il chiamante usa il path originale come fallback.
 */
internal object DownloadsPublisher {

    private const val TAG = "DownloadsPublisher"
    private const val SUBDIR = "DropLink"

    data class Published(val displayPath: String, val contentUri: Uri?)

    fun publishToDownloads(ctx: Context, source: File, fileName: String): Published? {
        if (!source.exists() || source.length() == 0L) {
            Log.w(TAG, "source mancante o vuoto: ${source.absolutePath}")
            return null
        }
        return runCatching {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                publishViaMediaStore(ctx, source, fileName)
            } else {
                publishLegacy(source, fileName)
            }
        }.onFailure { Log.w(TAG, "publish fallita: ${it.message}") }.getOrNull()
    }

    @android.annotation.TargetApi(Build.VERSION_CODES.Q)
    private fun publishViaMediaStore(ctx: Context, source: File, fileName: String): Published? {
        val resolver = ctx.contentResolver
        val values = ContentValues().apply {
            put(MediaStore.Downloads.DISPLAY_NAME, fileName)
            put(MediaStore.Downloads.MIME_TYPE, guessMime(fileName))
            put(MediaStore.Downloads.RELATIVE_PATH, "${Environment.DIRECTORY_DOWNLOADS}/$SUBDIR")
            put(MediaStore.Downloads.IS_PENDING, 1)
        }
        val collection = MediaStore.Downloads.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        val uri = resolver.insert(collection, values) ?: return null
        try {
            resolver.openOutputStream(uri)?.use { out ->
                source.inputStream().use { it.copyTo(out) }
            } ?: run {
                resolver.delete(uri, null, null)
                return null
            }
            values.clear()
            values.put(MediaStore.Downloads.IS_PENDING, 0)
            resolver.update(uri, values, null, null)
        } catch (t: Throwable) {
            resolver.delete(uri, null, null)
            throw t
        }
        source.delete()
        return Published(
            displayPath = "${Environment.DIRECTORY_DOWNLOADS}/$SUBDIR/$fileName",
            contentUri = uri,
        )
    }

    private fun publishLegacy(source: File, fileName: String): Published {
        @Suppress("DEPRECATION")
        val publicDir = File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), SUBDIR)
        if (!publicDir.exists()) publicDir.mkdirs()
        val dest = uniqueFile(publicDir, fileName)
        source.copyTo(dest, overwrite = false)
        source.delete()
        return Published(displayPath = dest.absolutePath, contentUri = null)
    }

    private fun uniqueFile(dir: File, name: String): File {
        val candidate = File(dir, name)
        if (!candidate.exists()) return candidate
        val dot = name.lastIndexOf('.')
        val base = if (dot > 0) name.substring(0, dot) else name
        val ext = if (dot > 0) name.substring(dot) else ""
        var i = 1
        while (true) {
            val f = File(dir, "$base ($i)$ext")
            if (!f.exists()) return f
            i++
        }
    }

    private fun guessMime(fileName: String): String {
        val ext = fileName.substringAfterLast('.', "").lowercase()
        return MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext)
            ?: "application/octet-stream"
    }
}
