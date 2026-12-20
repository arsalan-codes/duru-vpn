const en = {
  "app.tagline": "Private by default",
  "nav.dashboard": "Connection",
  "nav.settings": "Settings",
  "nav.logs": "Logs",
  "sidebar.status": "Engine",
  "sidebar.footer": "Tor + Rust",
  "side.socks": "SOCKS endpoint",
  "side.lanesCount": "{n} lanes",
  "uptime.na": "—",
  preview: "Preview",

  "header.dashboard.title": "Dashboard",
  "header.dashboard.sub": "Live status of your Tor engine",
  "header.settings.title": "Settings",
  "header.settings.sub": "Tune the engine and its SOCKS front-end",
  "header.logs.title": "Logs",
  "header.logs.sub": "What the engine is doing right now",

  "state.stopped": "Off",
  "state.starting": "Connecting",
  "state.running": "Ready",
  "state.external": "External",
  "state.error": "Error",
  "state.blocked": "Blocked",
  "state.stopped.sub": "The Tor engine is stopped.",
  "state.starting.sub": "Bootstrapping the Tor network. This can take a moment.",
  "state.running.sub": "The SOCKS proxy is ready for traffic.",
  "state.external.sub": "The engine is running outside Duru VPN.",
  "state.error.sub": "The engine exited unexpectedly. Check the logs.",
  "state.blocked.sub": "Tor reports the network is blocked. Bridges are the next milestone.",

  "action.start": "Start engine",
  "action.starting": "Starting…",
  "action.stop": "Stop engine",
  "action.stopping": "Stopping…",
  "action.test": "Check exit",
  "action.testing": "Checking…",
  "action.save": "Save changes",
  "action.saveRestart": "Save & restart",
  "action.reset": "Reset",
  "action.openConfig": "Open config",
  "action.copy": "Copy",
  "action.copied": "Copied",
  "action.clear": "Clear",
  "action.autoScroll": "Auto-scroll",

  "metric.bootstrap": "Bootstrap",
  "metric.uptime": "Uptime",
  "metric.lanes": "Lanes",
  "metric.mode": "Mode",
  "metric.socks": "SOCKS address",

  "mode.optimistic": "Optimistic",
  "mode.strict": "Strict",
  "mode.optimistic.desc":
    "Reply to apps immediately and connect through Tor in parallel. Lowest perceived latency.",
  "mode.strict.desc":
    "Wait for the exit to confirm the connection before replying. Slightly slower, stricter feedback.",

  "exit.title": "Exit check",
  "exit.empty":
    "Verify that traffic is leaving through a Tor exit and measure round-trip time.",
  "exit.checking": "Testing the exit…",
  "exit.ip": "Exit IP",
  "exit.latency": "Latency",
  "exit.tor": "Tor exit",
  "exit.notTor": "Not Tor",
  "exit.warp": "WARP exit",
  "exit.failed": "Exit check failed",

  "notice.attention": "Needs attention",

  "banner.title": "SOCKS mode",
  "banner.body":
    "Only apps configured to use the SOCKS proxy are covered. Turn on TUN mode in Settings to route every app and enable the kill switch.",
  "banner.tun.title": "TUN mode",
  "banner.vpn.title": "Android VPN",
  "banner.tun.body":
    "Every app is covered: TCP traffic is routed through Tor, DNS is resolved at the exit, and the kill switch blocks anything that tries to escape.",
  "banner.vpn.body":
    "All apps on this phone are routed through Tor by the Android VPN service. Traffic is blocked whenever the Tor engine is not ready.",
  "banner.tun.noKill":
    "Every app is covered: TCP traffic is routed through Tor and DNS is resolved at the exit. The kill switch is off.",
  "banner.config": "Engine config",

  "tun.title": "TUN mode",
  "tun.subtitle": "Route every app on this machine through Tor, not only SOCKS-aware ones.",
  "tun.enable": "Enable TUN mode",
  "tun.enable.desc":
    "Creates a TUN device, installs policy routing and answers DNS with fake IPs that Tor resolves at the exit. Needs the duru-vpn capability (set by the package) or root.",
  "tun.killSwitch": "Kill switch",
  "tun.killSwitch.desc":
    "Fail closed with nftables: any traffic that is not tunnelled, marked for the engine or explicitly bypassed is dropped.",
  "tun.off": "Off",
  "tun.killOn": "kill switch on",
  "tun.killOff": "kill switch off",
  "tun.failed":
    "TUN mode did not start. The engine needs CAP_NET_ADMIN (reinstall the package or run `sudo setcap cap_net_admin=ep $(command -v duru-vpn)`), and nftables plus iproute2 must be installed.",

  "bridges.title": "Bridges",
  "bridges.subtitle":
    "Reach Tor through obfs4, WebTunnel or Snowflake bridges when direct access is blocked.",
  "bridges.enable": "Use bridges",
  "bridges.enable.desc":
    "Connect to Tor through a bridge (obfs4proxy / lyrebird) instead of connecting directly.",
  "bridges.mode": "Selection mode",
  "bridges.mode.auto": "Automatic",
  "bridges.mode.manual": "Manual",
  "bridges.mode.auto.desc":
    "Probes every candidate (bootstrap time and stream latency) and keeps the fastest reliable working bridges.",
  "bridges.mode.manual.desc":
    "Always uses exactly the bridge you select in the list below.",
  "bridges.probe": "Probe bridges",
  "bridges.probing": "Probing…",
  "bridges.probeDone": "Ranking refreshed",
  "bridges.probeFailed": "Bridge probe failed",
  "bridges.empty":
    "No bridge candidates yet. Enable built-in bridges or paste a bridge line.",
  "bridges.includeBuiltin": "Include built-in bridges",
  "bridges.includeBuiltin.desc":
    "Tor Browser's built-in obfs4 and Snowflake bridges as ready-to-use candidates.",
  "bridges.customLines": "Custom bridge lines",
  "bridges.customLines.desc":
    "One bridge line per line, e.g. from bridges.torproject.org or the Telegram bridge bot.",
  "bridges.builtin": "built-in",
  "bridges.custom": "custom",
  "bridges.chosen": "in use",
  "bridges.score": "score",
  "bridges.noPt": "no PT binary",
  "bridges.notProbed": "not probed",
  "bridges.failed": "failed",
  "bridges.bootstrap": "bootstrap",
  "bridges.latency": "latency",
  "bridges.select": "Use this bridge",
  "bridges.needSelect": "Pick a bridge below, or automatic mode will choose one for you.",
  "bridges.off": "Off",
  "bridges.activeSummary": "{mode} · {count} bridge(s)",
  "bridges.manual": "manual",
  "bridges.auto": "automatic",

  "logs.title": "Engine log",
  "logs.empty": "No output yet. Start the engine to see logs.",
  "logs.count": "{n} lines",
  "logs.note": "Closing the window leaves the engine running in the background.",

  "engine.title": "Tunnel engine",
  "engine.subtitle": "Select a single engine or combine routes.",
  "engine.backend": "Engine",
  "engine.backend.tor": "Tor (Arti)",
  "engine.backend.aether": "Aether",
  "engine.backend.torDesc":
    "The built-in Arti client with Tor lanes, bridges and local SOCKS5.",
  "engine.backend.aetherDesc":
    "Aether connects through Cloudflare WARP with MASQUE or WireGuard and can chain Tor in either direction.",
  "engine.mode": "Route",
  "engine.mode.aether": "Aether",
  "engine.mode.aether-tor": "Aether → Tor",
  "engine.mode.tor-aether": "Tor → Aether",
  "engine.mode.aether.desc":
    "Phone → WARP → internet. Fastest route with a WARP exit.",
  "engine.mode.aether-tor.desc":
    "Tor runs inside the WARP tunnel: phone → WARP → Tor → internet. Best when Tor is blocked.",
  "engine.mode.tor-aether.desc":
    "WARP is reached through Tor: phone → Tor → WARP → internet. Tor faces the network directly and can use bridges.",
  "engine.protocol": "Aether protocol",
  "engine.protocol.masque": "MASQUE",
  "engine.protocol.wg": "WireGuard",
  "engine.protocol.gool": "Gool",
  "engine.protocol.mim": "MiM",
  "engine.protocol.desc":
    "MASQUE runs over HTTP/3 (QUIC); WireGuard is classic; Gool and MiM nest two tunnels for a different exit.",
  "engine.scan": "Scan mode",
  "engine.scan.turbo": "Turbo",
  "engine.scan.balanced": "Balanced",
  "engine.scan.thorough": "Thorough",
  "engine.scan.verified": "Verified",
  "engine.scan.ironclad": "Ironclad",
  "engine.ip": "IP version",
  "engine.ip.v4": "IPv4",
  "engine.ip.v6": "IPv6",
  "engine.ip.dual": "Dual stack",
  "engine.noize": "Obfuscation (Noize)",
  "engine.noize.default": "Engine default",
  "engine.noize.off": "Off",
  "engine.noize.light": "Light",
  "engine.noize.firewall": "Firewall",
  "engine.noize.balanced": "Balanced",
  "engine.noize.gfw": "GFW",
  "engine.noize.aggressive": "Aggressive",
  "engine.h2": "MASQUE over HTTP/2",
  "engine.h2.desc": "Use TCP instead of QUIC; helpful where UDP is throttled.",
  "engine.fragment": "TLS fragmentation",
  "engine.fragment.desc":
    "Fragment the TLS ClientHello on HTTP/2 carriers and WARP API calls.",
  "engine.quickReconnect": "Quick reconnect",
  "engine.quickReconnect.desc":
    "Reuse the last working gateway instead of scanning again.",
  "engine.peer": "Manual gateway",
  "engine.peer.desc":
    "Pin one ip:port gateway and skip scanning. Leave empty to scan.",
  "engine.exitLoc": "Exit country filter",
  "engine.exitLoc.desc":
    "Allow or block countries, e.g. !IR,RU or DE,SE. Empty disables the check.",
  "engine.note.tor":
    "Tor lanes, connect mode and prewarm settings are ignored while the Aether engine is selected.",
  "engine.bridgesNote":
    "Bridges are used when Tor faces the network (Tor → Aether). Aether → Tor carries Tor inside WARP and needs no bridges.",
  "engine.loopbackRequired":
    "The Aether engine's SOCKS proxy has no authentication; use a loopback listen address.",

  "settings.title": "Engine",
  "settings.subtitle": "Changes take effect after a restart.",
  "settings.lanes": "Circuit lanes",
  "settings.lanes.desc":
    "Independent circuit pools. 1 shares circuits and warms up fastest.",
  "settings.mode": "Connect mode",
  "settings.mode.desc": "How the SOCKS front-end answers apps.",
  "settings.prewarm": "Prewarm circuits",
  "settings.prewarm.desc": "Build one circuit per lane at startup.",
  "settings.timeout": "Connect timeout",
  "settings.timeout.desc": "Seconds to wait for a single stream attempt.",
  "settings.attempts": "Attempts",
  "settings.attempts.desc": "How many lanes to try before failing.",
  "settings.listen": "SOCKS listen address",
  "settings.listen.desc": "Loopback only is strongly recommended.",
  "settings.logTargets": "Log destination hostnames",
  "settings.logTargets.desc":
    "Off by default. Turning this on reduces privacy in logs.",
  "settings.configPath": "Configuration file",
  "settings.soon": "Soon",
  "settings.exitCountry": "Exit country",
  "settings.exitCountry.desc":
    "Optional two-letter ISO country code (for example NL) to prefer Tor exits from that country. Leave blank for any exit.",
  "settings.bridges": "Bridges & transports",
  "settings.bridges.desc":
    "obfs4, WebTunnel and Snowflake support is being wired up.",
  "settings.split": "Split tunneling",
  "settings.split.desc":
    "Exclude apps from the tunnel by UID. Part of the TUN layer.",
  "settings.invalidListen": "Use a valid address like 127.0.0.1:19050.",
  "settings.invalidTimeout": "Connect timeout must be between 3 and 300 seconds.",
  "settings.invalidAttempts": "Attempts must be between 1 and 8.",

  "toast.started": "Engine started",
  "toast.stopped": "Engine stopped",
  "toast.saved": "Settings saved",
  "toast.restarted": "Settings saved and engine restarted",
  "toast.restartFailed": "Settings saved, but the engine failed to restart",
  "toast.exitOk": "Exit verified",
  "toast.exitBad": "Connected, but this does not look like a Tor exit",
  "toast.exitWarpOk": "WARP exit verified",
  "toast.error": "Something went wrong",

  loading: "Loading Duru VPN…",
  retry: "Retry",
  "fatal.title": "Cannot reach the engine",
  "fatal.body": "The UI could not read the engine state.",
  "uptime.hm": "{h}h {m}m",
  "uptime.ms": "{m}m {s}s",
  "uptime.s": "{s}s",

  "nav.section": "Control",
  "preview.note": "Simulated preview",
  "win.minimize": "Minimize",
  "win.maximize": "Maximize",
  "win.close": "Close",

  "state.stopped.short": "Offline",
  "state.starting.short": "Connecting",
  "state.running.short": "Connected",
  "state.external.short": "External",
  "state.error.short": "Error",
  "state.blocked.short": "Blocked",

  "hero.running.title": "Connected through Tor",
  "hero.starting.title": "Connecting to Tor",
  "hero.stopped.title": "You are not protected",
  "hero.external.title": "Engine running outside Duru VPN",
  "hero.error.title": "The engine stopped",
  "hero.blocked.title": "Network looks blocked",

  "action.saving": "Saving…",
  "action.openLogs": "View all logs",

  "details.title": "Connection",
  "details.socks": "SOCKS endpoint",
  "details.mode": "Connect mode",
  "details.uptime": "Uptime",
  "details.lanes": "Circuit lanes",
  "details.tun": "TUN device",
  "details.bridges": "Bridges",

  "activity.title": "Recent activity",
  "activity.open": "View all logs",
  "activity.empty": "No activity yet. Start the engine to see logs.",

  "exit.sub": "Verify the exit and measure round-trip time.",
  "exit.requires": "Start the engine to verify the exit.",
  "exit.viaTor": "Traffic is leaving through a Tor exit.",
  "exit.viaNotTor": "Traffic is not going through Tor.",
  "exit.viaWarp": "Traffic is leaving through the Aether WARP exit.",

  "logs.search": "Filter lines…",
  "logs.all": "All",
  "logs.info": "Info",
  "logs.warn": "Warn",
  "logs.error": "Error",
  "logs.follow": "Follow",
  "logs.noMatch": "No lines match your filter.",

  "settings.connection": "Connection behavior",
  "settings.connectionDesc": "Timeouts, attempts and circuit prewarming.",
  "settings.frontend": "SOCKS front-end",
  "settings.system": "System",
  "settings.coming": "Coming next",
  "settings.comingDesc": "Designed, not wired up yet.",
  "settings.unitSec": "sec",
  "settings.unitTries": "tries",
  "settings.passwordNote": "Password auth is read from socks.password_file in the config.",
  "settings.nonLoopback": "This address is not loopback. Anyone who can reach it can use your proxy.",
  "settings.configPathDesc": "The engine and this app read the same file.",
  "settings.binary": "Engine binary",
  "settings.binaryDesc": "Used to run `duru-vpn core`.",
  "settings.binaryMissing": "Binary not found — build it with `cargo build`.",
  "settings.lanesHint": "1 shares circuits; 2+ isolates destinations.",
  "settings.restartNote": "Saving restarts the running engine.",

  "save.dirty": "You have unsaved changes.",
  "save.clean": "All changes saved.",

  "toast.cleared": "Logs cleared",
  "toast.copyFailed": "Clipboard is unavailable",
  "toast.binaryMissing": "Cannot find the duru-vpn binary. Build it with `cargo build` first.",

  "bridges.fresh": "Fresh bridge feed",
  "bridges.fresh.desc":
    "Fetch up-to-date bridges from Tor Project Moat/BridgeDB and Onionoo relays, then rank them automatically.",
  "bridges.autoUpdate": "Auto-update the list",
  "bridges.autoUpdate.desc":
    "Refresh online bridges in the background every few hours.",
  "bridges.monitor": "Daily bridge tests",
  "bridges.monitor.desc":
    "Periodically re-check selected bridges and probe new ones in auto mode.",
  "bridges.fetchRelays": "Include fresh relays",
  "bridges.fetchRelays.desc":
    "Add working Tor relays from Onionoo as fallback vanilla bridges.",
  "bridges.updateInterval": "Feed refresh interval",
  "bridges.monitorInterval": "Check for due work",
  "bridges.maxFresh": "Fresh bridges kept",
  "bridges.topN": "Bridges used in auto",
  "bridges.startupProbeLimit": "Startup probes",
  "bridges.fetchCountry": "Moat country",
  "bridges.fetchCountry.desc":
    "Two-letter country override for bridge distribution. Leave blank to let Moat choose.",
  "bridges.updateNow": "Update list now",
  "bridges.updating": "Updating…",
  "bridges.updateDone": "Fresh bridge list updated and saved.",
  "bridges.feedStatus": "{count} fresh · {source}{country} · updated {age}m ago",
  "bridges.monitorStatus":
    "Monitoring every {minutes}m · last check {age}m ago · {rounds} rounds",
  "bridges.feedNever": "No fresh bridges fetched yet",
  "bridges.feedError": "Last feed error: {error}",
  "bridges.source.fresh": "fresh",
} as const;

export type Key = keyof typeof en;

export type Translate = (
  key: Key,
  vars?: Record<string, string | number>,
) => string;

export const translate: Translate = (key, vars) => {
  let text: string = en[key] ?? key;
  for (const [name, value] of Object.entries(vars ?? {})) {
    text = text.replaceAll(`{${name}}`, String(value));
  }
  return text;
};
