package app.droplink.android.data

import android.app.Activity
import android.content.Context
import android.os.Environment
import android.system.Os
import android.util.Log
import app.droplink.android.MainActivity
import app.droplink.android.util.KeyboardWarmup
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import app.droplink.corebridge.CoreBridge
import app.droplink.corebridge.CoreEvent
import app.droplink.corebridge.NsdDiscoveryManager
import dagger.hilt.android.qualifiers.ApplicationContext
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import javax.inject.Inject
import javax.inject.Singleton

/**
 * Boot stage del core, esposto come Flow per la SplashScreen.
 * Mappato 1:1 alla checklist mostrata in UI (8 step, allineati a iOS).
 */
data class BootProgress(
    val cert: Boolean = false,
    val perms: Boolean = false,
    val settings: Boolean = false,
    val server: Boolean = false,
    val radio: Boolean = false,
    val events: Boolean = false,
    val search: Boolean = false,
    val keyboard: Boolean = false,
    val complete: Boolean = false,
    val error: String? = null,
)

@Singleton
class CoreLifecycleManager @Inject constructor(
    @ApplicationContext private val ctx: Context,
    private val core: CoreBridge,
    private val nsd: NsdDiscoveryManager,
    private val networkInfo: NetworkInfoProvider,
    private val networkHint: NetworkHintBridge,
    private val webBundleInstaller: WebBundleInstaller,
    private val webBundleUpdater: WebBundleUpdater,
    private val transferRouter: TransferRouter,
    private val cacheCleaner: CacheCleaner,
    @Suppress("unused") // forza istanziazione eager: registra collect su core.events
    private val transferRepository: TransferRepository,
    @Suppress("unused") // forza istanziazione eager: registra collect su core.events
    // Senza questo eager-wire, il primo subscriber a core.events è HomeViewModel
    // creato solo dopo lo splash (~2s post-boot). MutableSharedFlow è "hot": gli
    // eventi peer_added emessi nei primi 2s — quando NSD scopre peer già online
    // — vengono persi e la UI mostra "0 vicini" anche se peer_added è arrivato.
    private val peerRepository: PeerRepository,
    @Suppress("unused") // forza istanziazione eager: cattura ap_isolation_changed di boot
    private val networkStatusRepository: NetworkStatusRepository,
    private val deviceName: DeviceNameRepository,
    private val passwordRepo: PasswordRepository,
    private val clipboard: ClipboardRepository,
) {

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val _progress = MutableStateFlow(BootProgress())
    val progress: StateFlow<BootProgress> = _progress.asStateFlow()

    private var booted = false
    private var lifecycleObserverRegistered = false
    private var activityProvider: (() -> Activity?)? = null

    fun setActivityProvider(provider: () -> Activity?) {
        activityProvider = provider
    }

    fun boot() {
        if (booted) return
        booted = true
        scope.launch { runBoot() }
    }

    /**
     * OP-A trigger su ritorno in foreground: replay snapshot per ripopolare la
     * UI istantaneamente + forceRescan per rimettere in moto NSD discover dopo
     * eventuali pause OS in background. addObserver richiede main thread.
     */
    private suspend fun registerLifecycleObserver() {
        if (lifecycleObserverRegistered) return
        lifecycleObserverRegistered = true
        withContext(Dispatchers.Main) {
            ProcessLifecycleOwner.get().lifecycle.addObserver(object : DefaultLifecycleObserver {
                override fun onStart(owner: LifecycleOwner) {
                    scope.launch {
                        runCatching { core.replayEventSnapshot() }
                            .onFailure { Log.w("CoreLifecycle", "replayEventSnapshot failed: ${it.message}") }
                        runCatching { nsd.forceRescan() }
                            .onFailure { Log.w("CoreLifecycle", "forceRescan failed: ${it.message}") }
                        // No-op finché start() non è avvenuto.
                        clipboard.pull()
                    }
                }
            })
        }
    }

    private suspend fun runBoot() = coroutineScope {
        try {
            val filesDir = ctx.filesDir.absolutePath
            val downloadDir = ctx.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS)?.absolutePath
                ?: filesDir
            // Temp dir app-scoped per i file temporanei del core (zip di
            // compressione): `std::env::temp_dir()` (`/tmp`) è negato dalla
            // sandbox Android. In cacheDir così Android può recuperarne lo
            // spazio sotto pressione.
            val tempDir = java.io.File(ctx.cacheDir, "core-tmp")
                .apply { mkdirs() }
                .absolutePath

            // 0a. Pulizia volatile (cacheDir/share, cacheDir/camera) prima di tutto.
            cacheCleaner.cleanVolatileDirs()

            // 0b. DROPLINK_DATA_DIR allineato al filesDir prima di toccare il core.
            runCatching { Os.setenv("DROPLINK_DATA_DIR", filesDir, true) }
                .onFailure { Log.w("CoreLifecycle", "setenv DROPLINK_DATA_DIR failed: ${it.message}") }

            // Livello 0 — parallelo: cert (initialize), settings (web bundle), perms (runtime).
            val certJob = async {
                core.initialize(filesDir = filesDir, downloadDir = downloadDir, tempDir = tempDir)
                _progress.update { it.copy(cert = true) }
            }
            val settingsJob = async {
                val bundlePath = webBundleInstaller.ensureInstalled()
                applyWebUiPath(bundlePath)
                _progress.update { it.copy(settings = true) }
            }
            val permsJob = async {
                val pm = MainActivity.currentPermissionsManager()
                runCatching { pm?.requestBootPermissions() }
                    .onFailure { Log.w("CoreLifecycle", "permissions request failed: ${it.message}") }
                _progress.update { it.copy(perms = true) }
            }
            awaitAll(certJob, settingsJob, permsJob)

            // Livello 1 — server (dipende da cert + settings).
            val started = core.start(port = 8080)
            if (started.isFailure) {
                val msg = started.exceptionOrNull()?.message ?: "start failed"
                _progress.update { it.copy(error = "server: $msg") }
                return@coroutineScope
            }
            _progress.update { it.copy(server = true) }

            // Appunti condivisi: ascolto in arrivo dopo che il server è partito.
            runCatching { clipboard.start() }
                .onFailure { Log.w("CoreLifecycle", "clipboard start failed: ${it.javaClass.simpleName}") }

            // Password obbligatoria e password di sharing: il core segue sempre
            // PasswordRepository (StateFlow, quindi il primo valore è applicato subito).
            scope.launch {
                passwordRepo.state.collect { pwd ->
                    runCatching {
                        core.setRequirePassword(pwd.enabled)
                        core.setSharePassword(if (pwd.enabled) pwd.value else "")
                    }.onFailure { Log.w("CoreLifecycle", "sync password to core failed: ${it.message}") }
                }
            }

            // Hot-update bundle web (fire-and-forget). Il client remoto iroh
            // NON parte al boot: lo avvia il core al primo uso.
            scope.launch { webBundleUpdater.checkAndApply() }
            runCatching { core.replayEventSnapshot() }
                .onFailure { Log.w("CoreLifecycle", "replayEventSnapshot failed: ${it.message}") }
            transferRouter.start()

            // service_lifecycle: il core chiede di sospendere/riprendere la
            // discovery durante i transfer — speculare a iOS DiscoveryManager.
            scope.launch {
                core.events.collect { e ->
                    when (e) {
                        CoreEvent.ServiceSuspendRequested -> nsd.suspendForTransfer()
                        CoreEvent.ServiceResumeRequested -> nsd.resume()
                        else -> Unit
                    }
                }
            }

            // Livello 2 — parallelo: radio (lan ip + network hint), events (wiring confirm).
            val radioJob = async {
                networkInfo.snapshot().lanIp?.let { core.setLocalIp(it) }
                networkHint.start()
                _progress.update { it.copy(radio = true) }
            }
            val eventsJob = async {
                // Il callback eventi è registrato da JniCoreBridge.init {} all'app start;
                // questo step esiste per parità UX con iOS — wiring confirm.
                delay(80)
                _progress.update { it.copy(events = true) }
            }
            awaitAll(radioJob, eventsJob)

            // Livello 3 — search (NSD register + discover).
            // Display name: persistito in DeviceNameRepository (default Build.MODEL
            // al primo avvio). Sync anche `display_name` interno del core via
            // updateConfig, così /peer/info e i TXT propagati nell'heartbeat
            // riflettono il nome scelto.
            val name = deviceName.currentDisplayName
            runCatching {
                val cfg = core.getConfig()
                if (cfg.displayName != name) core.updateConfig(cfg.copy(displayName = name))
            }.onFailure { Log.w("CoreLifecycle", "sync displayName to core failed: ${it.message}") }
            nsd.start(displayName = name, port = 8080)
            registerLifecycleObserver()
            _progress.update { it.copy(search = true) }

            // Livello 4 — keyboard warmup (riduce latenza primo focus su OtpInput).
            runCatching { KeyboardWarmup.warmup(activityProvider?.invoke()) }
                .onFailure { Log.w("CoreLifecycle", "keyboard warmup failed: ${it.message}") }
            _progress.update { it.copy(keyboard = true) }

            // Fade UX finale — allineato a iOS Task.sleep(1s) prima del crossfade alla Home.
            delay(1_000)
            _progress.update { it.copy(complete = true) }
        } catch (t: Throwable) {
            _progress.update { it.copy(error = t.message ?: t::class.simpleName ?: "boot error") }
        }
    }

    private suspend fun applyWebUiPath(bundlePath: String?) {
        if (bundlePath.isNullOrBlank()) return
        runCatching { core.setWebUiPath(bundlePath) }
            .onFailure { Log.w("CoreLifecycle", "setWebUiPath failed: ${it.message}") }
    }
}
