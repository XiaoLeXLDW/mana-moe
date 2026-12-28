package moe.mana.app.data

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import moe.mana.app.Pairing
import moe.mana.app.model.LocalAppConfig
import java.io.IOException
import java.net.HttpURLConnection
import java.net.Proxy
import java.net.URL

internal fun String.isCleartextLan(): Boolean = startsWith("http://", ignoreCase = true) &&
    !Pairing.isLoopback(this)

// A private IP and a public health response cannot identify a trusted network. Only a
// foreground confirmation grants this process access to one specific Android Network.
internal class TrustedLan(context: Context) {
    private val connectivity = context.applicationContext.getSystemService(ConnectivityManager::class.java)

    fun activeLan(): Network? {
        val manager = connectivity ?: return null
        val network = manager.activeNetwork ?: return null
        val caps = manager.getNetworkCapabilities(network) ?: return null
        if (caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) ||
            caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN) ||
            !(caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ||
                caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET))
        ) return null
        return network
    }

    // Only the exchange may use this network until the PC has returned a valid token.
    fun openPairing(url: URL, network: Network?): HttpURLConnection {
        if (network == null || network != activeLan()) throw IOException("当前局域网不可用")
        return network.openConnection(url, Proxy.NO_PROXY) as HttpURLConnection
    }

    fun confirm(config: LocalAppConfig, pairedNetwork: Network? = null) {
        grant = if (config.allowCleartextLan && config.lanBaseUrl.isCleartextLan()) {
            (pairedNetwork ?: activeLan())?.let { Grant(config.pairingRevision, it) }
        } else null
    }

    private fun network(revision: Long): Network? =
        grant?.takeIf { it.revision == revision && it.network == activeLan() }?.network

    fun allowed(config: LocalAppConfig): Boolean = config.allowCleartextLan && network(config.pairingRevision) != null

    fun open(url: URL, revision: Long): HttpURLConnection {
        val confirmed = checkNotNull(network(revision)) { "请重新确认当前局域网" }
        return confirmed.openConnection(url, Proxy.NO_PROXY) as HttpURLConnection
    }

    private data class Grant(val revision: Long, val network: Network)

    companion object {
        @Volatile private var grant: Grant? = null
    }
}
