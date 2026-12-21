package app.droplink.android.data

import android.content.Context
import android.content.res.AssetManager
import android.util.Log
import dagger.hilt.android.qualifiers.ApplicationContext
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import javax.inject.Inject
import javax.inject.Singleton

/**
 * Riversa gli asset web bundlati nell'APK (`assets/web/`) in
 * `filesDir/web-bundle/` per esporre un path filesystem accessibile al core
 * Rust. Gli asset Android sono compressi dentro l'APK e non sono path reali:
 * il core deve servire la UI da una directory regolare.
 *
 * Reinstall trigger:
 * - cambio `versionCode` dell'APK (l'app è stata aggiornata)
 * - directory destinazione mancante o priva di `index.html`
 *
 * NOTA: il bundle in-APK è solo il fallback. L'override scaricato a runtime
 * vive in `filesDir/web-override/` (vedi `WebBundleUpdater`) ed è preferito
 * dal core via `resolve_web_assets_dir()`.
 */
@Singleton
class WebBundleInstaller @Inject constructor(
    @ApplicationContext private val ctx: Context,
) {

    /**
     * Garantisce che `filesDir/web-bundle/` esista e sia allineato con la
     * versione corrente dell'APK. Idempotente. Sicuro da chiamare ad ogni boot.
     *
     * @return path assoluto di `filesDir/web-bundle/`, o `null` se gli asset
     *  non sono presenti (es. build senza `web/` syncata).
     */
    suspend fun ensureInstalled(): String? = withContext(Dispatchers.IO) {
        val outDir = File(ctx.filesDir, BUNDLE_DIR)
        val versionFile = File(outDir, VERSION_FILE)
        val currentVersion = currentApkVersion()
        val installedVersion = runCatching { versionFile.readText().trim() }.getOrNull()

        val indexExists = File(outDir, "index.html").exists()
        if (indexExists && installedVersion == currentVersion) {
            return@withContext outDir.absolutePath
        }

        runCatching {
            if (outDir.exists()) outDir.deleteRecursively()
            outDir.mkdirs()
            copyAssetDir(ctx.assets, ASSET_ROOT, outDir)
            if (!File(outDir, "index.html").exists()) {
                Log.w(TAG, "web bundle copied but index.html missing — assets non bundled?")
                return@runCatching null
            }
            versionFile.writeText(currentVersion)
            outDir.absolutePath
        }.getOrElse { e ->
            Log.w(TAG, "ensureInstalled failed: ${e.message}")
            null
        }
    }

    private fun currentApkVersion(): String = runCatching {
        val pm = ctx.packageManager.getPackageInfo(ctx.packageName, 0)
        @Suppress("DEPRECATION")
        val code = if (android.os.Build.VERSION.SDK_INT >= 28) pm.longVersionCode
        else pm.versionCode.toLong()
        "$code-${pm.versionName ?: "?"}"
    }.getOrDefault("unknown")

    private fun copyAssetDir(assets: AssetManager, srcPath: String, dst: File) {
        val children = assets.list(srcPath) ?: return
        if (children.isEmpty()) {
            // È un file, non una directory.
            assets.open(srcPath).use { input ->
                dst.outputStream().use { output -> input.copyTo(output, BUFFER) }
            }
            return
        }
        dst.mkdirs()
        for (child in children) {
            val childSrc = "$srcPath/$child"
            val childDst = File(dst, child)
            // Distingui file vs subdir: provando ad aprire come file fallisce per le dir.
            val isDir = (assets.list(childSrc)?.isNotEmpty() == true) ||
                runCatching { assets.open(childSrc).close() }.isFailure
            if (isDir) {
                copyAssetDir(assets, childSrc, childDst)
            } else {
                assets.open(childSrc).use { input ->
                    childDst.outputStream().use { output -> input.copyTo(output, BUFFER) }
                }
            }
        }
    }

    companion object {
        private const val TAG = "WebBundleInstaller"
        private const val ASSET_ROOT = "web"
        private const val BUNDLE_DIR = "web-bundle"
        private const val VERSION_FILE = ".bundle_version"
        private const val BUFFER = 64 * 1024
    }
}
