package dev.torbor.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.net.TrafficStats
import android.net.VpnService
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.util.Log
import org.json.JSONObject
import java.io.File
import java.util.Locale
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

/**
 * Builds the system TUN device and hands its descriptor to tun2proxy.
 *
 * Tor itself runs in the same process but is excluded from the tunnel with
 * addDisallowedApplication(), so tun2proxy can reach the local SOCKS port and
 * the engine can reach relays/bridges directly. All other apps are routed
 * through the TUN device by default, with per-app split tunneling selected in
 * App Bypass (exclude selected apps, or route only selected apps). There is
 * no fallback route, so a dead engine results in no connectivity rather than
 * a leak.
 *
 * Android owns the notification layout, chronometer and disconnect action.
 * Only post changes to the route, state or app transfer rates.
 */
class DuruVpnService : VpnService() {
    companion object {
        const val ACTION_START = "dev.torbor.app.vpn.START"
        const val ACTION_STOP = "dev.torbor.app.vpn.STOP"
        const val EXTRA_SOCKS_PORT = "socks_port"
        const val EXTRA_REQUEST = "request"
        const val EXTRA_ENGINE = "engine"
        const val EXTRA_BYPASS_APPS = "bypass_apps"
        const val EXTRA_BYPASS_MODE = "bypass_mode"

        private const val TAG = "DuruVpn"
        private const val CHANNEL_ID = "duru-vpn"
        private const val NOTIFICATION_ID = 0x70B0
        private const val MTU = 1500

        private val running = AtomicBoolean(false)
        private val stopping = AtomicBoolean(false)
        private val tunnelGeneration = AtomicLong(0)
        private val startRequest = AtomicLong(0)

        @Volatile
        private var instance: DuruVpnService? = null

        fun newStartRequest(): Long {
            lastError = null
            return startRequest.incrementAndGet()
        }
        fun cancelStartRequests() { startRequest.incrementAndGet() }
        fun isStopping(): Boolean = stopping.get()

        /** Start teardown immediately instead of waiting for onDestroy. */
        fun requestStop() {
            cancelStartRequests()
            instance?.stopFromAnyThread()
        }

        @Volatile
        var lastError: String? = null
            private set

        fun isRunning(): Boolean = running.get()
    }

    private var tun: ParcelFileDescriptor? = null
    private var worker: Thread? = null
    @Volatile
    private var activeGeneration = 0L

    private val handler = Handler(Looper.getMainLooper())
    private var engineConfig: JSONObject? = null
    private var statusPath: String? = null
    private var lastRx = 0L
    private var lastTx = 0L
    private var lastTick = 0L
    private var connectedAt = 0L
    private var lastNotification: VpnModel? = null

    private val ticker = object : Runnable {
        override fun run() {
            if (!running.get()) return
            refreshNotification()
            handler.postDelayed(this, 1000L)
        }
    }

    private val stopWatchdog = Runnable { stopping.set(false) }

    override fun onCreate() {
        super.onCreate()
        instance = this
    }

    private fun stopFromAnyThread() {
        if (Looper.myLooper() == Looper.getMainLooper()) {
            stopTunnel()
        } else {
            handler.post { stopTunnel() }
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> {
                cancelStartRequests()
                stopTunnel()
            }
            ACTION_START -> {
                engineConfig = intent.getStringExtra(EXTRA_ENGINE)
                    ?.let { raw -> runCatching { JSONObject(raw) }.getOrNull() }
                statusPath = engineConfig?.optString("status_path")?.takeIf { it.isNotBlank() }
                // startForegroundService requires a prompt foreground notification,
                // even if a simultaneous Disconnect invalidated the queued intent.
                createChannel()
                startForegroundCompat()
                if (intent.getLongExtra(EXTRA_REQUEST, -1) == startRequest.get()) {
                    val bypassApps = intent.getStringArrayListExtra(EXTRA_BYPASS_APPS)
                        ?: intent.getStringExtra("bypassApps")
                            .orEmpty()
                            .split(',')
                            .map { it.trim() }
                            .filter { it.isNotEmpty() }
                    startTunnel(
                        intent.getIntExtra(EXTRA_SOCKS_PORT, 19050),
                        bypassApps,
                        intent.getStringExtra(EXTRA_BYPASS_MODE) ?: "exclude",
                    )
                } else if (activeGeneration == 0L) {
                    stopSelf(startId)
                }
            }
            else -> if (!running.get()) stopSelf()
        }
        return START_NOT_STICKY
    }

