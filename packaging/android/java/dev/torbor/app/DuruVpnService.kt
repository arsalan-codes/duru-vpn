package dev.torbor.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.media.AudioAttributes
import android.media.AudioManager
import android.media.MediaPlayer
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
import java.util.concurrent.Executors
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
 *
 * Pause removes the TUN interface so traffic goes direct and unprotected
 * while this foreground service, the engine and the SOCKS port stay warm;
 * Resume builds a fresh TUN with the same session settings. The one
 * exception is Android lockdown ("Block connections without VPN"): direct
 * traffic is impossible there, so Pause keeps the TUN and drops packets
 * fail-closed, and the notification says so.
 */
class DuruVpnService : VpnService() {
    companion object {
        private const val ACTION_CONTROL = "dev.torbor.app.vpn.CONTROL"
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
        /** Deadline for the forwarder to exit before its FD may be closed. */
        private const val JOIN_TIMEOUT_MS = 2000L
        /** How long Resume watches a fresh forwarder for instant failure. */
        private const val RESUME_PROBE_MS = 300L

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

        fun isPaused() = instance?.paused == true

        /** True only while paused with the TUN removed: traffic is direct. */
        fun isDirect() = instance?.direct == true

        /** Milliseconds until a timed pause auto-resumes, or 0 if untimed. */
        fun resumeRemainingMs(): Long {
            val at = instance?.resumeAt ?: return 0L
            if (at == 0L) return 0L
            return (at - SystemClock.elapsedRealtime()).coerceAtLeast(0L)
        }

        fun control(action: String) = instance?.applyControl(action) == true

        data class Traffic(val generation: Long, val rx: Long, val tx: Long, val packets: Long)

        fun traffic(): Traffic? {
            val service = instance ?: return null
            // No TUN while paused direct: there are no tunnel counters, and
            // the retired generation must not be queried again.
            if (service.phase != Phase.ACTIVE || !running.get()) return null
            val generation = service.activeGeneration
            if (generation == 0L) return null
            val counts = runCatching { Tun2proxy.traffic(generation) }.getOrNull() ?: return null
            if (counts.size < 3) return null
            return Traffic(generation, counts[0], counts[1], counts[2])
        }

        fun isRunning(): Boolean = running.get()

        // Lockdown is an Android setting. A running interface alone proves nothing.
        fun privacyStatus(result: JSONObject) {
            val service = instance ?: return
            if (Build.VERSION.SDK_INT >= 29) {
                runCatching { service.isLockdownEnabled }.getOrNull()?.let { result.put("lockdown", it) }
            }
            if (!running.get()) return
            result.put("paused", service.paused)
            result.put("direct", service.direct)
            result.put("resumeInMs", resumeRemainingMs())
            if (service.direct) {
                // Paused with the TUN removed: nothing is guarded and DNS is
                // the network's own resolver again.
                result.put("guarded", false)
                result.put("dns", "direct")
            } else {
                result.put("guarded", service.guarded)
                result.put("dns", service.resolver.ifEmpty { "virtual" })
            }
        }
    }

    private fun directAllowed() = Build.VERSION.SDK_INT >= 29 &&
        runCatching { !isLockdownEnabled }.getOrDefault(false)

    /**
     * Android lockdown ("Block connections without VPN", API 29+) makes a
     * direct, unprotected pause impossible: with no TUN, Android blocks
     * everything. If the setting cannot be read, assume it is on so Pause
     * stays fail-closed instead of leaking.
     */
    private fun lockdownEnabled(): Boolean = Build.VERSION.SDK_INT >= 29 &&
        runCatching { isLockdownEnabled }.getOrDefault(true)

    private enum class Phase { IDLE, ACTIVE, PAUSING, PAUSED, RESUMING, STOPPING }

    // All phase/field transitions are guarded by [lock]; slow work (joining
    // the forwarder) happens outside it. [sessionId] identifies one connect
    // session across pause/resume TUN generations, so notification actions
    // stay valid while paused and stale transitions from a disconnected
    // session can never touch a later one.
    private val lock = Any()
    @Volatile private var phase = Phase.IDLE
    @Volatile private var sessionId = 0L
    private var sessionSeq = 0L

