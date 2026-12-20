package dev.torbor.app

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.net.VpnService
import android.os.Build
import androidx.activity.result.ActivityResult
import androidx.core.content.ContextCompat
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin

@TauriPlugin(
    permissions = [
        Permission(
            alias = "notifications",
            strings = ["android.permission.POST_NOTIFICATIONS"],
        ),
    ],
)
class VpnPlugin(private val activity: Activity) : Plugin(activity) {
    @Command
    fun openExternal(invoke: Invoke) {
        try {
            val value = invoke.getArgs().optString("value", "")
            val view = Intent(Intent.ACTION_VIEW)
            if (invoke.getArgs().optString("kind", "") == "apk") {
                val file = java.io.File(value).canonicalFile
                require(file.parentFile == java.io.File(activity.cacheDir, "updates").canonicalFile)
                require(file.isFile && file.name.endsWith(".apk"))
                if (Build.VERSION.SDK_INT >= 26 && !activity.packageManager.canRequestPackageInstalls()) {
                    activity.startActivity(Intent(android.provider.Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                        android.net.Uri.parse("package:" + activity.packageName)))
                    invoke.reject("Allow installs for Torbor, then tap Download and install again.")
                    return
                }
                val uri = androidx.core.content.FileProvider.getUriForFile(
                    activity, activity.packageName + ".fileprovider", file)
                view.setDataAndType(uri, "application/vnd.android.package-archive")
                view.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            } else {
                val uri = android.net.Uri.parse(value)
                require(uri.scheme == "https" && uri.host in listOf("github.com", "account.proton.me", "account.protonvpn.com"))
                view.data = uri
            }
            activity.startActivity(view)
            invoke.resolve(JSObject())
        } catch (e: Exception) {
            invoke.reject("Unable to open the browser or installer")
        }
    }

    private var pendingStart: Invoke? = null

    @Command
    @Synchronized
    fun start(invoke: Invoke) {
        if (TorborVpnService.isRunning()) {
            invoke.resolve(statusObject())
            return
        }
        pendingStart?.reject("VPN start was replaced")
        pendingStart = invoke
        if (
            Build.VERSION.SDK_INT >= 33 &&
            ContextCompat.checkSelfPermission(activity, Manifest.permission.POST_NOTIFICATIONS) !=
            PackageManager.PERMISSION_GRANTED
        ) {
            requestPermissionForAlias("notifications", invoke, "notificationPermission")
            return
        }
        begin(invoke)
    }

    @PermissionCallback
    @Synchronized
    private fun notificationPermission(invoke: Invoke) {
        if (pendingStart !== invoke) return
        // The tunnel works without the notification permission; Android just
        // hides the ongoing notification.
        begin(invoke)
    }

    private fun begin(invoke: Invoke) {
        val prepare = VpnService.prepare(activity)
        if (prepare != null) {
            startActivityForResult(invoke, prepare, "vpnPermission")
        } else {
            launch(invoke)
        }
    }

    @ActivityCallback
    @Synchronized
    private fun vpnPermission(invoke: Invoke, result: ActivityResult) {
        if (pendingStart !== invoke) return
        if (result.resultCode == Activity.RESULT_OK) {
            launch(invoke)
        } else {
            pendingStart = null
            invoke.reject("VPN permission was denied")
        }
    }

    private fun launch(invoke: Invoke) {
        if (pendingStart !== invoke) return
        pendingStart = null
        val port = invoke.getArgs().getInteger("socks_port", 19050)
        val engine = invoke.getArgs().optString("engine", "")
        val request = TorborVpnService.newStartRequest()
        try {
            val intent = Intent(activity, TorborVpnService::class.java).apply {
                action = TorborVpnService.ACTION_START
                putExtra(TorborVpnService.EXTRA_SOCKS_PORT, port)
                putExtra("bypassApps", invoke.getArgs().optString("apps", ""))
                putExtra(TorborVpnService.EXTRA_ENGINE, engine)
                putExtra(TorborVpnService.EXTRA_REQUEST, request)
            }
            ContextCompat.startForegroundService(activity, intent)
            invoke.resolve(JSObject().apply { put("running", false) })
        } catch (err: Exception) {
            invoke.reject("cannot start the VPN service: ${err.message}", err)
        }
    }

    @Command
    @Synchronized
    fun stop(invoke: Invoke) {
        val pending = pendingStart
        pendingStart = null
        pending?.reject("VPN start was cancelled")
        TorborVpnService.cancelStartRequests()
        // Begin teardown immediately; stopService alone waits for the system
        // lifecycle callback and can race a concurrent update of the tunnel.
        TorborVpnService.requestStop()
        try {
            activity.stopService(Intent(activity, TorborVpnService::class.java))
            invoke.resolve(statusObject())
        } catch (err: Exception) {
            invoke.reject("cannot stop the VPN service: ${err.message}", err)
        }
    }

    @Command
    fun status(invoke: Invoke) {
        invoke.resolve(statusObject())
    }

    private fun interfaces(): org.json.JSONArray {
        val manager = activity.getSystemService(android.net.ConnectivityManager::class.java)
            ?: return org.json.JSONArray()
        val items = org.json.JSONArray()
        for (network in manager.allNetworks) {
            val caps = manager.getNetworkCapabilities(network) ?: continue
            if (!caps.hasCapability(android.net.NetworkCapabilities.NET_CAPABILITY_INTERNET)) continue
            val label = when {
                caps.hasTransport(android.net.NetworkCapabilities.TRANSPORT_VPN) -> continue
                caps.hasTransport(android.net.NetworkCapabilities.TRANSPORT_WIFI) -> "Wi-Fi"
                caps.hasTransport(android.net.NetworkCapabilities.TRANSPORT_CELLULAR) -> "Cellular"
                caps.hasTransport(android.net.NetworkCapabilities.TRANSPORT_ETHERNET) -> "Ethernet"
                else -> continue
            }
            val name = manager.getLinkProperties(network)?.interfaceName ?: label
            items.put(JSObject().apply {
                put("name", name)
                put("label", label)
                put("primary", network == manager.activeNetwork)
                put("metered", !caps.hasCapability(android.net.NetworkCapabilities.NET_CAPABILITY_NOT_METERED))
                put("validated", caps.hasCapability(android.net.NetworkCapabilities.NET_CAPABILITY_VALIDATED))
            })
        }
        return items
    }

    private fun statusObject(): JSObject {
        val result = JSObject()
        val rx = android.net.TrafficStats.getTotalRxBytes()
        val tx = android.net.TrafficStats.getTotalTxBytes()
        val down = android.net.TrafficStats.getTotalRxPackets()
        val up = android.net.TrafficStats.getTotalTxPackets()
        if (minOf(rx, tx) >= 0L) {
            result.put("network", JSObject().apply {
                put("name", "All interfaces")
                put("interfaces", runCatching { interfaces() }.getOrDefault(org.json.JSONArray()))
                put("rx", rx)
                put("tx", tx)
                put("packets", if (down >= 0 && up >= 0) down + up else 0L)
                put("packetStats", down >= 0 && up >= 0)
            })
        }
        result.put("running", TorborVpnService.isRunning())
        result.put("stopping", TorborVpnService.isStopping())
        TorborVpnService.lastError?.let { result.put("error", it) }
        return result
    }
}