    @Synchronized
    private fun startTunnel(port: Int, bypassApps: List<String>, bypassMode: String) {
        if (stopping.get()) {
            lastError = "the VPN is still shutting down; try again"
            stopSelf()
            return
        }
        if (running.get()) return
        lastError = null

        try {
            val builder = Builder()
                .setSession("Duru VPN")
                .setMtu(MTU)
                .addAddress("10.111.222.1", 24)
                .addAddress("fd00:0:0:0:0:0:0:1", 128)
                .addRoute("0.0.0.0", 0)
                .addRoute("::", 0)
                .addDnsServer("10.111.222.2")
                .setBlocking(true)
            if (Build.VERSION.SDK_INT >= 29) {
                builder.setMetered(false)
            }
            val selected = bypassApps
                .asSequence()
                .map { it.trim() }
                .filter { it.isNotEmpty() && it != packageName }
                .distinct()
                .toList()
            if (bypassMode == "only") {
                // VPN-only split tunneling: route just the chosen apps into
                // the tunnel. Duru VPN itself is not in the allowed list, so its
                // engine and tun2proxy sockets stay on the normal network.
                var applied = 0
                for (app in selected) {
                    try {
                        builder.addAllowedApplication(app)
                        applied++
                    } catch (_: PackageManager.NameNotFoundException) {
                        Log.w(TAG, "Skipping uninstalled VPN-only app: $app")
                    }
                }
                if (applied == 0) {
                    lastError = "Select at least one installed app for VPN-only mode"
                    running.set(false)
                    stopSelf()
                    return
                }
            } else {
                // Keep the engine, its SOCKS listener and tun2proxy's own
                // sockets outside the tunnel. Also exclude selected apps;
                // packages uninstalled since selection are skipped instead of
                // failing the whole VPN connection.
                builder.addDisallowedApplication(packageName)
                for (app in selected) {
                    try {
                        builder.addDisallowedApplication(app)
                    } catch (_: PackageManager.NameNotFoundException) {
                        Log.w(TAG, "Skipping uninstalled bypass app: $app")
                    }
                }
            }
            val descriptor = builder.establish()
                ?: throw IllegalStateException("VpnService.establish() returned null")
            tun = descriptor
            running.set(true)
            lastTick = 0L
            connectedAt = 0L
            lastNotification = null
            val fd = descriptor.fd
            val generation = tunnelGeneration.incrementAndGet()
            activeGeneration = generation
            worker = Thread({
                var code = 0
                try {
                    // Blocks until the forwarder is stopped or fails.
                    code = Tun2proxy.start(fd, port, MTU, generation)
                } catch (err: Throwable) {
                    lastError = "tun2proxy failed to start: ${err.message ?: err}"
                    code = -1
                }
                if (activeGeneration == generation && running.get()) {
                    if (code != 0) {
                        lastError = "tun2proxy exited with code $code"
                    } else {
                        lastError = "tun2proxy exited unexpectedly"
                    }
                    mainExecutorCompat { stopTunnel(generation) }
                }
            }, "duru-vpn-tun2proxy").also { it.start() }
            handler.removeCallbacks(ticker)
            handler.post(ticker)
        } catch (err: Exception) {
            lastError = err.message ?: err.toString()
            running.set(false)
            try {
                tun?.close()
            } catch (_: Throwable) {
            }
            tun = null
            stopSelf()
        }
    }