    private var serviceRoutes = false
    private var guarded = true
    private var resolver = ""
    private var tun: ParcelFileDescriptor? = null
    private var worker: Thread? = null
    @Volatile
    private var activeGeneration = 0L
    @Volatile
    private var workerExitCode = 0

    // Session settings captured at startTunnel, reused verbatim on Resume.
    private var sessionPort = 19050
    private var sessionBypassApps: List<String> = emptyList()
    private var sessionBypassMode = "exclude"

    private val handler = Handler(Looper.getMainLooper())
    private var engineConfig: JSONObject? = null
    private var statusPath: String? = null
    private var lastRx = 0L
    private var lastTx = 0L
    private var lastTick = 0L
    private var connectedAt = 0L
    private var lastNotification: VpnModel? = null
    private val reader = Executors.newSingleThreadExecutor()
    private var reading = false
    private var latestSnapshot: JSONObject? = null
    /** True from a pause request until Resume has rebuilt the TUN. */
    @Volatile private var paused = false
    /** True while paused with the TUN removed: internet is direct. */
    @Volatile private var direct = false
    /** True while paused fail-closed because Android lockdown is on. */
    @Volatile private var lockdownBlocked = false
    @Volatile private var resumeAt = 0L
    private var announced = false

    // Pause/resume transitions run one at a time off the main thread, in
    // request order. Disconnect never queues behind them: it flips the
    // phase to STOPPING immediately and every transition checkpoint then
    // aborts, so Disconnect always wins, even mid-transition.
    private val transitions = Executors.newSingleThreadExecutor { runnable ->
        Thread(runnable, "duru-vpn-transition").apply { isDaemon = true }
    }

    private fun sessionAlive(session: Long): Boolean =
        session == sessionId && phase != Phase.STOPPING && phase != Phase.IDLE

    /**
     * Queue a pause/resume command. Returns false when there is no live
     * session to control. [expectedResumeAt] is set only by the auto-resume
     * ticker: if the user cancelled or replaced the timer meanwhile, the
     * queued resume is dropped instead of overriding them.
     */
    private fun applyControl(action: String, expectedResumeAt: Long = -1L): Boolean {
        val session = synchronized(lock) {
            if (!running.get() || stopping.get() ||
                phase == Phase.IDLE || phase == Phase.STOPPING
            ) return false
            sessionId
        }
        return runCatching {
            transitions.execute {
                when (action) {
                    "pause", "pause5" -> pauseTransition(session, timed = action == "pause5")
                    "resume" -> resumeTransition(session, expectedResumeAt)
                }
            }
        }.isSuccess
    }

    private fun refreshOnMain() {
        handler.post { refreshNotification() }
    }

    /**
     * Pause: stop the forwarder, join it, and only then close the TUN
     * descriptor, so the native side can never touch a reused FD. Closing
     * the descriptor removes the interface, its routes and its DNS, and the
     * device falls back to the physical network: direct and unprotected,
     * with the engine and SOCKS port kept warm for Resume. Under Android
     * lockdown the TUN stays and the packet gate drops traffic instead.
     */
    private fun pauseTransition(session: Long, timed: Boolean) {
        val generation: Long
        val thread: Thread?
        val descriptor: ParcelFileDescriptor?
        synchronized(lock) {
            if (!sessionAlive(session)) return
            when (phase) {
                Phase.PAUSED, Phase.PAUSING -> {
                    // Already paused: "pause" cancels a pending auto-resume,
                    // "pause5" (re)arms it.
                    resumeAt = if (timed) SystemClock.elapsedRealtime() + 300_000L else 0L
                    refreshOnMain()
                    return
                }
                Phase.ACTIVE -> Unit
                else -> return
            }
            phase = Phase.PAUSING
            paused = true
            resumeAt = if (timed) SystemClock.elapsedRealtime() + 300_000L else 0L
            lastError = null
            lastTick = 0L
            generation = activeGeneration
            thread = worker
            descriptor = tun
        }
        refreshOnMain()

        if (lockdownEnabled() && runCatching { Tun2proxy.setPaused(generation, true) }
                .getOrDefault(false)
        ) {
            synchronized(lock) {
                if (!sessionAlive(session) || phase != Phase.PAUSING) return
                phase = Phase.PAUSED
                direct = false
                lockdownBlocked = true
            }
            refreshOnMain()
            return
        }

        // Drop packets immediately, then stop the forwarder for real. Under
        // lockdown with a dead gate this still ends fail-closed: Android
        // blocks all traffic once the TUN is gone.
        runCatching { Tun2proxy.setPaused(generation, true) }
        runCatching { Tun2proxy.stop(generation) }
        val joined = joinWorker(thread, JOIN_TIMEOUT_MS)
        synchronized(lock) {
            // Disconnect owns the descriptor now; closing it here as well
            // would still be safe (ParcelFileDescriptor.close is idempotent
            // per object), but the fields may belong to a new session.
            if (!sessionAlive(session) || phase != Phase.PAUSING) return
            if (!joined) {
                // The forwarder still holds the FD: keep the TUN and stay
                // fail-closed rather than risk FD reuse or a leak.
                phase = Phase.PAUSED
                direct = false
                lockdownBlocked = lockdownEnabled()
                lastError = "Pause could not remove the tunnel yet; traffic is " +
                    "blocked. Tap Resume to retry."
                refreshOnMain()
                return
            }
            runCatching { descriptor?.close() }
            tun = null
            worker = null
            phase = Phase.PAUSED
            lockdownBlocked = lockdownEnabled()
            direct = !lockdownBlocked
            lastError = null
        }
        refreshOnMain()
    }

