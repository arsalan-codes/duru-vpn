export type Lang = "en" | "fa";

const en = {
  "app.tagline": "Private by default",
  "nav.dashboard": "Dashboard",
  "nav.settings": "Settings",
  "nav.logs": "Logs",
  "sidebar.status": "Engine",
  "sidebar.footer": "Tor + Rust",
  "side.socks": "SOCKS endpoint",
  "side.lanesCount": "{n} lanes",
  "uptime.na": "—",
  preview: "Preview",
  "lang.en": "EN",
  "lang.fa": "فا",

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
  "state.external.sub": "The engine is running outside Torbor.",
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
    "Creates a TUN device, installs policy routing and answers DNS with fake IPs that Tor resolves at the exit. Needs the torbor capability (set by the package) or root.",
  "tun.killSwitch": "Kill switch",
  "tun.killSwitch.desc":
    "Fail closed with nftables: any traffic that is not tunnelled, marked for the engine or explicitly bypassed is dropped.",
  "tun.off": "Off",
  "tun.killOn": "kill switch on",
  "tun.killOff": "kill switch off",
  "tun.failed":
    "TUN mode did not start. The engine needs CAP_NET_ADMIN (reinstall the package or run `sudo setcap cap_net_admin=ep $(command -v torbor)`), and nftables plus iproute2 must be installed.",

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
  "engine.subtitle": "Use built-in Tor (Arti) or the Aether WARP engine.",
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
    "Restrict exits to a country. Coming with the geoip tuning phase.",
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

  loading: "Loading Torbor…",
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
  "hero.external.title": "Engine running outside Torbor",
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
  "settings.binaryDesc": "Used to run `torbor core`.",
  "settings.binaryMissing": "Binary not found — build it with `cargo build`.",
  "settings.lanesHint": "1 shares circuits; 2+ isolates destinations.",
  "settings.restartNote": "Saving restarts the running engine.",

  "save.dirty": "You have unsaved changes.",
  "save.clean": "All changes saved.",

  "toast.cleared": "Logs cleared",
  "toast.copyFailed": "Clipboard is unavailable",
  "toast.binaryMissing": "Cannot find the torbor binary. Build it with `cargo build` first.",

  "bridges.fresh": "Fresh bridge feed",
  "bridges.fresh.desc":
    "Fetch up-to-date bridges from Tor Project Moat/BridgeDB and Onionoo relays, then rank them automatically.",
  "bridges.autoUpdate": "Auto-update the list",
  "bridges.autoUpdate.desc":
    "Refresh online bridges in the background every few hours.",
  "bridges.monitor": "Background monitoring",
  "bridges.monitor.desc":
    "Periodically re-check selected bridges and probe new ones in auto mode.",
  "bridges.fetchRelays": "Include fresh relays",
  "bridges.fetchRelays.desc":
    "Add working Tor relays from Onionoo as fallback vanilla bridges.",
  "bridges.updateInterval": "Feed refresh interval",
  "bridges.monitorInterval": "Monitoring interval",
  "bridges.maxFresh": "Fresh bridges kept",
  "bridges.topN": "Bridges used in auto",
  "bridges.startupProbeLimit": "Startup probes",
  "bridges.fetchCountry": "Moat country",
  "bridges.fetchCountry.desc":
    "Two-letter country for bridge distribution (empty = auto-detect, then IR fallback).",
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

const fa: Record<Key, string> = {
  "app.tagline": "حریم خصوصی، به‌صورت پیش‌فرض",
  "nav.dashboard": "داشبورد",
  "nav.settings": "تنظیمات",
  "nav.logs": "گزارش‌ها",
  "sidebar.status": "موتور",
  "sidebar.footer": "تور + راست",
  "side.socks": "نشانی SOCKS",
  "side.lanesCount": "{n} مسیر",
  "uptime.na": "—",
  preview: "پیش‌نمایش",
  "lang.en": "EN",
  "lang.fa": "فا",

  "header.dashboard.title": "داشبورد",
  "header.dashboard.sub": "وضعیت زندهٔ موتور تور",
  "header.settings.title": "تنظیمات",
  "header.settings.sub": "موتور و رابط SOCKS را تنظیم کنید",
  "header.logs.title": "گزارش‌ها",
  "header.logs.sub": "آنچه موتور همین حالا انجام می‌دهد",

  "state.stopped": "خاموش",
  "state.starting": "در حال اتصال",
  "state.running": "آماده",
  "state.external": "خارجی",
  "state.error": "خطا",
  "state.blocked": "مسدود",
  "state.stopped.sub": "موتور تور خاموش است.",
  "state.starting.sub":
    "در حال بوت‌استرپ شبکهٔ تور. ممکن است کمی طول بکشد.",
  "state.running.sub": "پروکسی SOCKS آمادهٔ ترافیک است.",
  "state.external.sub": "موتور خارج از توربور در حال اجراست.",
  "state.error.sub": "موتور به‌طور غیرمنتظره متوقف شد. گزارش‌ها را ببینید.",
  "state.blocked.sub":
    "تور می‌گوید شبکه مسدود است. پشتیبانی از بریج‌ها مرحلهٔ بعدی است.",

  "action.start": "روشن‌کردن موتور",
  "action.starting": "در حال روشن‌شدن…",
  "action.stop": "خاموش‌کردن موتور",
  "action.stopping": "در حال خاموش‌شدن…",
  "action.test": "بررسی خروجی",
  "action.testing": "در حال بررسی…",
  "action.save": "ذخیرهٔ تغییرات",
  "action.saveRestart": "ذخیره و راه‌اندازی مجدد",
  "action.reset": "بازنشانی",
  "action.openConfig": "بازکردن تنظیمات",
  "action.copy": "کپی",
  "action.copied": "کپی شد",
  "action.clear": "پاک‌کردن",
  "action.autoScroll": "اسکرول خودکار",

  "metric.bootstrap": "بوت‌استرپ",
  "metric.uptime": "زمان کارکرد",
  "metric.lanes": "مسیرها",
  "metric.mode": "حالت",
  "metric.socks": "آدرس SOCKS",

  "mode.optimistic": "خوش‌بینانه",
  "mode.strict": "دقیق",
  "mode.optimistic.desc":
    "پاسخ فوری به برنامه‌ها و اتصال موازی از طریق تور. کمترین تأخیر محسوس.",
  "mode.strict.desc":
    "صبر برای تأیید خروجی پیش از پاسخ به برنامه. کمی کندتر، بازخورد دقیق‌تر.",

  "exit.title": "بررسی خروجی",
  "exit.empty":
    "بررسی کنید که ترافیک از یک خروجی تور خارج می‌شود و زمان رفت‌وبرگشت را اندازه بگیرید.",
  "exit.checking": "در حال آزمایش خروجی…",
  "exit.ip": "IP خروجی",
  "exit.latency": "تأخیر",
  "exit.tor": "خروجی تور",
  "exit.notTor": "تور نیست",
  "exit.warp": "خروجی WARP",
  "exit.failed": "بررسی خروجی ناموفق بود",

  "notice.attention": "نیازمند توجه",

  "banner.title": "حالت SOCKS",
  "banner.body":
    "فقط برنامه‌هایی که از پروکسی SOCKS استفاده می‌کنند پوشش داده می‌شوند. برای پوشش همهٔ برنامه‌ها و فعال‌شدن کیل‌سوییچ، حالت TUN را در تنظیمات روشن کنید.",
  "banner.tun.title": "حالت TUN",
  "banner.vpn.title": "VPN اندروید",
  "banner.tun.body":
    "همهٔ برنامه‌ها پوشش داده می‌شوند: ترافیک TCP از تور عبور می‌کند، DNS در خروجی تور حل می‌شود و کیل‌سوییچ هر تلاش برای فرار را مسدود می‌کند.",
  "banner.vpn.body":
    "همهٔ برنامه‌های این گوشی با سرویس VPN اندروید از تور عبور می‌کنند. تا زمانی که موتور تور آماده نباشد، ترافیک مسدود می‌شود.",
  "banner.tun.noKill":
    "همهٔ برنامه‌ها پوشش داده می‌شوند: ترافیک TCP از تور عبور می‌کند و DNS در خروجی تور حل می‌شود. کیل‌سوییچ خاموش است.",
  "banner.config": "تنظیمات موتور",

  "tun.title": "حالت TUN",
  "tun.subtitle": "همهٔ برنامه‌های این سیستم را از تور عبور بده، نه فقط برنامه‌هایی که SOCKS می‌فهمند.",
  "tun.enable": "فعال‌کردن حالت TUN",
  "tun.enable.desc":
    "یک دستگاه TUN می‌سازد، مسیریابی سیاستی نصب می‌کند و به DNS با IPهای جعلی پاسخ می‌دهد که تور در خروجی حلشان می‌کند. به قابلیت torbor (که پکیج تنظیم می‌کند) یا root نیاز دارد.",
  "tun.killSwitch": "کیل‌سوییچ",
  "tun.killSwitch.desc":
    "با nftables حالت بسته: هر ترافیکی که از تونل عبور نکند، برای موتور علامت نخورده باشد یا صریحاً مستثنی نشده باشد حذف می‌شود.",
  "tun.off": "خاموش",
  "tun.killOn": "کیل‌سوییچ روشن",
  "tun.killOff": "کیل‌سوییچ خاموش",
  "tun.failed":
    "حالت TUN شروع نشد. موتور به CAP_NET_ADMIN نیاز دارد (پکیج را دوباره نصب کنید یا `sudo setcap cap_net_admin=ep $(command -v torbor)` را اجرا کنید) و nftables و iproute2 باید نصب باشند.",

  "bridges.title": "بریج‌ها",
  "bridges.subtitle":
    "وقتی دسترسی مستقیم به تور مسدود است، از طریق بریج‌های obfs4، WebTunnel یا Snowflake متصل شوید.",
  "bridges.enable": "استفاده از بریج",
  "bridges.enable.desc":
    "اتصال به تور از طریق بریج (obfs4proxy / lyrebird) به‌جای اتصال مستقیم.",
  "bridges.mode": "روش انتخاب",
  "bridges.mode.auto": "اتوماتیک",
  "bridges.mode.manual": "دستی",
  "bridges.mode.auto.desc":
    "همهٔ کاندیداها را آزمایش می‌کند (زمان بوت‌استرپ و تأخیر) و سریع‌ترین و پایدارترین بریج‌های سالم را نگه می‌دارد.",
  "bridges.mode.manual.desc":
    "همیشه دقیقاً همان بریجی را که در فهرست زیر انتخاب می‌کنید به کار می‌برد.",
  "bridges.probe": "آزمایش بریج‌ها",
  "bridges.probing": "در حال آزمایش…",
  "bridges.probeDone": "رتبه‌بندی به‌روز شد",
  "bridges.probeFailed": "آزمایش بریج‌ها ناموفق بود",
  "bridges.empty":
    "هنوز بریجی موجود نیست. بریج‌های داخلی را روشن کنید یا یک خط بریج وارد کنید.",
  "bridges.includeBuiltin": "شامل بریج‌های داخلی",
  "bridges.includeBuiltin.desc":
    "بریج‌های داخلی obfs4 و Snowflake مرورگر تور به‌عنوان کاندیداهای آماده.",
  "bridges.customLines": "خطوط بریج دلخواه",
  "bridges.customLines.desc":
    "در هر خط یک بریج، مثلاً از bridges.torproject.org یا ربات تلگرام بریج.",
  "bridges.builtin": "داخلی",
  "bridges.custom": "دلخواه",
  "bridges.chosen": "در حال استفاده",
  "bridges.score": "امتیاز",
  "bridges.noPt": "باینری PT نیست",
  "bridges.notProbed": "آزمایش نشده",
  "bridges.failed": "ناموفق",
  "bridges.bootstrap": "بوت‌استرپ",
  "bridges.latency": "تأخیر",
  "bridges.select": "انتخاب این بریج",
  "bridges.needSelect": "یک بریج در زیر انتخاب کنید، وگرنه حالت اتوماتیک یکی را برمی‌گزیند.",
  "bridges.off": "خاموش",
  "bridges.activeSummary": "{mode} · {count} بریج",
  "bridges.manual": "دستی",
  "bridges.auto": "اتوماتیک",

  "logs.title": "گزارش موتور",
  "logs.empty": "هنوز خروجی‌ای نیست. موتور را روشن کنید.",
  "logs.count": "{n} خط",
  "logs.note":
    "بستن پنجره موتور را در پس‌زمینه روشن نگه می‌دارد.",

  "engine.title": "موتور تونل",
  "engine.subtitle": "از تور داخلی (Arti) یا موتور Aether استفاده کنید.",
  "engine.backend": "موتور",
  "engine.backend.tor": "تور (Arti)",
  "engine.backend.aether": "Aether",
  "engine.backend.torDesc":
    "کلاینت داخلی Arti با مسیرهای تور، پل‌ها و SOCKS5 محلی.",
  "engine.backend.aetherDesc":
    "Aether از طریق Cloudflare WARP با MASQUE یا WireGuard وصل می‌شود و می‌تواند تور را در هر دو جهت زنجیره کند.",
  "engine.mode": "مسیر",
  "engine.mode.aether": "Aether",
  "engine.mode.aether-tor": "Aether → تور",
  "engine.mode.tor-aether": "تور → Aether",
  "engine.mode.aether.desc":
    "گوشی → WARP → اینترنت. سریع‌ترین مسیر با خروجی WARP.",
  "engine.mode.aether-tor.desc":
    "تور داخل تونل WARP اجرا می‌شود: گوشی → WARP → تور → اینترنت. مناسب وقتی تور مسدود است.",
  "engine.mode.tor-aether.desc":
    "WARP از طریق تور در دسترس است: گوشی → تور → WARP → اینترنت. تور مستقیم با شبکه روبه‌روست و می‌تواند از پل‌ها استفاده کند.",
  "engine.protocol": "پروتکل Aether",
  "engine.protocol.masque": "MASQUE",
  "engine.protocol.wg": "WireGuard",
  "engine.protocol.gool": "Gool",
  "engine.protocol.mim": "MiM",
  "engine.protocol.desc":
    "MASQUE روی HTTP/3 (QUIC) کار می‌کند؛ WireGuard کلاسیک است؛ Gool و MiM دو تونل را برای خروجی متفاوت تودرتو می‌کنند.",
  "engine.scan": "حالت پویش",
  "engine.scan.turbo": "سریع",
  "engine.scan.balanced": "متعادل",
  "engine.scan.thorough": "کامل",
  "engine.scan.verified": "تأییدشده",
  "engine.scan.ironclad": "فولادی",
  "engine.ip": "نسخهٔ IP",
  "engine.ip.v4": "IPv4",
  "engine.ip.v6": "IPv6",
  "engine.ip.dual": "هر دو",
  "engine.noize": "مبهم‌سازی (Noize)",
  "engine.noize.default": "پیش‌فرض موتور",
  "engine.noize.off": "خاموش",
  "engine.noize.light": "سبک",
  "engine.noize.firewall": "فایروال",
  "engine.noize.balanced": "متعادل",
  "engine.noize.gfw": "GFW",
  "engine.noize.aggressive": "تهاجمی",
  "engine.h2": "MASQUE روی HTTP/2",
  "engine.h2.desc": "استفاده از TCP به‌جای QUIC؛ مفید وقتی UDP محدود شده است.",
  "engine.fragment": "قطعه‌قطعه‌کردن TLS",
  "engine.fragment.desc":
    "قطعه‌کردن ClientHello در حامل‌های HTTP/2 و درخواست‌های API وارپ.",
  "engine.quickReconnect": "اتصال مجدد سریع",
  "engine.quickReconnect.desc":
    "استفادهٔ مجدد از آخرین دروازهٔ سالم به‌جای پویش دوباره.",
  "engine.peer": "دروازهٔ دستی",
  "engine.peer.desc":
    "یک دروازهٔ ip:port را ثابت کنید و پویش را رد کنید. برای پویش خالی بگذارید.",
  "engine.exitLoc": "فیلتر کشور خروجی",
  "engine.exitLoc.desc":
    "کشورها را مجاز یا مسدود کنید، مثلاً !IR,RU یا DE,SE. خالی یعنی بدون بررسی.",
  "engine.note.tor":
    "وقتی موتور Aether انتخاب شده، تنظیمات مسیرها، حالت اتصال و گرم‌کردن تور نادیده گرفته می‌شوند.",
  "engine.bridgesNote":
    "پل‌ها وقتی تور مستقیم با شبکه روبه‌روست (تور → Aether) استفاده می‌شوند. در Aether → تور، تور داخل WARP است و پل لازم ندارد.",
  "engine.loopbackRequired":
    "پروکسی SOCKS موتور Aether احراز هویت ندارد؛ آدرس شنود را loopback بگذارید.",

  "settings.title": "موتور",
  "settings.subtitle": "تغییرات پس از راه‌اندازی مجدد اعمال می‌شوند.",
  "settings.lanes": "مسیرهای مدار",
  "settings.lanes.desc":
    "مخزن‌های مدار مستقل. با ۱، مدارها مشترک و گرم‌شدن سریع‌تر است.",
  "settings.mode": "حالت اتصال",
  "settings.mode.desc": "نحوهٔ پاسخ رابط SOCKS به برنامه‌ها.",
  "settings.prewarm": "گرم‌کردن مدارها",
  "settings.prewarm.desc": "در شروع برای هر مسیر یک مدار بساز.",
  "settings.timeout": "مهلت اتصال",
  "settings.timeout.desc": "ثانیه‌های انتظار برای هر تلاش.",
  "settings.attempts": "تعداد تلاش",
  "settings.attempts.desc": "چند مسیر پیش از خطا امتحان شود.",
  "settings.listen": "آدرس شنود SOCKS",
  "settings.listen.desc": "فقط loopback به‌شدت توصیه می‌شود.",
  "settings.logTargets": "ثبت نام دامنهٔ مقصد",
  "settings.logTargets.desc":
    "پیش‌فرض خاموش. روشن‌کردن آن حریم خصوصی گزارش‌ها را کم می‌کند.",
  "settings.configPath": "فایل تنظیمات",
  "settings.soon": "به‌زودی",
  "settings.exitCountry": "کشور خروجی",
  "settings.exitCountry.desc":
    "محدودکردن خروجی به یک کشور. در مرحلهٔ تنظیم geoip.",
  "settings.bridges": "بریج‌ها و ترنسپورت‌ها",
  "settings.bridges.desc":
    "پشتیبانی obfs4، WebTunnel و Snowflake در حال آماده‌شدن است.",
  "settings.split": "تونل تفکیک‌شده",
  "settings.split.desc":
    "مستثنی‌کردن برنامه‌ها بر اساس UID. بخشی از لایهٔ TUN.",
  "settings.invalidListen":
    "یک آدرس معتبر مثل 127.0.0.1:19050 وارد کنید.",
  "settings.invalidTimeout": "مهلت اتصال باید بین ۳ تا ۳۰۰ ثانیه باشد.",
  "settings.invalidAttempts": "تعداد تلاش باید بین ۱ تا ۸ باشد.",

  "toast.started": "موتور روشن شد",
  "toast.stopped": "موتور خاموش شد",
  "toast.saved": "تنظیمات ذخیره شد",
  "toast.restarted": "تنظیمات ذخیره و موتور دوباره راه‌اندازی شد",
  "toast.restartFailed": "تنظیمات ذخیره شد، اما موتور دوباره راه‌اندازی نشد",
  "toast.exitOk": "خروجی تأیید شد",
  "toast.exitBad": "متصل شد، اما این خروجی تور به نظر نمی‌رسد",
  "toast.exitWarpOk": "خروجی WARP تأیید شد",
  "toast.error": "مشکلی پیش آمد",

  loading: "در حال بارگذاری توربور…",
  retry: "تلاش دوباره",
  "fatal.title": "دسترسی به موتور ممکن نیست",
  "fatal.body": "رابط نتوانست وضعیت موتور را بخواند.",
  "uptime.hm": "{h} ساعت {m} دقیقه",
  "uptime.ms": "{m} دقیقه {s} ثانیه",
  "uptime.s": "{s} ثانیه",

  "nav.section": "کنترل",
  "preview.note": "پیش‌نمایش شبیه‌سازی‌شده",
  "win.minimize": "کوچک‌کردن",
  "win.maximize": "بزرگ‌کردن",
  "win.close": "بستن",

  "state.stopped.short": "خاموش",
  "state.starting.short": "در حال اتصال",
  "state.running.short": "متصل",
  "state.external.short": "خارجی",
  "state.error.short": "خطا",
  "state.blocked.short": "مسدود",

  "hero.running.title": "از طریق تور متصل هستید",
  "hero.starting.title": "در حال اتصال به تور…",
  "hero.stopped.title": "اتصال شما محافظت نمی‌شود",
  "hero.external.title": "موتور خارج از توربور در حال اجراست",
  "hero.error.title": "موتور متوقف شد",
  "hero.blocked.title": "به نظر می‌رسد شبکه مسدود است",

  "action.saving": "در حال ذخیره…",
  "action.openLogs": "مشاهدهٔ همهٔ گزارش‌ها",

  "details.title": "اتصال",
  "details.socks": "نشانی SOCKS",
  "details.mode": "حالت اتصال",
  "details.uptime": "زمان کارکرد",
  "details.lanes": "مسیرهای مدار",
  "details.tun": "دستگاه TUN",
  "details.bridges": "بریج‌ها",

  "activity.title": "رویدادهای اخیر",
  "activity.open": "مشاهدهٔ همهٔ گزارش‌ها",
  "activity.empty": "هنوز رویدادی ثبت نشده است. موتور را روشن کنید.",

  "exit.sub": "خروجی را بررسی و زمان رفت‌وبرگشت را اندازه بگیرید.",
  "exit.requires": "برای بررسی خروجی، موتور را روشن کنید.",
  "exit.viaTor": "ترافیک از یک خروجی تور خارج می‌شود.",
  "exit.viaNotTor": "ترافیک از تور عبور نمی‌کند.",
  "exit.viaWarp": "ترافیک از خروجی WARP در Aether خارج می‌شود.",

  "logs.search": "فیلتر خطوط…",
  "logs.all": "همه",
  "logs.info": "اطلاع",
  "logs.warn": "هشدار",
  "logs.error": "خطا",
  "logs.follow": "دنبال‌کردن",
  "logs.noMatch": "هیچ خطی با فیلتر شما مطابقت ندارد.",

  "settings.connection": "رفتار اتصال",
  "settings.connectionDesc": "مهلت، تلاش و گرم‌کردن مدارها.",
  "settings.frontend": "رابط SOCKS",
  "settings.system": "سیستم",
  "settings.coming": "در ادامه",
  "settings.comingDesc": "طراحی شده‌اند اما هنوز فعال نشده‌اند.",
  "settings.unitSec": "ثانیه",
  "settings.unitTries": "تلاش",
  "settings.passwordNote": "احراز هویت با رمز از socks.password_file در فایل تنظیمات خوانده می‌شود.",
  "settings.nonLoopback": "این نشانی loopback نیست. هر کسی که به آن دسترسی داشته باشد می‌تواند از پروکسی شما استفاده کند.",
  "settings.configPathDesc": "موتور و این برنامه همین فایل را می‌خوانند.",
  "settings.binary": "فایل اجرایی موتور",
  "settings.binaryDesc": "برای اجرای `torbor core` استفاده می‌شود.",
  "settings.binaryMissing": "فایل اجرایی پیدا نشد — با `cargo build` بسازید.",
  "settings.lanesHint": "با ۱ مدارها مشترک‌اند؛ با ۲ یا بیشتر مقصدها جدا می‌شوند.",
  "settings.restartNote": "ذخیره، موتور در حال اجرا را دوباره راه‌اندازی می‌کند.",

  "save.dirty": "تغییرات ذخیره‌نشده دارید.",
  "save.clean": "همهٔ تغییرات ذخیره شده است.",

  "toast.cleared": "گزارش‌ها پاک شد",
  "toast.copyFailed": "کلیپ‌بورد در دسترس نیست",
  "toast.binaryMissing": "فایل اجرایی torbor پیدا نشد. اول آن را با `cargo build` بسازید.",

  "bridges.fresh": "لیست بریج بهروز",
  "bridges.fresh.desc":
    "بریجهای بهروز را از Tor Project Moat/BridgeDB و رلههای Onionoo میگیرد و بهطور خودکار رتبهبندی میکند.",
  "bridges.autoUpdate": "بهروزرسانی خودکار لیست",
  "bridges.autoUpdate.desc": "هر چند ساعت بریجهای آنلاین را در پسزمینه بهروز میکند.",
  "bridges.monitor": "پایش در پسزمینه",
  "bridges.monitor.desc":
    "بهصورت دورهای بریجهای در حال استفاده را بررسی و بریجهای جدید را در حالت auto آزمایش میکند.",
  "bridges.fetchRelays": "افزودن رلههای تازه",
  "bridges.fetchRelays.desc":
    "رلههای فعالی را از Onionoo بهعنوان بریج سادهٔ جایگزین اضافه میکند.",
  "bridges.updateInterval": "فاصلهٔ بهروزرسانی لیست",
  "bridges.monitorInterval": "فاصلهٔ پایش",
  "bridges.maxFresh": "تعداد بریجهای تازه",
  "bridges.topN": "تعداد بریجهای حالت auto",
  "bridges.startupProbeLimit": "آزمایش هنگام شروع",
  "bridges.fetchCountry": "کشور Moat",
  "bridges.fetchCountry.desc":
    "کد دوحرفی-country برای توزیع بریج (خالی = تشخیص خودکار، سپس IR).",
  "bridges.updateNow": "بهروزرسانی لیست",
  "bridges.updating": "در حال بهروزرسانی…",
  "bridges.updateDone": "لیست بریجهای تازه ذخیره شد.",
  "bridges.feedStatus": "{count} تازه · {source}{country} · بهروزشده {age} دقیقه پیش",
  "bridges.monitorStatus":
    "پایش هر {minutes} دقیقه · آخرین بررسی {age} دقیقه پیش · {rounds} دور",
  "bridges.feedNever": "هنوز بریج تازهای دانلود نشده است",
  "bridges.feedError": "آخرین خطای لیست: {error}",
  "bridges.source.fresh": "تازه",
};

export const messages: Record<Lang, Record<Key, string>> = { en, fa };

export type Translate = (
  key: Key,
  vars?: Record<string, string | number>,
) => string;

export function makeT(lang: Lang): Translate {
  return (key, vars) => {
    let text = messages[lang][key] ?? messages.en[key] ?? key;
    if (vars) {
      for (const [name, value] of Object.entries(vars)) {
        text = text.split(`{${name}}`).join(String(value));
      }
    }
    return text;
  };
}

export function initialLang(): Lang {
  const saved = localStorage.getItem("torbor.lang");
  if (saved === "en" || saved === "fa") return saved;
  const nav = typeof navigator !== "undefined" ? navigator.language : "en";
  return nav.toLowerCase().startsWith("fa") ? "fa" : "en";
}