    private fun startForegroundCompat() {
        val notification = buildNotification(currentModel(null, null))
        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(
                NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE,
            )
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    private fun mainExecutorCompat(action: () -> Unit) {
        handler.post { action() }
    }

    @Synchronized
    private fun stopTunnel(expectedGeneration: Long = activeGeneration) {
        val generation = activeGeneration
        if (generation == 0L || generation != expectedGeneration) return
        if (!stopping.compareAndSet(false, true)) return
        handler.removeCallbacks(ticker)
        running.set(false)
        // Notification disconnect and OS revocation must cancel a paused
        // engine even if the webview is suspended.
        Tun2proxy.cancelEngine()
        activeGeneration = 0L
        val thread = worker
        val descriptor = tun
        worker = null
        tun = null

        // Remove the foreground notification promptly, then tear the native
        // forwarder down off the main thread: JNI stop only cancels its token.
        try {
            if (Build.VERSION.SDK_INT >= 24) {
                stopForeground(STOP_FOREGROUND_REMOVE)
            } else {
                @Suppress("DEPRECATION")
                stopForeground(true)
            }
        } catch (_: Throwable) {
        }
        getSystemService(NotificationManager::class.java)?.cancel(NOTIFICATION_ID)
        stopSelf()

        val cleanup = Runnable {
            try {
                try {
                    Tun2proxy.stop(generation)
                } catch (_: Throwable) {
                    // The native library may not be loaded if startup failed early.
                }
                if (thread != null && thread !== Thread.currentThread()) {
                    try {
                        thread.join(2000)
                    } catch (_: InterruptedException) {
                    }
                }
            } finally {
                try {
                    descriptor?.close()
                } catch (_: Throwable) {
                }
                handler.removeCallbacks(stopWatchdog)
                stopping.set(false)
            }
        }
        handler.removeCallbacks(stopWatchdog)
        handler.postDelayed(stopWatchdog, 3500L)
        if (thread != null && thread === Thread.currentThread()) {
            cleanup.run()
        } else {
            Thread(cleanup, "duru-vpn-teardown").apply {
                isDaemon = true
                start()
            }
        }
    }

    override fun onRevoke() {
        stopTunnel()
        super.onRevoke()
    }

    override fun onDestroy() {
        handler.removeCallbacks(ticker)
        stopTunnel()
        getSystemService(NotificationManager::class.java)?.cancel(NOTIFICATION_ID)
        if (instance === this) instance = null
        super.onDestroy()
    }

    private fun createChannel() {
        val manager = getSystemService(NotificationManager::class.java) ?: return
        val channel = NotificationChannel(
            CHANNEL_ID,
            "VPN connection",
            NotificationManager.IMPORTANCE_LOW,
        ).apply {
            description = "Live route, speed and controls for the active tunnel"
            setShowBadge(false)
            enableVibration(false)
            setSound(null, null)
        }
        manager.createNotificationChannel(channel)
    }

    // -----------------------------------------------------------------------
    // Live notification
    // -----------------------------------------------------------------------

    private data class VpnModel(
        val route: String,
        val state: String,
        val detail: String,
        val since: Long,
        val progress: Int?,
    )

    private fun refreshNotification() {
        if (!running.get()) return
        val model = currentModel(readSnapshot(), sampleRates())
        if (model == lastNotification) return
        val manager = getSystemService(NotificationManager::class.java) ?: return
        manager.notify(NOTIFICATION_ID, buildNotification(model))
        lastNotification = model
    }

    private fun buildNotification(model: VpnModel): Notification {
        val launch = packageManager.getLaunchIntentForPackage(packageName)
        val openPending = PendingIntent.getActivity(
            this,
            0,
            launch ?: Intent(),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val stopIntent = Intent(this, DuruVpnService::class.java).apply {
            action = ACTION_STOP
        }
        val stopPending = PendingIntent.getService(
            this,
            1,
            stopIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val builder = Notification.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_duru_vpn)
            .setContentTitle(model.route)
            .setSubText(model.state)
            .setContentText(model.detail)
            // Let long chains wrap in the expanded body. The system reserves
            // space for its own action row even at large font scales.
            .setStyle(Notification.BigTextStyle()
                .setBigContentTitle("")
                .bigText("${model.route}\n${model.detail}"))
            .setColor(getColor(R.color.notif_accent))
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setWhen(model.since)
            .setShowWhen(model.since > 0)
            .setUsesChronometer(model.since > 0)
            .setCategory(Notification.CATEGORY_SERVICE)
            .setVisibility(Notification.VISIBILITY_PRIVATE)
            .setContentIntent(openPending)
            .addAction(
                Notification.Action.Builder(
                    android.graphics.drawable.Icon.createWithResource(this, R.drawable.ic_duru_vpn),
                    "Disconnect",
                    stopPending,
                ).build(),
            )
        model.progress?.let { builder.setProgress(100, it, it == 0) }
        if (Build.VERSION.SDK_INT >= 31) {
            builder.setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
        }
        return builder.build()
    }

    private fun readSnapshot(): JSONObject? {
        val path = statusPath
            ?: engineConfig?.optString("status_path")?.takeIf { it.isNotBlank() }
            ?: return null
        return runCatching { JSONObject(File(path).readText()) }.getOrNull()
    }

    private fun sampleRates(): String? {
        // Device totals also include bypassed apps and virtual interfaces.
        val uid = android.os.Process.myUid()
        val now = SystemClock.elapsedRealtime()
        val rx = TrafficStats.getUidRxBytes(uid)
        val tx = TrafficStats.getUidTxBytes(uid)
        if (rx < 0 || tx < 0) {
            lastTick = 0L
            return null
        }
        val dt = (now - lastTick) / 1000.0
        val rates = if (lastTick > 0 && dt > 0 && rx >= lastRx && tx >= lastTx) {
            val down = formatRate(((rx - lastRx) / dt).toLong())
            val up = formatRate(((tx - lastTx) / dt).toLong())
            "↓ $down    ↑ $up"
        } else null
        lastRx = rx
        lastTx = tx
        lastTick = now
        return rates
    }

    // JSONObject.optString can return the literal "null" for nullable Rust fields.
    private fun JSONObject?.text(key: String): String? =
        (this?.opt(key) as? String)?.trim()?.takeIf { it.isNotEmpty() }

    private fun routeLabel(snap: JSONObject?): String {
        val cfg = engineConfig
        val backend = snap.text("backend") ?: cfg.text("backend") ?: "auto"
        val mode = snap.text("aether_mode") ?: cfg.text("aether_mode")
        val route = when {
            backend == "chain" || cfg.text("backend") == "chain" -> {
                val live = snap.text("aether_mode")?.split("→", "->")
                val hops = live?.takeIf { it.size > 1 } ?: cfg?.optJSONArray("chain")?.let { arr ->
                    (0 until arr.length()).map { arr.optString(it) }
                }
                hops.orEmpty().filter { it.isNotBlank() }.joinToString(" → ") {
                    if (it.trim() == "proton") "Proton" else engineLabel(it)
                }.ifEmpty { "Engine chain" }
            }
            backend == "aether" -> when (mode) {
                "aether-tor" -> "Aether → Tor"
                "tor-aether" -> "Tor → Aether"
                else -> "Aether WARP"
            }
            backend == "tor" && snap?.optJSONObject("bridges")?.optBoolean("active") == true -> "Tor · Bridge"
            else -> engineLabel(backend)
        }
        return if (backend != "auto" && snap.text("auto_route") != null) "Auto · $route" else route
    }

    private fun currentModel(snap: JSONObject?, rates: String?): VpnModel {
        val state = snap.text("state")
        if (state == "paused" || state == "retrying") {
            connectedAt = 0L
            val waiting = state == "paused"
            return VpnModel(routeLabel(snap), if (waiting) "Paused" else "Reconnecting",
                if (waiting) "Waiting for internet" else "Trying again…", 0L, null)
        }
        val blocked = state == "blocked" || snap?.optBoolean("blocked") == true
        val ready = state == "ready" && !blocked
        val progress = ((snap?.optDouble("bootstrap_fraction", 0.0) ?: 0.0) * 100)
            .toInt().coerceIn(0, 100)
        if (!ready) connectedAt = 0L
        else if (connectedAt == 0L) connectedAt = System.currentTimeMillis()
        val label = when {
            blocked -> "Blocked"
            ready -> "Connected"
            else -> "Connecting"
        }
        val detail = when {
            blocked -> "Route unavailable"
            ready -> rates ?: "Tunnel active"
            progress in 1..99 -> "Establishing tunnel · $progress%"
            else -> "Establishing tunnel…"
        }
        return VpnModel(routeLabel(snap), label, detail, connectedAt,
            if (ready || blocked) null else progress)
    }

    private fun engineLabel(raw: String): String = when (raw.trim().lowercase(Locale.US)) {
        "tor" -> "Tor"
        "aether" -> "Aether"
        "psiphon" -> "Psiphon"
        "xray" -> "Xray"
        "sing-box", "singbox" -> "sing-box"
        "proton" -> "Proton VPN"
        "auto" -> "Automatic"
        else -> raw.trim().replaceFirstChar { it.uppercase(Locale.US) }
    }

    private fun formatRate(bytesPerSecond: Long): String {
        if (bytesPerSecond <= 0) return "0 B/s"
        val units = arrayOf("B/s", "KB/s", "MB/s", "GB/s")
        var value = bytesPerSecond.toDouble()
        var unit = 0
        while (value >= 1024 && unit < units.size - 1) {
            value /= 1024
            unit += 1
        }
        return if (unit == 0) "${value.toLong()} ${units[unit]}"
        else String.format(Locale.US, "%.1f %s", value, units[unit])
    }
}
