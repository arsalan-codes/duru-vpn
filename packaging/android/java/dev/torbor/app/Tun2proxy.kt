package dev.torbor.app

/**
 * Thin JNI facade over the tun2proxy library embedded in the Tauri native
 * library. The Rust side parses the arguments and never touches Kotlin state.
 */
object Tun2proxy {
    init {
        System.loadLibrary("duru_vpn_ui_lib")
    }

    /**
     * Returns 0 when tun2proxy ran and exited cleanly. [generation] lets a
     * stop issued immediately after launch cancel this start even if JNI is
     * reached after the stop call.
     */
    @JvmStatic
    external fun start(tunFd: Int, socksPort: Int, mtu: Int, generation: Long, resolver: String, services: String): Int

    @JvmStatic
    external fun blockDirect(generation: Long)

    @JvmStatic
    external fun setPaused(generation: Long, paused: Boolean): Boolean

    @JvmStatic
    external fun traffic(generation: Long): LongArray?

    @JvmStatic
    external fun networkChanged(online: Boolean)

    @JvmStatic
    external fun cancelEngine()

    /** Returns 0 when a running instance was asked to stop; never blocks. */
    @JvmStatic
    external fun stop(generation: Long): Int
}
