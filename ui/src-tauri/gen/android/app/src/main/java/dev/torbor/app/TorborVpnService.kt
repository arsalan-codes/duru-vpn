package dev.torbor.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.VpnService
import android.os.Build
import android.os.ParcelFileDescriptor
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

/**
 * Builds the system TUN device and hands its descriptor to tun2proxy.
 *
 * Tor itself runs in the same process but is excluded from the tunnel with
 * addDisallowedApplication(), so tun2proxy can reach the local SOCKS port and
 * the engine can reach relays/bridges directly. All other apps are routed
 * through the TUN device; there is no fallback route, so a dead engine results
 * in no connectivity rather than a leak.
 */
class TorborVpnService : VpnService() {
    companion object {
        const val ACTION_START = "dev.torbor.app.vpn.START"
        const val ACTION_STOP = "dev.torbor.app.vpn.STOP"
        const val EXTRA_SOCKS_PORT = "socks_port"
        const val EXTRA_REQUEST = "request"

        private const val CHANNEL_ID = "torbor-vpn"
        private const val NOTIFICATION_ID = 0x70B0
        private const val MTU = 1500

        private val running = AtomicBoolean(false)
        private val stopping = AtomicBoolean(false)
        private val tunnelGeneration = AtomicLong(0)
        private val startRequest = AtomicLong(0)

        fun newStartRequest(): Long {
            lastError = null
            return startRequest.incrementAndGet()
        }
        fun cancelStartRequests() { startRequest.incrementAndGet() }
        fun isStopping(): Boolean = stopping.get()

        @Volatile
        var lastError: String? = null
            private set

        fun isRunning(): Boolean = running.get()
    }

    private var tun: ParcelFileDescriptor? = null
    private var worker: Thread? = null
    @Volatile
    private var activeGeneration = 0L

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> stopTunnel()
            ACTION_START -> {
                // startForegroundService requires a prompt foreground notification,
                // even if a simultaneous Disconnect invalidated the queued intent.
                createChannel()
                startForegroundCompat()
                if (intent.getLongExtra(EXTRA_REQUEST, -1) == startRequest.get()) {
                    startTunnel(intent.getIntExtra(EXTRA_SOCKS_PORT, 19050), intent.getStringExtra("bypassApps").orEmpty())
                } else if (activeGeneration == 0L) {
                    stopSelf(startId)
                }
            }
            else -> if (!running.get()) stopSelf()
        }
        return START_NOT_STICKY
    }

    @Synchronized
    private fun startTunnel(port: Int, bypassApps: String) {
        if (stopping.get()) {
            lastError = "the VPN is still shutting down; try again"
            stopSelf()
            return
        }
        if (running.get()) return
        lastError = null

        try {
            val builder = Builder()
                .setSession("Torbor")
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
            // Keep the engine, its SOCKS listener and tun2proxy's own sockets
            // outside the tunnel. Also exclude the selected applications.
            builder.addDisallowedApplication(packageName)
            for (app in bypassApps.split(',').distinct()) {
                if (app.isBlank() || app == packageName) continue
                try {
                    builder.addDisallowedApplication(app)
                } catch (_: android.content.pm.PackageManager.NameNotFoundException) {
                    throw IllegalArgumentException("Unknown bypass package: $app")
                }
            }
            val descriptor = builder.establish()
                ?: throw IllegalStateException("VpnService.establish() returned null")
            tun = descriptor
            running.set(true)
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
        android.os.Handler(mainLooper).post { action() }
    }

    @Synchronized
    private fun stopTunnel(expectedGeneration: Long = activeGeneration) {
        val generation = activeGeneration
        if (generation == 0L || generation != expectedGeneration) return
        if (!stopping.compareAndSet(false, true)) return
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
                        thread.join(2500)
                    } catch (_: InterruptedException) {
                    }
                }
            } finally {
                try {
                    descriptor?.close()
                } catch (_: Throwable) {
                }
                stopping.set(false)
            }
        }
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
        stopTunnel()
        super.onDestroy()
    }

    private fun createChannel() {
        if (Build.VERSION.SDK_INT < 26) return
        val manager = getSystemService(NotificationManager::class.java) ?: return
        if (manager.getNotificationChannel(CHANNEL_ID) != null) return
        val channel = NotificationChannel(
            CHANNEL_ID,
            "Torbor VPN",
            NotificationManager.IMPORTANCE_LOW,
        ).apply {
            description = "Tor routing status"
            setShowBadge(false)
        }
        manager.createNotificationChannel(channel)
    }

    private fun buildNotification(): Notification {
        val launch = packageManager.getLaunchIntentForPackage(packageName)
        val pending = launch?.let {
            PendingIntent.getActivity(
                this,
                0,
                it,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
        }
        val builder = if (Build.VERSION.SDK_INT >= 26) {
            Notification.Builder(this, CHANNEL_ID)
        } else {
            @Suppress("DEPRECATION")
            Notification.Builder(this)
        }
        builder
            .setContentTitle("Torbor")
            .setContentText("System traffic is routed through Tor")
            .setSmallIcon(R.drawable.ic_torbor_vpn)
            .setOngoing(true)
            .setShowWhen(false)
            .setCategory(Notification.CATEGORY_SERVICE)
        if (pending != null) builder.setContentIntent(pending)
        val stopIntent = Intent(this, TorborVpnService::class.java).apply {
            action = ACTION_STOP
        }
        val stopPending = PendingIntent.getService(
            this,
            1,
            stopIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        builder.addAction(
            Notification.Action.Builder(
                android.graphics.drawable.Icon.createWithResource(
                    this,
                    R.drawable.ic_torbor_vpn,
                ),
                "Stop",
                stopPending,
            ).build(),
        )
        return builder.build()
    }
}
