package app.droplink.android.data

import android.content.Context
import android.util.Log
import dagger.hilt.android.qualifiers.ApplicationContext
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import javax.inject.Inject
import javax.inject.Singleton

/**
 * Pulizia delle directory volatili usate per il pre-share lato Android:
 *
 * - `cacheDir/share/`    — copie da `content://` URI prima della registrazione
 *   nel core (non sono path filesystem, vanno copiate in chiaro).
 * - `cacheDir/camera/`   — JPEG scattati via `TakePicture`.
 * - `cacheDir/core-tmp/` — file temporanei del core (zip di compressione).
 *
 * Senza cleanup, ogni share lascia il file lì → la cartella cresce
 * indefinitamente. Lo facciamo ad ogni boot del core (è la prima volta che
 * l'app è "fresca"); idempotente, fail-safe (errori loggati, mai propagati).
 *
 * NOTA: NON tocchiamo `web-bundle/` né `web-override/` (gestiti da
 * `WebBundleInstaller`/`WebBundleUpdater`) e nemmeno `blobs/`/`secret_key`
 * (lifecycle del core Rust).
 */
@Singleton
class CacheCleaner @Inject constructor(
    @ApplicationContext private val ctx: Context,
) {

    suspend fun cleanVolatileDirs() = withContext(Dispatchers.IO) {
        cleanDir(File(ctx.cacheDir, "share"))
        cleanDir(File(ctx.cacheDir, "camera"))
        cleanDir(File(ctx.cacheDir, "core-tmp"))
    }

    /** Copie dei file condivisi: nessuno le legge più dopo `SharePublisher.clear()`. */
    suspend fun cleanShareDir() = withContext(Dispatchers.IO) {
        cleanDir(File(ctx.cacheDir, "share"))
    }

    private fun cleanDir(dir: File) {
        if (!dir.exists()) return
        runCatching {
            val children = dir.listFiles().orEmpty()
            for (f in children) {
                if (f.isDirectory) f.deleteRecursively() else f.delete()
            }
        }.onFailure { Log.w(TAG, "cleanDir ${dir.name} failed: ${it.message}") }
    }

    companion object {
        private const val TAG = "CacheCleaner"
    }
}
