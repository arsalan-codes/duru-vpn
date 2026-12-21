package dev.torbor.app

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.util.Log

/** One process-wide callback. Never treat our own VPN as an internet uplink. */
internal object PhysicalNetworks {
    private var registered = false

    @Synchronized
    fun observe(context: Context) {
        if (registered) return
        val cm = context.applicationContext.getSystemService(ConnectivityManager::class.java) ?: return
        val handler = Handler(Looper.getMainLooper())
        val request = NetworkRequest.Builder()
            .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
            .build()
        val callback = object : ConnectivityManager.NetworkCallback() {
            private val usable = mutableSetOf<Network>()
            private val validated = mutableSetOf<Network>()

            fun publish() {
                Tun2proxy.networkChanged(usable.isNotEmpty())
            }

            override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
                val verified = caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)
                if (verified) validated.add(network)
                // Some ISPs block Android's validation endpoints altogether.
                // Allow first use there, but honor a loss of prior validation.
                val suspended = Build.VERSION.SDK_INT >= 28 &&
                    !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_SUSPENDED)
                if (!suspended && !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_CAPTIVE_PORTAL)
                    && (verified || network !in validated)) {
                    usable.add(network)
                } else {
                    usable.remove(network)
                }
                publish()
            }

            override fun onLost(network: Network) {
                usable.remove(network)
                validated.remove(network)
                publish()
            }
        }
        try {
            cm.registerNetworkCallback(request, callback, handler)
            registered = true
            // No initial callback is delivered if the device starts offline.
            handler.postDelayed({ callback.publish() }, 500L)
        } catch (e: RuntimeException) {
            Log.w("Duru VPN", "Network monitoring unavailable", e)
        }
    }
}
