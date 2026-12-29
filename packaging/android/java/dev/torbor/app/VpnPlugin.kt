package dev.torbor.app

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.drawable.Drawable
import android.net.VpnService
import android.os.Build
import android.util.Base64 as AndroidBase64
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
import java.io.ByteArrayOutputStream

@TauriPlugin(
    permissions = [
        Permission(
            alias = "notifications",
            strings = ["android.permission.POST_NOTIFICATIONS"],
        ),
    ],
)
class VpnPlugin(private val activity: Activity) : Plugin(activity) {
    init { PhysicalNetworks.observe(activity.applicationContext) }

    @Command
    fun pasteSubscription(invoke: Invoke) {
        activity.runOnUiThread {
            try {
                check(activity.hasWindowFocus())
                val clipboard = activity.getSystemService(android.content.ClipboardManager::class.java)
                val clip = clipboard?.primaryClip
                val text = if (clip != null && clip.itemCount > 0) clip.getItemAt(0).text?.toString().orEmpty() else ""
                require(text.toByteArray().size <= 2097152)
                invoke.resolve(JSObject().apply { put("text", text) })
            } catch (_: Exception) {
                invoke.reject("Cannot paste this clipboard entry.")
            }
        }
    }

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
                    invoke.reject("Allow installs for Duru VPN, then tap Download and install again.")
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

    /**
     * Lists installed applications for the App Bypass picker. Package listing
     * and icon rendering can take a moment, so they run off the UI thread and
     * resolve back on it. The VPN package itself is never offered for
     * selection because it must always stay outside the tunnel.
     */
    @Command
    fun listApps(invoke: Invoke) {
        Thread({
            try {
                val payload = JSObject()
                payload.put("apps", installedApps())
                payload.put("supported", true)
                activity.runOnUiThread { invoke.resolve(payload) }
            } catch (err: Throwable) {
                activity.runOnUiThread {
                    invoke.reject("Unable to list installed apps: ${err.message ?: err}")
                }
            }
        }, "duru-vpn-list-apps").start()
    }

    @Suppress("DEPRECATION")
    private fun installedApps(): org.json.JSONArray {
        val manager = activity.packageManager
        val ownPackage = activity.packageName
        val apps = org.json.JSONArray()
        for (app in manager.getInstalledApplications(0)) {
            if (app.packageName == ownPackage) continue
            val label = runCatching { app.loadLabel(manager)?.toString() }
                .getOrNull()
                ?.trim()
                .orEmpty()
                .ifBlank { app.packageName }
            val system = (app.flags and ApplicationInfo.FLAG_SYSTEM) != 0
            var icon = ""
            try {
                icon = iconDataUri(app.loadIcon(manager))
            } catch (_: Throwable) {
                // Keep the app selectable even when its icon cannot be read.
            }
            apps.put(JSObject().apply {
                put("package", app.packageName)
                put("label", label)
                put("system", system)
                put("icon", icon)
            })
        }
        return apps
    }

