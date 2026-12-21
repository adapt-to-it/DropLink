package app.droplink.corebridge

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.net.wifi.WifiManager
import android.os.Build
import android.util.Log
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import java.util.UUID

/**
 * Wrapper Bonjour/mDNS Android. Modello a 3 operazioni atomiche allineato a
 * core Rust (Piano 1) e iOS DiscoveryManager.swift (Piano 2):
 *
 *  - OP-A DISCOVER (cold): trigger event-driven (app start, NetworkCallback,
 *    ProcessLifecycleOwner onStart). cert_ready → publish → start_browser →
 *    replay_known_peers.
 *  - OP-B REANNOUNCE (riflesso): su nuovo peer (instance_id mai visto),
 *    debounce per-burst 1.5s, rereg (unregister+register) su API <34.
 *  - OP-C PING: gestito dal core Rust (heartbeat QUIC), niente lato Kotlin.
 *
 * Niente: kickBurstJob, healthCheckJob, kickDelaysMs, retry esponenziale
 * FAILURE_ALREADY_ACTIVE, soft-status, grace, adaptive timer. La resolve queue
 * serializzata sostituisce il retry: NsdManager.resolveService ha un mutex
 * globale, un singolo worker garantisce 1 resolve in flight per volta.
 */
class NsdDiscoveryManager(
    private val context: Context,
    private val core: CoreBridge,
) {
    private val nsd: NsdManager = context.getSystemService(Context.NSD_SERVICE) as NsdManager
    // null sui dispositivi senza hardware Wi-Fi (solo Ethernet): i lock non servono.
    private val wifi: WifiManager? =
        context.applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
    private val connectivityManager: ConnectivityManager =
        context.applicationContext.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
    private var multicastLock: WifiManager.MulticastLock? = null
    private var wifiLock: WifiManager.WifiLock? = null
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var registrationListener: NsdManager.RegistrationListener? = null
    private var discoveryListener: NsdManager.DiscoveryListener? = null
    private var certFpRetryJob: Job? = null

    private val instanceId: String = UUID.randomUUID().toString()
    // Service type allineato cross-platform a iOS/mac/core Rust: tutti su
    // "_droplink._udp" (vedi ios/Discovery/DiscoveryManager.swift e core/src/discovery.rs).
    private val serviceType = "_droplink._udp."

    // Cache parametri di start, per refresh() e rereg() su event trigger.
    private var lastDisplayName: String = ""
    private var lastPort: Int = 0

    /**
     * Coda serializzata dei NsdServiceInfo da risolvere. NsdManager.resolveService
     * ha un mutex interno globale che fallisce con FAILURE_ALREADY_ACTIVE se più
     * resolve sono in flight contemporaneamente. Un singolo worker coroutine
     * processa la coda one-at-a-time, eliminando race + retry esponenziale.
     */
    private var resolveQueue: Channel<NsdServiceInfo> = Channel(Channel.UNLIMITED)
    private var resolveWorkerJob: Job? = null

    /**
     * Set di instance_id già visti in questa sessione. Scatta il reflex
     * re-announce solo per peer NUOVI (instance_id mai visto e diverso dal
     * nostro). Pulito in stop().
     */
    private val knownInstanceIds = mutableSetOf<String>()

    /**
     * Job della finestra di debounce per il reflex re-announce. Quando arriva
     * un nuovo peer, se non c'è una finestra aperta la apriamo (1.5s);
     * eventuali altri new peer durante la finestra vengono coalescati in un
     * singolo re-publish all'attivazione del job.
     */
    private var reflexWindowJob: Job? = null
    private var pendingReflex: Boolean = false
    private val reflexDebounceMs: Long = 1500L

    // OP-A trigger: ConnectivityManager.NetworkCallback su WIFI capability.
    private var networkCallback: ConnectivityManager.NetworkCallback? = null
    private var networkDebounceJob: Job? = null
    private val networkDebounceMs: Long = 2000L

    // FFI-10: true tra service_suspend_requested e service_resume_requested
    // (transfer in corso): advertising/browsing fermi, refresh/reflex inibiti.
    private var suspendedForTransfer = false

    suspend fun start(displayName: String, port: Int) {
        // Acquisisci MulticastLock: il driver Wi-Fi di default filtra i pacchetti
        // multicast non destinati a noi. Senza lock, NON riceviamo gli annunci
        // mDNS multicast dei peer remoti. NsdManager NON acquisisce
        // automaticamente il lock per processi userspace.
        if (multicastLock == null) {
            multicastLock = runCatching {
                wifi?.createMulticastLock("droplink-mdns")?.apply {
                    setReferenceCounted(false)
                    acquire()
                }
            }.onFailure { Log.w(TAG, "MulticastLock acquire failed: ${it.message}") }
                .getOrNull()
            Log.i(TAG, "MulticastLock acquired=${multicastLock?.isHeld}")
        }

        // WifiLock: senza, il radio Wi-Fi entra in PSM (Power Save Mode) tra un
        // pacchetto e l'altro. Il tick di heartbeat ogni 5s trova il radio
        // addormentato → handshake scade → peer_manager rimuove il peer come
        // "down" pur essendo vivo. HIGH_PERF è no-op da API 29 (trattato come
        // WIFI_MODE_FULL): lì usiamo LOW_LATENCY, che disabilita davvero il
        // power-save finché l'app è in foreground.
        if (wifiLock == null) {
            @Suppress("DEPRECATION")
            val mode = if (Build.VERSION.SDK_INT >= 29) WifiManager.WIFI_MODE_FULL_LOW_LATENCY
            else WifiManager.WIFI_MODE_FULL_HIGH_PERF
            wifiLock = runCatching {
                wifi?.createWifiLock(mode, "droplink-wifi")?.apply {
                    setReferenceCounted(false)
                    acquire()
                }
            }.onFailure { Log.w(TAG, "WifiLock acquire failed: ${it.message}") }
                .getOrNull()
            Log.i(TAG, "WifiLock acquired=${wifiLock?.isHeld}")
        }

        // Propaga al core display_name reale e instance_id (self-filter peer_manager).
        runCatching { core.startDiscovery(displayName) }
            .onFailure { Log.w(TAG, "core.startDiscovery failed: ${it.message}") }
        runCatching { core.setInstanceId(instanceId) }
            .onFailure { Log.w(TAG, "core.setInstanceId failed: ${it.message}") }

        lastDisplayName = displayName
        lastPort = port

        // Resolve queue: ricrea se chiusa da stop precedente.
        if (resolveQueue.isClosedForSend) {
            resolveQueue = Channel(Channel.UNLIMITED)
        }
        startResolveWorker()

        val certFp = readCertFp()
        register(displayName, port, certFp)
        discover()

        // Race-condition fallback: se al register il fingerprint era vuoto
        // (core non ancora pronto), riprova a +1.5s re-registrando con TXT
        // aggiornato.
        if (certFp.isEmpty()) {
            certFpRetryJob?.cancel()
            certFpRetryJob = scope.launch {
                delay(1_500)
                val fp = readCertFp()
                if (fp.isNotEmpty()) {
                    Log.i(TAG, "re-registering with QUIC cert_fp=${fp.take(8)}...")
                    rereg(displayName, port, fp)
                } else {
                    Log.w(TAG, "cert_fp still empty at retry; direct send may fail")
                }
            }
        }

        registerNetworkCallback()
    }

    /**
     * Cambia il display name annunciato in mDNS a runtime.
     */
    suspend fun updateDisplayName(newName: String) {
        if (lastPort <= 0) return
        val sanitized = newName.trim().ifEmpty { return }
        if (sanitized == lastDisplayName) return
        runCatching { core.startDiscovery(sanitized) }
            .onFailure { Log.w(TAG, "core.startDiscovery (rename) failed: ${it.message}") }
        val fp = readCertFp()
        rereg(sanitized, lastPort, fp)
        lastDisplayName = sanitized
    }

    /**
     * Trigger esplicito da UI (tap su SCAN). Equivalente a un network change.
     * Idempotente.
     */
    fun forceRescan() {
        if (lastPort <= 0) return
        networkDebounceJob?.cancel()
        networkDebounceJob = scope.launch {
            Log.i(TAG, "OP-A trigger user-rescan")
            refresh()
        }
    }

    /**
     * Sospende advertising + browsing NSD durante un transfer
     * (`service_suspend_requested` dal core) — speculare a iOS
     * `DiscoveryManager.suspendForTransfer()`. Multicast/Wifi lock restano
     * acquisiti: servono al transfer stesso.
     */
    fun suspendForTransfer() {
        if (suspendedForTransfer || lastPort <= 0) return
        suspendedForTransfer = true
        networkDebounceJob?.cancel()
        reflexWindowJob?.cancel()
        pendingReflex = false
        registrationListener?.let { runCatching { nsd.unregisterService(it) } }
        registrationListener = null
        discoveryListener?.let { runCatching { nsd.stopServiceDiscovery(it) } }
        discoveryListener = null
        Log.i(TAG, "NSD suspended for transfer")
    }

    /** Riprende advertising + browsing dopo `service_resume_requested`. */
    fun resume() {
        if (!suspendedForTransfer) return
        suspendedForTransfer = false
        if (lastPort <= 0) return
        scope.launch {
            Log.i(TAG, "NSD resuming after transfer")
            val fp = readCertFp()
            register(lastDisplayName, lastPort, fp)
            discover()
        }
    }

    fun stop() {
        suspendedForTransfer = false
        certFpRetryJob?.cancel()
        certFpRetryJob = null
        reflexWindowJob?.cancel()
        reflexWindowJob = null
        pendingReflex = false
        knownInstanceIds.clear()
        networkCallback?.let {
            runCatching { connectivityManager.unregisterNetworkCallback(it) }
        }
        networkCallback = null
        networkDebounceJob?.cancel()
        networkDebounceJob = null
        resolveWorkerJob?.cancel()
        resolveWorkerJob = null
        runCatching { resolveQueue.close() }
        registrationListener?.let { runCatching { nsd.unregisterService(it) } }
        discoveryListener?.let { runCatching { nsd.stopServiceDiscovery(it) } }
        registrationListener = null
        discoveryListener = null
        lastDisplayName = ""
        lastPort = 0
        multicastLock?.let { runCatching { if (it.isHeld) it.release() } }
        multicastLock = null
        wifiLock?.let { runCatching { if (it.isHeld) it.release() } }
        wifiLock = null
    }

    // --- internals ---------------------------------------------------------

    private suspend fun readCertFp(): String =
        runCatching { core.getQuicFingerprint() }.getOrDefault("")

    private fun makeServiceInfo(displayName: String, port: Int, certFp: String): NsdServiceInfo =
        NsdServiceInfo().apply {
            this.serviceName = displayName
            this.serviceType = this@NsdDiscoveryManager.serviceType
            this.port = port
            // Chiavi allineate a iOS makeTxtRecord. Il core legge `os`,
            // `instance_id`, `cert_fp`. `iid` NON è ridondante: iOS la legge
            // come chiave primaria, core mac/win e handleResolved come
            // fallback (su API ≤28 le chiavi TXT > 9 char possono essere
            // troncate). Le altre sono per debug/parità.
            setAttribute("version", "2.0")
            setAttribute("os", "android")
            setAttribute("iid", instanceId)
            setAttribute("instance_id", instanceId)
            setAttribute("display_name", displayName)
            setAttribute("status", "available")
            setAttribute("cert_fp", certFp)
            setAttribute("quic_port", (port + 1).toString())
            setAttribute("android_release", Build.VERSION.RELEASE.orEmpty())
        }

    private fun register(displayName: String, port: Int, certFp: String) {
        val info = makeServiceInfo(displayName, port, certFp)
        val listener = object : NsdManager.RegistrationListener {
            override fun onServiceRegistered(reg: NsdServiceInfo) {
                Log.i(TAG, "service registered: ${reg.serviceName}:${reg.port} cert_fp=${certFp.take(8)}")
            }
            override fun onRegistrationFailed(info: NsdServiceInfo, errorCode: Int) {
                Log.w(TAG, "register failed: $errorCode")
            }
            override fun onServiceUnregistered(info: NsdServiceInfo) {}
            override fun onUnregistrationFailed(info: NsdServiceInfo, errorCode: Int) {}
        }
        registrationListener = listener
        nsd.registerService(info, NsdManager.PROTOCOL_DNS_SD, listener)
    }

    /**
     * Re-register: NsdManager legacy non supporta setTXTRecord in-place.
     * TODO(API34+): vero soft TXT update via registerServiceInfoCallback
     * (richiede tenere NsdServiceInfo come field e mutarlo).
     */
    private fun rereg(displayName: String, port: Int, certFp: String) {
        registrationListener?.let { runCatching { nsd.unregisterService(it) } }
        registrationListener = null
        register(displayName, port, certFp)
    }

    private fun discover() {
        val listener = object : NsdManager.DiscoveryListener {
            override fun onDiscoveryStarted(serviceType: String) {
                Log.i(TAG, "discovery started for $serviceType")
            }
            override fun onDiscoveryStopped(serviceType: String) {}
            override fun onStartDiscoveryFailed(serviceType: String, errorCode: Int) {
                Log.w(TAG, "discovery start failed: $errorCode")
            }
            override fun onStopDiscoveryFailed(serviceType: String, errorCode: Int) {}

            override fun onServiceFound(serviceInfo: NsdServiceInfo) {
                if (serviceInfo.serviceName.isNullOrEmpty()) return
                val ok = resolveQueue.trySend(serviceInfo).isSuccess
                if (!ok) Log.w(TAG, "resolveQueue full, dropping ${serviceInfo.serviceName}")
            }

            override fun onServiceLost(serviceInfo: NsdServiceInfo) {
                Log.i(TAG, "service lost: ${serviceInfo.serviceName} — ignored (PING decides)")
                // Niente removal core: il PING (peer_manager core Rust) è l'unico
                // decisore di vita/morte peer. mDNS lost è inaffidabile.
                // Niente cleanup di knownInstanceIds: se il peer torna con stesso
                // instance_id, è ancora lo stesso peer (non scatena reflex).
            }
        }
        discoveryListener = listener
        nsd.discoverServices(serviceType, NsdManager.PROTOCOL_DNS_SD, listener)
    }

    // --- resolve queue -----------------------------------------------------

    private fun startResolveWorker() {
        resolveWorkerJob?.cancel()
        resolveWorkerJob = scope.launch {
            for (info in resolveQueue) {
                try {
                    resolveOneShot(info)
                } catch (e: Exception) {
                    Log.w(TAG, "resolve worker exception for ${info.serviceName}: ${e.message}")
                }
            }
        }
    }

    @Suppress("DEPRECATION")
    private suspend fun resolveOneShot(serviceInfo: NsdServiceInfo) {
        val completion = CompletableDeferred<Unit>()
        val resolveListener = object : NsdManager.ResolveListener {
            override fun onResolveFailed(info: NsdServiceInfo, errorCode: Int) {
                Log.w(TAG, "resolve failed for ${info.serviceName}: $errorCode")
                completion.complete(Unit)
            }
            override fun onServiceResolved(resolved: NsdServiceInfo) {
                handleResolved(resolved)
                completion.complete(Unit)
            }
        }

        nsd.resolveService(serviceInfo, resolveListener)

        // Timeout failsafe: NsdManager dovrebbe sempre richiamare il listener,
        // ma su alcuni device (Xiaomi) il callback può non scattare mai.
        withTimeoutOrNull(5000) { completion.await() }
    }

    private fun handleResolved(resolved: NsdServiceInfo) {
        val attrs = resolved.attributes
        // TXT-first IP resolution: iOS pubblica chiave 'ip' nel TXT per
        // bypassare hostname (.local non risolvibile su Android).
        val txtIp = attrs["ip"]?.toString(Charsets.UTF_8)?.takeIf { isValidIPv4(it) }
        val ip = txtIp ?: resolved.host?.hostAddress.orEmpty()
        if (ip.isEmpty()) {
            Log.w(TAG, "resolve produced no usable IP for ${resolved.serviceName}")
            return
        }
        // Su Android NSD legacy (API ≤ 28) le chiavi TXT > 9 caratteri possono
        // essere troncate/ignorate (vedi warning "Key lengths > 9 are discouraged").
        // Annunciamo sia `instance_id` (chiave lunga) sia `iid` (chiave corta);
        // qui leggiamo `instance_id` con fallback su `iid` per non perdere il
        // self-filter su Honor/Huawei API 28.
        val iid = attrs["instance_id"]?.toString(Charsets.UTF_8)?.takeIf { it.isNotEmpty() }
            ?: attrs["iid"]?.toString(Charsets.UTF_8).orEmpty()
        val peer = PeerInfo(
            id = iid.ifEmpty { resolved.serviceName },
            displayName = attrs["display_name"]?.toString(Charsets.UTF_8) ?: resolved.serviceName,
            ip = ip,
            port = resolved.port,
            os = attrs["os"]?.toString(Charsets.UTF_8) ?: "unknown",
            version = attrs["version"]?.toString(Charsets.UTF_8) ?: "",
            instanceId = iid,
            certFp = attrs["cert_fp"]?.toString(Charsets.UTF_8) ?: "",
        )
        if (peer.certFp.isEmpty()) {
            Log.w(TAG, "peer ${resolved.serviceName} resolved without cert_fp")
        }
        Log.i(TAG, "resolved ${resolved.serviceName} → $ip iid=${iid.take(8)} (source=${if (txtIp != null) "txt" else "host"})")

        scheduleReflexIfNew(peer)
        scope.launch { core.onPeerDiscovered(peer) }
    }

    private fun isValidIPv4(s: String): Boolean {
        val parts = s.split('.')
        if (parts.size != 4) return false
        return parts.all { p -> p.toIntOrNull()?.let { it in 0..255 } == true }
    }

    // --- reflex (OP-B) -----------------------------------------------------

    /**
     * OP-B REANNOUNCE: se il peer scoperto è nuovo (instance_id != self,
     * non già visto), schedula un re-publish coalescato dentro una finestra
     * di 1.5s. Più peer nuovi in burst → 1 sola scrittura mDNS.
     */
    private fun scheduleReflexIfNew(peer: PeerInfo) {
        if (peer.instanceId.isEmpty()) return
        if (peer.instanceId == instanceId) return
        if (!knownInstanceIds.add(peer.instanceId)) return

        pendingReflex = true
        if (reflexWindowJob?.isActive == true) return

        reflexWindowJob = scope.launch {
            delay(reflexDebounceMs)
            if (!pendingReflex) return@launch
            pendingReflex = false
            if (lastPort <= 0 || suspendedForTransfer) return@launch
            Log.i(TAG, "reflex re-announce (burst end)")
            val fp = readCertFp()
            rereg(lastDisplayName, lastPort, fp)
        }
    }

    // --- network event-driven (OP-A) ---------------------------------------

    private fun registerNetworkCallback() {
        if (networkCallback != null) return
        val request = NetworkRequest.Builder()
            .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
            .build()
        val cb = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                Log.i(TAG, "network onAvailable → schedule refresh")
                scheduleNetworkRefresh()
            }
            override fun onLost(network: Network) {
                Log.i(TAG, "network onLost (refresh schedulerà al prossimo onAvailable)")
            }
        }
        runCatching { connectivityManager.registerNetworkCallback(request, cb) }
            .onSuccess { networkCallback = cb }
            .onFailure { Log.w(TAG, "registerNetworkCallback failed: ${it.message}") }
    }

    private fun scheduleNetworkRefresh() {
        networkDebounceJob?.cancel()
        networkDebounceJob = scope.launch {
            delay(networkDebounceMs)
            Log.i(TAG, "OP-A trigger from network change")
            refresh()
        }
    }

    /**
     * OP-A trigger on demand. Cancella discovery, ricrea, refresh announce.
     * Idempotente.
     */
    private suspend fun refresh() {
        if (lastPort <= 0 || suspendedForTransfer) return
        discoveryListener?.let { runCatching { nsd.stopServiceDiscovery(it) } }
        discoveryListener = null
        discover()
        val fp = readCertFp()
        rereg(lastDisplayName, lastPort, fp)
    }

    companion object {
        private const val TAG = "NsdDiscoveryManager"
    }
}
