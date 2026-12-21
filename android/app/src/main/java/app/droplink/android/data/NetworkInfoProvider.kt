package app.droplink.android.data

import android.content.Context
import android.net.wifi.WifiManager
import app.droplink.corebridge.CoreBridge
import app.droplink.corebridge.CoreEvent
import dagger.hilt.android.qualifiers.ApplicationContext
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.filterIsInstance
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.onStart
import java.net.Inet4Address
import java.net.NetworkInterface
import javax.inject.Inject
import javax.inject.Singleton

data class NetworkSnapshot(
    val ssid: String?,    // null se non disponibile/permission denied
    val lanIp: String?,   // IPv4 LAN, null se offline
)

/**
 * Fornisce SSID + IPv4 LAN per la home card.
 * - SSID via WifiManager.connectionInfo (Android 13+ richiede NEARBY_WIFI_DEVICES o location;
 *   in caso contrario ritorna "<unknown ssid>" che normalizziamo a null).
 * - IPv4 LAN via NetworkInterface (no permessi richiesti, robusto su WiFi/USB tether).
 */
@Singleton
class NetworkInfoProvider @Inject constructor(
    @ApplicationContext private val ctx: Context,
    private val core: CoreBridge,
) {
    fun snapshot(): NetworkSnapshot = NetworkSnapshot(ssid = readSsid(), lanIp = readLanIp())

    /**
     * Snapshot iniziale + ri-lettura a ogni `network_snapshot_changed` del core.
     * Event-driven: gli hint partono da NetworkHintBridge (boot + network
     * callback), nessun timer periodico.
     */
    fun observe(): Flow<NetworkSnapshot> = core.events
        .filterIsInstance<CoreEvent.NetworkChanged>()
        .map { snapshot() }
        .onStart { emit(snapshot()) }

    private fun readSsid(): String? {
        return try {
            val wm = ctx.applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
                ?: return null
            @Suppress("DEPRECATION")
            val info = wm.connectionInfo ?: return null
            val raw = info.ssid?.trim('"')?.takeIf { it.isNotBlank() }
            if (raw == null || raw.equals("<unknown ssid>", ignoreCase = true)) null else raw
        } catch (_: Throwable) {
            null
        }
    }

    private fun readLanIp(): String? {
        return try {
            NetworkInterface.getNetworkInterfaces().toList()
                .asSequence()
                .filter { it.isUp && !it.isLoopback }
                .flatMap { it.inetAddresses.toList().asSequence() }
                .filterIsInstance<Inet4Address>()
                .map { it.hostAddress }
                .firstOrNull { !it.isNullOrBlank() && it != "127.0.0.1" }
        } catch (_: Throwable) {
            null
        }
    }
}