    /**
     * Resume: build a fresh TUN with the session settings and a fresh
     * forwarder generation. Any failure leaves the session paused (direct
     * and unprotected, or fail-closed under lockdown) with a clear error
     * and a working Resume retry; the engine is never torn down here.
     */
    private fun resumeTransition(session: Long, expectedResumeAt: Long) {
        val oldGeneration: Long
        val oldThread: Thread?
        val oldDescriptor: ParcelFileDescriptor?
        val wasLockdownBlocked: Boolean
        synchronized(lock) {
            if (!sessionAlive(session) || phase != Phase.PAUSED) return
            if (expectedResumeAt >= 0L && resumeAt != expectedResumeAt) return
            phase = Phase.RESUMING
            resumeAt = 0L
            lastError = null
            lastTick = 0L
            oldGeneration = activeGeneration
            oldThread = worker
            oldDescriptor = tun
            wasLockdownBlocked = lockdownBlocked
        }
        refreshOnMain()

        // Lockdown pause kept the TUN and forwarder: just reopen the gate.
        if (wasLockdownBlocked && oldDescriptor != null &&
            runCatching { Tun2proxy.setPaused(oldGeneration, false) }.getOrDefault(false)
        ) {
            synchronized(lock) {
                if (!sessionAlive(session) || phase != Phase.RESUMING) return
                phase = Phase.ACTIVE
                paused = false
                direct = false
                lockdownBlocked = false
                lastError = null
            }
            refreshOnMain()
            handler.post { pollSnapshot() }
            return
        }

        // A retained TUN (lockdown gate failure, or a pause whose join timed
        // out) must be fully retired before a new interface is established,
        // or establish() would replace it under the old forwarder.
        if (oldDescriptor != null || oldThread != null) {
            runCatching { Tun2proxy.stop(oldGeneration) }
            if (!joinWorker(oldThread, JOIN_TIMEOUT_MS)) {
                synchronized(lock) {
                    if (!sessionAlive(session) || phase != Phase.RESUMING) return
                    phase = Phase.PAUSED
                    lastError = "Resume failed: the previous tunnel forwarder did " +
                        "not stop; traffic stays blocked. Tap Resume to retry."
                }
                refreshOnMain()
                return
            }
            runCatching { oldDescriptor?.close() }
            synchronized(lock) {
                if (!sessionAlive(session) || phase != Phase.RESUMING) return
                if (tun === oldDescriptor) tun = null
                if (worker === oldThread) worker = null
            }
        }

        val newThread: Thread
        try {
            // Establish and publish under the lock so a Disconnect either
            // runs first (and this aborts) or captures the new TUN/worker
            // and tears them down; it can never slip in between and leave a
            // tunnel running for a dead session.
            newThread = synchronized(lock) {
                if (!sessionAlive(session) || phase != Phase.RESUMING) {
                    throw TransitionAborted()
                }
                val descriptor = buildTun(sessionPort, sessionBypassApps, sessionBypassMode)
                val generation = tunnelGeneration.incrementAndGet()
                tun = descriptor
                activeGeneration = generation
                launchWorker(descriptor.fd, sessionPort, generation).also { worker = it }
            }
        } catch (_: TransitionAborted) {
            return
        } catch (err: Exception) {
            synchronized(lock) {
                if (!sessionAlive(session) || phase != Phase.RESUMING) return
                // If establish succeeded but launching the forwarder failed,
                // do not leave a TUN black-holing traffic behind a
                // "direct" notification.
                runCatching { tun?.close() }
                tun = null
                worker = null
                phase = Phase.PAUSED
                lockdownBlocked = lockdownEnabled()
                direct = !lockdownBlocked
                lastError = "Resume failed: ${err.message ?: err}. " +
                    if (direct) {
                        "Internet is still direct and unprotected; tap Resume to retry."
                    } else {
                        "Traffic stays blocked; tap Resume to retry."
                    }
            }
            refreshOnMain()
            return
        }

        // A forwarder that dies immediately (native start failure) must not
        // flip the session to ACTIVE and then trigger a full disconnect:
        // fall back to paused with the error instead.
        val diedEarly = joinWorker(newThread, RESUME_PROBE_MS)
        synchronized(lock) {
            if (!sessionAlive(session) || phase != Phase.RESUMING) return
            if (diedEarly) {
                val descriptor = tun
                tun = null
                worker = null
                phase = Phase.PAUSED
                lockdownBlocked = lockdownEnabled()
                direct = !lockdownBlocked
                lastError = "Resume failed: tun2proxy exited with code " +
                    "$workerExitCode. " +
                    if (direct) {
                        "Internet is still direct and unprotected; tap Resume to retry."
                    } else {
                        "Traffic stays blocked; tap Resume to retry."
                    }
                runCatching { descriptor?.close() }
            } else {
                phase = Phase.ACTIVE
                paused = false
                direct = false
                lockdownBlocked = false
                lastError = null
            }
        }
        refreshOnMain()
        if (!diedEarly) handler.post { pollSnapshot() }
    }

