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
import android.view.View
import android.widget.RemoteViews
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
 * The ongoing notification is rebuilt every second from the engine status file
 * and Android traffic counters, so it shows the active route, engine details,
 * live speed and uptime with a one-tap Disconnect action.
 */
class TorborVpnService : VpnService() {
    companion object {
        const val ACTION_START = "dev.torbor.app.vpn.START"
        const val ACTION_STOP = "dev.torbor.app.vpn.STOP"
        const val EXTRA_SOCKS_PORT = "socks_port"
        const val EXTRA_REQUEST = "request"
        const val EXTRA_ENGINE = "engine"
        const val EXTRA_BYPASS_APPS = "bypass_apps"
        const val EXTRA_BYPASS_MODE = "bypass_mode"

        private const val TAG = "DuruVpn"
        private const val CHANNEL_ID = "torbor-vpn"
        private const val NOTIFICATION_ID = 0x70B0
        private const val MTU = 1500

        private val running = AtomicBoolean(false)
        private val stopping = AtomicBoolean(false)
        private val tunnelGeneration = AtomicLong(0)
        private val startRequest = AtomicLong(0)

        @Volatile
        private var instance: TorborVpnService? = null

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
    private var downRate = 0L
    private var upRate = 0L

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
            lastRx = 0L
            lastTx = 0L
            lastTick = 0L
            downRate = 0L
            upRate = 0L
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
            }, "torbor-tun2proxy").also { it.start() }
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
        val notification = buildNotification()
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
            Thread(cleanup, "torbor-vpn-teardown").apply {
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
        val title: String,
        val subtitle: String,
        val state: String,
        val ready: Boolean,
        val progress: Int,
        val indeterminate: Boolean,
        val engine: String,
        val route: String,
        val proxy: String,
        val down: String,
        val up: String,
        val uptime: String,
    )

    private fun refreshNotification() {
        if (!running.get()) return
        updateRates()
        val manager = getSystemService(NotificationManager::class.java) ?: return
        manager.notify(NOTIFICATION_ID, buildNotification())
    }

    private fun buildNotification(): Notification {
        if (lastTick == 0L) updateRates()
        val model = currentModel()
        val collapsed = RemoteViews(packageName, R.layout.notification_vpn_collapsed)
        val expanded = RemoteViews(packageName, R.layout.notification_vpn)
        applyModel(collapsed, model, false)
        applyModel(expanded, model, true)

        val launch = packageManager.getLaunchIntentForPackage(packageName)
        val openPending = PendingIntent.getActivity(
            this,
            0,
            launch ?: Intent(),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val stopIntent = Intent(this, TorborVpnService::class.java).apply {
            action = ACTION_STOP
        }
        val stopPending = PendingIntent.getService(
            this,
            1,
            stopIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        collapsed.setOnClickPendingIntent(R.id.notif_root, openPending)
        expanded.setOnClickPendingIntent(R.id.notif_root, openPending)
        expanded.setOnClickPendingIntent(R.id.notif_action_stop, stopPending)

        val builder = Notification.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_torbor_vpn)
            .setContentTitle("Duru VPN · ${model.title}")
            .setContentText(model.subtitle)
            .setColor(getColor(R.color.notif_accent))
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setShowWhen(false)
            .setCategory(Notification.CATEGORY_SERVICE)
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .setContentIntent(openPending)
            .setCustomContentView(collapsed)
            .setCustomBigContentView(expanded)
            .addAction(
                Notification.Action.Builder(
                    android.graphics.drawable.Icon.createWithResource(this, R.drawable.ic_torbor_vpn),
                    "Disconnect",
                    stopPending,
                ).build(),
            )
        if (Build.VERSION.SDK_INT >= 31) {
            builder.setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
        }
        return builder.build()
    }

    private fun applyModel(view: RemoteViews, model: VpnModel, expanded: Boolean) {
        view.setTextViewText(R.id.notif_title, model.title)
        view.setTextViewText(R.id.notif_subtitle, model.subtitle)
        view.setTextViewText(R.id.notif_state, model.state)
        view.setInt(
            R.id.notif_state,
            "setBackgroundResource",
            if (model.ready) R.drawable.notif_pill_ok else R.drawable.notif_pill_wait,
        )
        view.setTextColor(
            R.id.notif_state,
            getColor(if (model.ready) R.color.notif_ok_text else R.color.notif_wait_text),
        )
        if (!expanded) return
        view.setTextViewText(R.id.notif_down, model.down)
        view.setTextViewText(R.id.notif_up, model.up)
        view.setTextViewText(R.id.notif_time, model.uptime)
        view.setTextViewText(R.id.notif_detail_engine, model.engine)
        view.setTextViewText(R.id.notif_detail_route, model.route)
        view.setTextViewText(R.id.notif_detail_proxy, model.proxy)
        if (model.ready) {
            view.setViewVisibility(R.id.notif_progress, View.GONE)
        } else {
            view.setViewVisibility(R.id.notif_progress, View.VISIBLE)
            view.setProgressBar(R.id.notif_progress, 100, model.progress, model.indeterminate)
        }
    }

    private fun readSnapshot(): JSONObject? {
        val path = statusPath
            ?: engineConfig?.optString("status_path")?.takeIf { it.isNotBlank() }
            ?: return null
        return runCatching { JSONObject(File(path).readText()) }.getOrNull()
    }

    private fun updateRates() {
        val now = SystemClock.elapsedRealtime()
        val rx = TrafficStats.getTotalRxBytes()
        val tx = TrafficStats.getTotalTxBytes()
        if (rx >= 0 && tx >= 0) {
            if (lastTick > 0 && now > lastTick) {
                val dt = (now - lastTick) / 1000.0
                downRate = ((rx - lastRx).coerceAtLeast(0) / dt).toLong()
                upRate = ((tx - lastTx).coerceAtLeast(0) / dt).toLong()
            }
            lastRx = rx
            lastTx = tx
            lastTick = now
        }
    }

    private fun currentModel(): VpnModel {
        val snap = readSnapshot()
        val cfg = engineConfig
        val backend = snap?.optString("backend")?.takeIf { it.isNotBlank() }
            ?: cfg?.optString("backend")?.takeIf { it.isNotBlank() }
            ?: "tor"
        val state = snap?.optString("state")?.takeIf { it.isNotBlank() } ?: "bootstrapping"
        val ready = state == "ready"
        val blocked = state == "blocked" || snap?.optBoolean("blocked", false) == true
        val fraction = ((snap?.optDouble("bootstrap_fraction", 0.0) ?: 0.0) * 100.0)
            .toInt().coerceIn(0, 100)
        val auto = snap?.optString("auto_route")?.takeIf { it.isNotBlank() }
        val aetherMode = snap?.optString("aether_mode")?.takeIf { it.isNotBlank() }
            ?: cfg?.optString("aether_mode")?.takeIf { it.isNotBlank() }
        val lanes = snap?.optInt("lanes", cfg?.optInt("lanes", 1) ?: 1) ?: 1
        val connectMode = snap?.optString("mode")?.takeIf { it.isNotBlank() }
            ?: cfg?.optString("connect_mode")?.takeIf { it.isNotBlank() }
            ?: "optimistic"
        val socks = snap?.optString("socks")?.takeIf { it.isNotBlank() }
            ?: cfg?.optString("socks")?.takeIf { it.isNotBlank() }
            ?: "127.0.0.1:19050"
        val bridges = snap?.optJSONObject("bridges")
        val bridgesActive = bridges?.optBoolean("active", false) == true
        val bridgeSummary = bridges?.optString("summary").orEmpty().takeIf { it.isNotBlank() }
        val autoSuffix = if (auto != null) " · Auto" else ""
        val configured = cfg?.optString("backend").orEmpty()

        var title = ""
        var subtitle = ""
        var engine = ""
        var route = ""
        when (if (configured == "chain" || backend == "chain") "chain" else backend) {
            "chain" -> {
                val raw = snap?.optString("aether_mode")?.takeIf { it.isNotBlank() }
                    ?: cfg?.optJSONArray("chain")?.let { arr ->
                        (0 until arr.length()).joinToString(" → ") { arr.optString(it) }
                    }
                    ?: aetherMode
                    ?: "chain"
                val hops = raw.split("→", "->").map { it.trim() }.filter { it.isNotEmpty() }
                val names = hops.joinToString(" → ") { engineLabel(it) }
                title = if (hops.size > 1) names else "Engine chain"
                subtitle = "${hops.size} hops · chained tunnel$autoSuffix"
                engine = "Engine chain · $names"
                route = "Device → $names → Internet"
            }
            "tor" -> {
                title = "Tor network"
                subtitle = (if (bridgesActive) "Bridged Tor · ${bridgeSummary ?: "bridges"}"
                    else "Direct Tor circuits") + autoSuffix
                val laneLabel = if (lanes == 1) "1 lane" else "$lanes lanes"
                val modeLabel = connectMode.replaceFirstChar { it.uppercase(Locale.US) }
                engine = "Arti embedded · $laneLabel · $modeLabel"
                route = if (bridgesActive) "Device → Tor via ${bridgeSummary ?: "bridges"} → Internet"
                    else "Device → Tor network → Internet"
            }
            "aether" -> {
                val modeKey = aetherMode
                    ?: cfg?.optString("aether_mode")?.takeIf { it.isNotBlank() }
                    ?: "aether"
                val protocol = cfg?.optString("aether_protocol")?.takeIf { it.isNotBlank() } ?: "masque"
                val scan = cfg?.optString("aether_scan")?.takeIf { it.isNotBlank() } ?: "balanced"
                val ip = cfg?.optString("aether_ip")?.takeIf { it.isNotBlank() } ?: "v4"
                val h2 = cfg?.optBoolean("aether_h2", false) == true
                title = when (modeKey) {
                    "aether-tor" -> "Aether → Tor"
                    "tor-aether" -> "Tor → Aether"
                    else -> "Aether WARP"
                }
                val transport = if (protocol == "masque") "MASQUE · ${if (h2) "HTTP/2" else "HTTP/3"}"
                    else protocol.uppercase(Locale.US)
                val ipLabel = ip.uppercase(Locale.US)
                subtitle = "$transport · $scan scan · $ipLabel$autoSuffix"
                engine = "Aether engine · $transport · $scan scan · $ipLabel"
                route = when (modeKey) {
                    "aether-tor" -> "Device → WARP → Tor → Internet"
                    "tor-aether" -> "Device → Tor → WARP → Internet"
                    else -> "Device → WARP → Internet"
                }
            }
            "proton" -> {
                title = "Proton VPN"
                subtitle = "WireGuard tunnel$autoSuffix"
                engine = "Proton WireGuard · in-tunnel agent"
                route = "Device → Proton VPN → Internet"
            }
            "psiphon" -> {
                val region = cfg?.optString("psiphon_region")?.takeIf { it.isNotBlank() }
                    ?: "Automatic region"
                val proto = cfg?.optString("psiphon_protocol")?.takeIf { it.isNotBlank() } ?: "auto"
                title = "Psiphon"
                subtitle = "$region · $proto protocol$autoSuffix"
                engine = "Psiphon tunnel core"
                route = "Device → Psiphon network → Internet"
            }
            "xray", "sing-box" -> {
                val label = engineLabel(backend)
                title = label
                subtitle = "Personal server library$autoSuffix"
                engine = "$label core · selected server"
                route = "Device → $label server → Internet"
            }
            else -> {
                val label = engineLabel(backend)
                title = label
                subtitle = "Secure tunnel active$autoSuffix"
                engine = label
                route = "Device → $label → Internet"
            }
        }
        val finalSubtitle = if (ready) subtitle else when {
            blocked -> "Slow connection · retrying$autoSuffix"
            fraction > 0 -> "Connecting · $fraction%$autoSuffix"
            else -> "Connecting…$autoSuffix"
        }
        val stateLabel = when {
            ready -> "CONNECTED"
            blocked -> "BLOCKED"
            else -> "CONNECTING"
        }
        val startedAt = snap?.optLong("started_at", 0L) ?: 0L
        val uptime = if (startedAt > 0) {
            formatDuration(System.currentTimeMillis() / 1000 - startedAt)
        } else {
            "--:--"
        }
        return VpnModel(
            title = title,
            subtitle = finalSubtitle,
            state = stateLabel,
            ready = ready,
            progress = fraction,
            indeterminate = snap == null || fraction <= 0,
            engine = engine,
            route = route,
            proxy = socks,
            down = if (lastTick > 0) formatRate(downRate) else "—",
            up = if (lastTick > 0) formatRate(upRate) else "—",
            uptime = uptime,
        )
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

    private fun formatDuration(totalSeconds: Long): String {
        val seconds = totalSeconds.coerceAtLeast(0)
        val hours = seconds / 3600
        val minutes = (seconds % 3600) / 60
        val secs = seconds % 60
        return if (hours > 0) String.format(Locale.US, "%d:%02d:%02d", hours, minutes, secs)
        else String.format(Locale.US, "%02d:%02d", minutes, secs)
    }
}