    private fun iconDataUri(drawable: Drawable?): String {
        if (drawable == null) return ""
        val size = 48
        val bitmap = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        drawable.setBounds(0, 0, size, size)
        drawable.draw(canvas)
        val out = ByteArrayOutputStream()
        bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)
        bitmap.recycle()
        return "data:image/png;base64," +
            AndroidBase64.encodeToString(out.toByteArray(), AndroidBase64.NO_WRAP)
    }

    private var pendingStart: Invoke? = null

    @Command
    @Synchronized
    fun start(invoke: Invoke) {
        if (DuruVpnService.isRunning()) {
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
        val args = invoke.getArgs()
        val port = args.getInteger("socks_port", 19050)
        val engine = args.optString("engine", "")
        val mode = if (args.optString("mode", "exclude").equals("only", ignoreCase = true)) "only" else "exclude"
        val apps = ArrayList<String>()
        val array = args.optJSONArray("apps")
        if (array != null) {
            for (index in 0 until array.length()) {
                val value = array.optString(index, "").trim()
                if (value.isNotEmpty() && !apps.contains(value)) apps.add(value)
            }
        } else {
            for (value in args.optString("apps", "").split(',')) {
                val trimmed = value.trim()
                if (trimmed.isNotEmpty() && !apps.contains(trimmed)) apps.add(trimmed)
            }
        }
        val request = DuruVpnService.newStartRequest()
        try {
            val intent = Intent(activity, DuruVpnService::class.java).apply {
                action = DuruVpnService.ACTION_START
                putExtra(DuruVpnService.EXTRA_SOCKS_PORT, port)
                putStringArrayListExtra(DuruVpnService.EXTRA_BYPASS_APPS, apps)
                putExtra(DuruVpnService.EXTRA_BYPASS_MODE, mode)
                putExtra(DuruVpnService.EXTRA_ENGINE, engine)
                putExtra(DuruVpnService.EXTRA_REQUEST, request)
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
        DuruVpnService.cancelStartRequests()
        // Begin teardown immediately; stopService alone waits for the system
        // lifecycle callback and can race a concurrent update of the tunnel.
        DuruVpnService.requestStop()
        try {
            activity.stopService(Intent(activity, DuruVpnService::class.java))
            invoke.resolve(statusObject())
        } catch (err: Exception) {
            invoke.reject("cannot stop the VPN service: ${err.message}", err)
        }
    }

    @Command
    fun shareAddresses(invoke: Invoke) {
        Thread({
            try {
                val items = org.json.JSONArray()
                val seen = HashSet<String>()
                fun add(iface: String, address: String, label: String, primary: Boolean) {
                    if (address.isBlank()) return
                    val key = "$iface|$address"
                    if (!seen.add(key)) return
                    items.put(JSObject().apply {
                        put("interface", iface)
                        put("address", address)
                        put("label", label)
                        put("primary", primary)
                    })
                }
                val activeIfaces = HashSet<String>()
                val manager = activity.getSystemService(android.net.ConnectivityManager::class.java)
                if (manager != null) {
                    val active = manager.activeNetwork
                    for (network in manager.allNetworks) {
                        val caps = manager.getNetworkCapabilities(network) ?: continue
                        if (caps.hasTransport(android.net.NetworkCapabilities.TRANSPORT_VPN)) continue
                        val label = when {
                            caps.hasTransport(android.net.NetworkCapabilities.TRANSPORT_WIFI) -> "Wi-Fi"
                            caps.hasTransport(android.net.NetworkCapabilities.TRANSPORT_ETHERNET) -> "Ethernet"
                            else -> continue
                        }
                        val lp = manager.getLinkProperties(network) ?: continue
                        val iface = lp.interfaceName ?: label
                        val isPrimary = network == active
                        if (isPrimary) activeIfaces.add(iface)
                        for (link in lp.linkAddresses) {
                            val address = link.address
                            if (
                                address is java.net.Inet4Address &&
                                !address.isLoopbackAddress &&
                                !address.isLinkLocalAddress &&
                                address.isSiteLocalAddress
                            ) {
                                val host = address.hostAddress ?: continue
                                add(iface, host, label, isPrimary)
                            }
                        }
                    }
                }
                // Hotspot AP and USB tethering interfaces are not exposed as
                // internet networks; include their private IPv4 addresses too.
                val interfaces = java.net.NetworkInterface.getNetworkInterfaces()
                while (interfaces != null && interfaces.hasMoreElements()) {
                    val iface = interfaces.nextElement()
                    if (!iface.isUp || iface.isLoopback) continue
                    val name = iface.name ?: continue
                    val label = when {
                        name.startsWith("ap") || name.startsWith("swlan") ||
                            name.contains("softap", ignoreCase = true) || name.startsWith("br") -> "Hotspot"
                        name.startsWith("wlan") || name.startsWith("wifi") -> "Wi-Fi"
                        name.startsWith("eth") -> "Ethernet"
                        name.startsWith("rndis") || name.startsWith("usb") -> "USB tethering"
                        else -> continue
                    }
                    val addresses = iface.inetAddresses
                    while (addresses.hasMoreElements()) {
                        val address = addresses.nextElement()
                        if (
                            address is java.net.Inet4Address &&
                            !address.isLoopbackAddress &&
                            !address.isLinkLocalAddress &&
                            address.isSiteLocalAddress
                        ) {
                            add(name, address.hostAddress ?: continue, label, name in activeIfaces)
                        }
                    }
                }
                val payload = JSObject()
                payload.put("addresses", items)
                activity.runOnUiThread { invoke.resolve(payload) }
            } catch (err: Throwable) {
                activity.runOnUiThread {
                    invoke.reject("Unable to read local network addresses: ${err.message ?: err}")
                }
            }
        }, "duru-share-addresses").start()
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

    @Command
    fun control(invoke: Invoke) {
        val action = invoke.getArgs().optString("action")
        activity.runOnUiThread {
            when (action) {
                "mute", "unmute" -> activity.getSharedPreferences("vpn", 0).edit()
                    .putBoolean("sounds", action == "unmute").apply()
                "pause", "resume", "pause5" -> if (!DuruVpnService.control(action)) {
                    invoke.reject("The VPN is no longer active.")
                    return@runOnUiThread
                }
                else -> {
                    invoke.reject("Unknown VPN action")
                    return@runOnUiThread
                }
            }
            invoke.resolve(statusObject())
        }
    }

    @Command
    fun privacy(invoke: Invoke) {
        val action = invoke.getArgs().optString("action")
        if (action == "suggestions") {
            Thread({
                try {
                    val ops = activity.getSystemService(android.app.AppOpsManager::class.java)
                    @Suppress("DEPRECATION")
                    val granted = ops?.checkOpNoThrow(
                        android.app.AppOpsManager.OPSTR_GET_USAGE_STATS,
                        android.os.Process.myUid(), activity.packageName
                    ) == android.app.AppOpsManager.MODE_ALLOWED
                    val payload = JSObject()
                    payload.put("granted", granted)
                    if (granted) {
                        val usage = activity.getSystemService(android.app.usage.UsageStatsManager::class.java)
                            ?: error("Usage statistics unavailable")
                        val end = System.currentTimeMillis()
                        val start = end - 7 * 86400000L
                        // Only a ranked list of IDs crosses the local bridge.
                        val recent = usage.queryAndAggregateUsageStats(start, end).values
                            .filter { it.packageName != activity.packageName && it.lastTimeUsed >= start && it.totalTimeInForeground > 0 }
                            .sortedByDescending { it.totalTimeInForeground }
                            .take(32).map { it.packageName }
                        payload.put("recent", org.json.JSONArray(recent))
                    }
                    activity.runOnUiThread { invoke.resolve(payload) }
                } catch (_: Exception) {
                    activity.runOnUiThread { invoke.reject("Usage statistics unavailable") }
                }
            }, "duru-local-usage").start()
            return
        }
        val screens = when (action) {
            "vpn" -> listOf(android.provider.Settings.ACTION_VPN_SETTINGS)
            // The literal is the documented Private DNS settings action on
            // Android 9+; fall back to Wireless settings if unavailable.
            "private_dns" -> listOf(
                "android.settings.PRIVATE_DNS_SETTINGS",
                android.provider.Settings.ACTION_WIRELESS_SETTINGS,
            )
            "usage" -> listOf(android.provider.Settings.ACTION_USAGE_ACCESS_SETTINGS)
            else -> { invoke.reject("Unknown privacy action"); return }
        }
        activity.runOnUiThread {
            var lastError: Exception? = null
            var opened = false
            for (screen in screens) {
                try {
                    activity.startActivity(Intent(screen))
                    opened = true
                    break
                } catch (e: Exception) {
                    lastError = e
                }
            }
            if (opened) {
                invoke.resolve(JSObject())
            } else {
                invoke.reject("Open Android Settings manually to change this option: ${lastError?.message ?: ""}")
            }
        }
    }

    private fun statusObject(): JSObject {
        val result = JSObject()
        val counters = DuruVpnService.traffic()
        val sampledAt = android.os.SystemClock.elapsedRealtime()
        result.put("network", JSObject().apply {
            put("name", "VPN tunnel")
            put("tunnel", true)
            put("available", counters != null)
            put("sampledAt", sampledAt)
            if (counters != null) put("counterId", counters.generation)
            put("rx", counters?.rx ?: 0L)
            put("tx", counters?.tx ?: 0L)
            put("packets", counters?.packets ?: 0L)
            put("interfaces", runCatching { interfaces() }.getOrDefault(org.json.JSONArray()))
        })
        // Private DNS hostname bypasses the resolver a VpnService sets;
        // expose it so the UI can warn and open the system setting.
        val privateDns = runCatching {
            android.provider.Settings.Global.getString(
                activity.contentResolver, "private_dns_mode"
            )
        }.getOrNull()
        if (!privateDns.isNullOrBlank()) result.put("privateDns", privateDns)
        if (privateDns == "hostname") {
            val specifier = runCatching {
                android.provider.Settings.Global.getString(
                    activity.contentResolver, "private_dns_specifier"
                )
            }.getOrNull()
            if (!specifier.isNullOrBlank()) {
                result.put("privateDnsSpecifier", specifier.take(120))
            }
        }
        DuruVpnService.privacyStatus(result)
        result.put("paused", DuruVpnService.isPaused())
        // Paused with the TUN removed: internet is direct and unprotected.
        // resumeInMs is the auto-resume countdown for a timed pause.
        result.put("direct", DuruVpnService.isDirect())
        result.put("resumeInMs", DuruVpnService.resumeRemainingMs())
        result.put("sounds", activity.getSharedPreferences("vpn", 0).getBoolean("sounds", true))
        result.put("running", DuruVpnService.isRunning())
        result.put("stopping", DuruVpnService.isStopping())
        DuruVpnService.lastError?.let { result.put("error", it) }
        return result
    }
}