    private class TransitionAborted : Exception()

    /** Join with a deadline; returns true when the thread has exited. */
    private fun joinWorker(thread: Thread?, timeoutMs: Long): Boolean {
        if (thread == null) return true
        if (thread === Thread.currentThread()) return false
        return try {
            thread.join(timeoutMs)
            !thread.isAlive
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
            !thread.isAlive
        }
    }

    private fun chime(name: String) {
        if (!getSharedPreferences("vpn", 0).getBoolean("sounds", true)) return
        val audio = getSystemService(AudioManager::class.java) ?: return
        if (audio.ringerMode != AudioManager.RINGER_MODE_NORMAL) return
        val player = runCatching { MediaPlayer() }.getOrNull() ?: return
        runCatching {
            player.setAudioAttributes(AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_ASSISTANCE_SONIFICATION)
                .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build())
            assets.openFd("$name.wav").use {
                player.setDataSource(it.fileDescriptor, it.startOffset, it.length)
            }
            player.setOnErrorListener { p, _, _ -> p.release(); true }
            player.setOnCompletionListener { it.release() }
            player.setOnPreparedListener { p -> runCatching { p.start() }.onFailure { p.release() } }
            player.prepareAsync()
        }.onFailure { player.release() }
    }

    private fun pollSnapshot() {
        if (reading) return
        val generation = activeGeneration
        val path = statusPath ?: return
        reading = true
        reader.execute {
            val snapshot = runCatching { JSONObject(File(path).readText()) }.getOrNull()
            handler.post {
                reading = false
                if (generation == activeGeneration && running.get() && phase == Phase.ACTIVE) {
                    if (snapshot != null) latestSnapshot = snapshot
                    refreshNotification()
                }
            }
        }
    }

    private val ticker = object : Runnable {
        override fun run() {
            if (!running.get()) return
            if (phase == Phase.ACTIVE && serviceRoutes && !directAllowed()) {
                Tun2proxy.blockDirect(activeGeneration)
            }
            val at = resumeAt
            if (phase == Phase.PAUSED && at != 0L &&
                SystemClock.elapsedRealtime() >= at
            ) {
                // Carry the deadline so a user cancel/replace queued ahead
                // of this resume wins over it.
                applyControl("resume", expectedResumeAt = at)
            }
            if (phase == Phase.ACTIVE) pollSnapshot()
            else if (resumeAt != 0L) refreshNotification()
            handler.postDelayed(this, 1000L)
        }
    }

    private val stopWatchdog = Runnable {
        // Teardown cleanup is stuck (forwarder would not exit): unblock a
        // fresh start instead of wedging the service in STOPPING forever.
        synchronized(lock) {
            if (phase == Phase.STOPPING) phase = Phase.IDLE
        }
        stopping.set(false)
    }

    override fun onCreate() {
        super.onCreate()
        instance = this
    }

    private fun stopFromAnyThread() {
        if (Looper.myLooper() == Looper.getMainLooper()) {
            stopTunnel(clearError = true)
        } else {
            handler.post { stopTunnel(clearError = true) }
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_CONTROL -> {
                if (!running.get()) stopSelf(startId)
                // Notification actions carry the session id, which survives
                // pause/resume TUN generations, so Disconnect and Resume
                // stay valid while paused.
                else if (intent.getLongExtra("generation", -1L) == sessionId) {
                    when (val command = intent.getStringExtra("command")) {
                        "stop" -> { cancelStartRequests(); stopTunnel(clearError = true) }
                        "pause", "pause5", "resume" -> applyControl(command)
                    }
                }
            }
            ACTION_STOP -> {
                cancelStartRequests()
                stopTunnel(clearError = true)
            }
            ACTION_START -> {
                // A duplicate start while a session is live (including
                // paused) must not swap the config Resume will rebuild from.
                if (!running.get()) {
                    engineConfig = intent.getStringExtra(EXTRA_ENGINE)
                        ?.let { raw -> runCatching { JSONObject(raw) }.getOrNull() }
                    statusPath = engineConfig?.optString("status_path")?.takeIf { it.isNotBlank() }
                }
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

    private fun startTunnel(port: Int, bypassApps: List<String>, bypassMode: String) {
        synchronized(lock) {
            if (stopping.get() || phase == Phase.STOPPING) {
                lastError = "the VPN is still shutting down; try again"
                stopSelf()
                return
            }
            if (running.get()) return
            lastError = null
            sessionPort = port
            sessionBypassApps = bypassApps.toList()
            sessionBypassMode = bypassMode
            sessionId = ++sessionSeq
            paused = false
            direct = false
            lockdownBlocked = false
            resumeAt = 0L
            try {
                // Establish and publish under the lock, like Resume, so a
                // Disconnect cannot slip between the two.
                val descriptor = buildTun(port, bypassApps, bypassMode)
                val generation = tunnelGeneration.incrementAndGet()
                tun = descriptor
                activeGeneration = generation
                running.set(true)
                phase = Phase.ACTIVE
                lastTick = 0L
                connectedAt = 0L
                lastNotification = null
                worker = launchWorker(descriptor.fd, port, generation)
            } catch (err: Exception) {
                lastError = err.message ?: err.toString()
                running.set(false)
                phase = Phase.IDLE
                runCatching { tun?.close() }
                tun = null
                worker = null
                stopSelf()
                return
            }
        }
        handler.removeCallbacks(ticker)
        handler.post(ticker)
    }

    /**
     * Build and establish a TUN interface with the given session settings.
     * Used for the initial connect and for every Resume, so bypass apps,
     * bypass mode, DNS and guarding are identical after a pause. Throws
     * with a user-readable message on failure; the caller decides whether
     * that is fatal (initial connect) or a retryable paused state (Resume).
     */
    private fun buildTun(
        port: Int,
        bypassApps: List<String>,
        bypassMode: String,
    ): ParcelFileDescriptor {
        guarded = engineConfig?.optBoolean("guarded", true) ?: true
        resolver = engineConfig?.optString("resolver", "").orEmpty()
        val builder = Builder()
            .setSession("Duru VPN")
            .setMtu(MTU)
            .addAddress("10.111.222.1", 24)
            .addAddress("fd00:0:0:0:0:0:0:1", 128)
            .addRoute("0.0.0.0", 0)
            .addRoute("::", 0)
            .addDnsServer(resolver.ifEmpty { "10.111.222.2" })
            .setBlocking(true)
        // Default VpnService forbids bindProcessToNetwork escapes. Always
        // keep both default routes, even in compatibility mode.
        if (!guarded) builder.allowBypass()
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
                throw IllegalStateException(
                    "Select at least one installed app for VPN-only mode")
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
        return builder.establish()
            ?: throw IllegalStateException("VpnService.establish() returned null")
    }

    /**
     * Start the tun2proxy forwarder for one TUN generation. An exit is only
     * unexpected while the session is ACTIVE: exits during PAUSING/PAUSED
     * are the intentional Pause teardown, and during RESUMING the resume
     * transition itself decides between ACTIVE and back-to-paused.
     */
    private fun launchWorker(fd: Int, port: Int, generation: Long): Thread {
        val activeResolver = resolver
        val services = if (directAllowed()) {
            engineConfig?.optString("services", "").orEmpty()
        } else ""
        serviceRoutes = services.isNotEmpty()
        workerExitCode = 0
        return Thread({
            var code = 0
            try {
                // Blocks until the forwarder is stopped or fails.
                code = Tun2proxy.start(fd, port, MTU, generation, activeResolver, services)
            } catch (err: Throwable) {
                Log.w(TAG, "tun2proxy failed to start", err)
                code = -1
            }
            workerExitCode = code
            val unexpected = synchronized(lock) {
                phase == Phase.ACTIVE && activeGeneration == generation && running.get()
            }
            if (unexpected) {
                lastError = if (code != 0) {
                    "tun2proxy exited with code $code"
                } else {
                    "tun2proxy exited unexpectedly"
                }
                mainExecutorCompat { stopTunnel(generation, fromWorker = true) }
            }
        }, "duru-vpn-tun2proxy").also { it.start() }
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

    /**
     * Full teardown from any phase, including paused-direct and
     * mid-transition: queued/in-flight pause/resume work aborts at its next
     * checkpoint, the engine is cancelled, and the TUN (if any) is retired
     * stop-then-join-then-close so its FD is never reused under the native
     * forwarder. [fromWorker] stops only fire while ACTIVE, so a forwarder
     * exit queued just before a Pause cannot kill the paused session.
     */
    private fun stopTunnel(
        expectedGeneration: Long? = null,
        fromWorker: Boolean = false,
        clearError: Boolean = false,
    ) {
        val generation: Long
        val thread: Thread?
        val descriptor: ParcelFileDescriptor?
        val session: Long
        synchronized(lock) {
            if (phase == Phase.IDLE || phase == Phase.STOPPING) return
            if (expectedGeneration != null && expectedGeneration != activeGeneration) return
            if (fromWorker && phase != Phase.ACTIVE) return
            if (!stopping.compareAndSet(false, true)) return
            phase = Phase.STOPPING
            session = sessionId
            generation = activeGeneration
            thread = worker
            descriptor = tun
            worker = null
            tun = null
            activeGeneration = 0L
            paused = false
            direct = false
            lockdownBlocked = false
            resumeAt = 0L
            latestSnapshot = null
            if (clearError) lastError = null
        }
        handler.removeCallbacks(ticker)
        running.set(false)
        if (announced) chime("disconnect")
        announced = false
        // Notification disconnect and OS revocation must cancel a paused
        // engine even if the webview is suspended.
        runCatching { Tun2proxy.cancelEngine() }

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
                if (generation != 0L) {
                    runCatching { Tun2proxy.stop(generation) }
                }
                joinWorker(thread, JOIN_TIMEOUT_MS)
            } finally {
                // ParcelFileDescriptor.close is idempotent per object, so
                // racing an in-flight pause transition over the same
                // descriptor cannot double-close a reused FD number.
                runCatching { descriptor?.close() }
                synchronized(lock) {
                    if (session == sessionId) {
                        if (phase == Phase.STOPPING) phase = Phase.IDLE
                        handler.removeCallbacks(stopWatchdog)
                        stopping.set(false)
                    }
                }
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
        reader.shutdownNow()
        // Queued transitions abort on their session/phase checkpoints.
        transitions.shutdown()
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
        val snapshot = latestSnapshot
        val model = currentModel(snapshot, if (phase == Phase.ACTIVE) sampleRates() else null)
        if (!announced && model.state == "Connected") {
            announced = true
            chime("connect")
        }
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
        fun button(command: String, title: String, icon: Int): Notification.Action {
            val intent = Intent(this, DuruVpnService::class.java).apply {
                action = if (sessionId == 0L) ACTION_STOP else ACTION_CONTROL
                // PendingIntent identity includes data, but ignores extras.
                // The session id (not the TUN generation) keeps these
                // actions valid across pause/resume.
                data = android.net.Uri.parse("duru-vpn://control/$sessionId/$command")
                putExtra("generation", sessionId)
                putExtra("command", command)
            }
            val pending = PendingIntent.getService(this, 1, intent, PendingIntent.FLAG_IMMUTABLE)
            return Notification.Action.Builder(
                android.graphics.drawable.Icon.createWithResource(this, icon), title, pending,
            ).build()
        }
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
        if (phase == Phase.PAUSED) {
            builder.addAction(button("resume", "Resume", android.R.drawable.ic_media_play))
        } else if (phase == Phase.ACTIVE && model.state == "Connected") {
            builder.addAction(button("pause", "Pause", android.R.drawable.ic_media_pause))
            builder.addAction(button("pause5", "Pause 5 min", android.R.drawable.ic_media_pause))
        }
        builder.addAction(button("stop", "Disconnect", R.drawable.ic_duru_vpn))
        model.progress?.let { builder.setProgress(100, it, it == 0) }
        if (Build.VERSION.SDK_INT >= 31) {
            builder.setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
        }
        return builder.build()
    }

    private fun sampleRates(): String? {
        val counters = traffic() ?: return null
        val now = SystemClock.elapsedRealtime()
        val rx = counters.rx
        val tx = counters.tx
        val dt = (now - lastTick) / 1000.0
        val rates = if (lastTick > 0 && dt in 0.35..4.0 && rx >= lastRx && tx >= lastTx) {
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

    private fun countdownLabel(): String {
        val remainingMs = resumeAt - SystemClock.elapsedRealtime()
        if (resumeAt == 0L || remainingMs <= 0L) return ""
        val totalSeconds = (remainingMs + 999L) / 1000L
        return " · Resumes in ${totalSeconds / 60}:${(totalSeconds % 60).toString().padStart(2, '0')}"
    }

    private fun currentModel(snap: JSONObject?, rates: String?): VpnModel {
        when (phase) {
            Phase.PAUSING -> return VpnModel(
                routeLabel(snap), "Pausing",
                "Removing tunnel · Internet will go direct and unprotected" +
                    countdownLabel(),
                0L, null,
            )
            Phase.RESUMING -> return VpnModel(
                routeLabel(snap), "Resuming", "Restoring VPN tunnel…", 0L, null,
            )
            Phase.PAUSED -> {
                val countdown = countdownLabel()
                val (state, detail) = when {
                    direct && lastError != null ->
                        "Paused · Direct" to
                            "Resume failed · Internet is direct and NOT protected" +
                            "$countdown · Tap Resume to retry"
                    direct ->
                        "Paused · Direct" to
                            "Internet is direct and NOT protected$countdown" +
                            if (countdown.isEmpty()) " · Tap Resume to protect again" else ""
                    lockdownBlocked ->
                        "Paused · Lockdown" to
                            "Android lockdown blocks direct internet · " +
                            "Traffic blocked and still protected$countdown"
                    else ->
                        "Paused" to
                            "Traffic blocked (fail-closed)$countdown · Tap Resume to retry"
                }
                return VpnModel(routeLabel(snap), state, detail, 0L, null)
            }
            else -> Unit
        }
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
        "subscription" -> "Subscriptions"
        "lantern" -> "Lantern"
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
