package app.droplink.android.data

import android.content.Context
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.os.Build
import app.droplink.corebridge.CoreBridge
import dagger.hilt.android.qualifiers.ApplicationContext
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.net.Inet4Address
import java.net.Inet6Address
import javax.inject.Inject
import javax.inject.Singleton

/**
 * Inoltra al core (`droplink_on_network_hint`) ogni cambio di rete:
 * onAvailable / onLinkPropertiesChanged / onCapabilitiesChanged / onLost.
 *
 * Il core usa l'hint per pilotare detector AP-isolation event-driven
 * (boot + network change), evitando timer periodici.
 */
@Singleton
class NetworkHintBridge @Inject constructor(
    @ApplicationContext private val ctx: Context,
    private val core: CoreBridge,
    private val networkInfo: NetworkInfoProvider,
) {

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var registered = false
    private var callback: ConnectivityManager.NetworkCallback? = null

    fun start() {
        if (registered) return
        val cm = ctx.applicationContext.getSystemService(Context.CONNECTIVITY_SERVICE)
            as? ConnectivityManager ?: return

        val request = NetworkRequest.Builder()
            .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .build()

        val cb = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) = emitHint("network_callback")

            override fun onLinkPropertiesChanged(network: Network, linkProperties: LinkProperties) =
                emitHintFromLink(linkProperties)

            override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) =
                emitHintFromCaps(caps)

            override fun onLost(network: Network) = emitHint("network_lost")
        }

        try {
            cm.registerNetworkCallback(request, cb)
            callback = cb
            registered = true
            // Boot hint subito così il core ha un primo snapshot.
            emitHint("boot")
        } catch (_: SecurityException) {
            // Permessi mancanti: lascia il core senza hint (resta event-driven via altri canali).
        }
    }

    fun stop() {
        if (!registered) return
        val cm = ctx.applicationContext.getSystemService(Context.CONNECTIVITY_SERVICE)
            as? ConnectivityManager ?: return
        callback?.let { cm.unregisterNetworkCallback(it) }
        callback = null
        registered = false
    }

    private fun emitHint(source: String) {
        val snap = networkInfo.snapshot()
        val json = JSONObject().apply {
            snap.lanIp?.let { put("local_ip", it) }
            snap.ssid?.let { put("ssid", it) }
            put("source", source)
        }.toString()
        scope.launch {
            core.onNetworkHint(json)
            // Mantiene anche `set_local_ip` allineato al cambio di rete.
            snap.lanIp?.let { core.setLocalIp(it) }
        }
    }

    private fun emitHintFromLink(lp: LinkProperties) {
        val v4 = lp.linkAddresses
            .map { it.address }
            .filterIsInstance<Inet4Address>()
            .firstOrNull { !it.isLoopbackAddress }
            ?.hostAddress
        val v6 = lp.linkAddresses
            .map { it.address }
            .filterIsInstance<Inet6Address>()
            .firstOrNull { !it.isLoopbackAddress && !it.isLinkLocalAddress }
            ?.hostAddress
        val ifName = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) lp.interfaceName else null
        val snap = networkInfo.snapshot()
        val json = JSONObject().apply {
            (v4 ?: snap.lanIp)?.let { put("local_ip", it) }
            v6?.let { put("local_ipv6", it) }
            snap.ssid?.let { put("ssid", it) }
            ifName?.let { put("interface_name", it) }
            put("source", "link_properties")
        }.toString()
        scope.launch {
            core.onNetworkHint(json)
            (v4 ?: snap.lanIp)?.let { core.setLocalIp(it) }
        }
    }

    private fun emitHintFromCaps(caps: NetworkCapabilities) {
        val types = mutableListOf<String>()
        if (caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) types += "wifi"
        if (caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)) types += "cellular"
        if (caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)) types += "ethernet"
        if (caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) types += "vpn"
        val snap = networkInfo.snapshot()
        val json = JSONObject().apply {
            snap.lanIp?.let { put("local_ip", it) }
            snap.ssid?.let { put("ssid", it) }
            put("interface_types", org.json.JSONArray(types))
            // Path VALIDATED = internet raggiungibile secondo il sistema:
            // su mobile (gateway non leggibile) è il trigger del check
            // internet reale del core (orchestrator::should_check_internet).
            if (caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)) {
                put("status", "satisfied")
            }
            put("source", "capabilities")
        }.toString()
        scope.launch { core.onNetworkHint(json) }
    }
}
