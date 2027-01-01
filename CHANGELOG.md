# Duru VPN changelog

## 0.9.25-1

- DNS Tunnel is now available on Android too: every APK bundles pinned MasterDNS, StormDNS, DNSTT, VayDNS and Soar clients for its ABI with their license texts.
- Added DNS tunnel profile link import and copy in Settings for `soar://` (WhiteDNS profiles), `masterdns://`, `stormdns://`, `cottendns://`, `dnst://`, `dnstt://`, `vaydns://`, `noizdns://` and `slipnet://` links.
- Added a verified public resolver list refreshed and tested every two hours by GitHub Actions; Settings can refresh it, use one resolver or apply the fastest set, with a bundled fallback while offline.

## 0.9.24-1

- Added a DNS Tunnel connection mode for networks where only DNS still works, with MasterDNS, StormDNS, DNSTT, VayDNS and Soar providers using your own delegated tunnel domain.
- Added provider-specific DNS tunnel settings in Connection Mode, including resolver lists, encryption, Soar resolver discovery and TCP DNS fallback; DNS tunnel health checks and Pause are handled like the other sidecar engines.
- Bundled pinned DNS tunnel clients for Windows and Linux packages (including a small Soar SOCKS5 wrapper) with their license texts; on Linux use Local proxy mode, while Windows System Tunnel bypasses the tunnel sidecars.

## 0.9.23-1

- Automatically detects slow or failing tunnel routes and fails over to a pre-verified faster or healthier server without dropping the local SOCKS listener or System Tunnel, keeping the connection alive while the route changes.
- The connection banner now shows an honest route-health state: slow routes and in-progress route switches are marked clearly, and Tor, Aether, Psiphon, Proton and Lantern report real route health too.
- The exit-country flag behind the connected banner is larger and easier to see.

## 0.9.22-1

- The connected banner on the dashboard now places the flag of the real exit country behind the status text, resolved from the exit IP, and Connection details plus Exit IP also show the city reported for that address.
- Redesigned the Subscriptions section around one clear import action and a simple Automatic/Manual server choice, with compact subscription cards for data usage and expiry while advanced server tools stay available behind a disclosure.

## 0.9.21-1

- Windows System Tunnel now skips stale phantom Wintun interface entries that previously exhausted the fixed `duru0`..`duru3` alternate names and blocked every TUN connection, and falls back to a process-unique `duru...` adapter name if needed.

## 0.9.20-1

- Fixed the connected uptime counter staying at 0s because the dashboard's clock only ticked while paused.
- Lantern connects again: the sidecar reported Duru's `0.9.x` app version to Lantern's config endpoint, which now rejects it with HTTP 400, so a cold profile could never fetch its configuration. The engine now reports a Lantern-compatible `9.x` app version and the packaged sidecar no longer embeds Duru's version.

## 0.9.19-1

### Connecting and settings

- While connected, choosing another connection mode or route in Settings only changes the draft; the Reconnect prompt is gone and nothing restarts until Done is pressed. Closing the app window while a draft has changes applies them once, and Dashboard quick mode switches still apply immediately.
- Lantern's first Smart Location exit check uses the longer 12-second budget again and retries every 2 seconds, so a healthy Lantern core is no longer marked stuck in bootstrap while its first circuit is slow.

### IP leak protection

- Windows never retries the System Tunnel without `strict_route` while either Internet Kill Switch or IP Leak Protection is on; a WFP failure now stays fail-closed.
- Linux ignores legacy `tun.dns = "direct"` while IP Leak Protection is on (uses virtual DNS), preventing direct UDP DNS from escaping the tunnel.
- Android reports whether Private DNS is set to a hostname and shows a warning with a shortcut to Private DNS settings, since Android lets a Private DNS hostname override the VPN resolver.
- Android VPN status now passes `direct` and `resumeInMs` through the Rust bridge, fixing pause/resume countdown and direct-pause state detection.

## 0.9.18-1

### Faster, clearer connecting

- Regular engine startup no longer shows "Bootstrapping connection" on every connect: Tor and other engines keep the familiar "Connecting" / route wording and Auto keeps "Testing routes". Detailed phase labels remain for real tunnel stages (installing system tunnel, installing routes, verifying, waiting for network, retrying).
- Auto skips Lantern until Lantern has a cached Smart Location profile (from using Lantern standalone or in a chain). A cold Lantern first run can spend minutes fetching its configuration and is too heavy to launch alongside every Auto race candidate, especially on Android; warm Lantern still joins Auto.
- Psiphon/Proton readiness no longer waits for a slow exit check when the core's own tunnel notice arrives first.
- Linux TUN resolves all domain bridge endpoints for the bypass concurrently under one 2-second deadline instead of up to 2 seconds per host before Tor bootstrap.
- Fixed the UI translation test on Windows paths.

## 0.9.17-1

### Desktop connections

- Windows checks the active IPv4 routes using IP Helper before reporting System Tunnel as ready. It waits for the external engine to stop before reconnecting.
- Auto shortens the comparison window for healthy routes and stops waiting on sustained bootstrap failures. Connections with sample loss retain the longer comparison window.
- Windows packaging now verifies repeated local SOCKS5 connections and data transfer through Xray and sing-box.

### Downloads

[Choose a download for your device](https://arsalan-codes.github.io/duru-vpn/). The new page offers platform-specific downloads, checksums and installation tips. The network globe respects reduced motion.

Windows users can install Setup or extract the full portable ZIP. Check the matching `.sha256` file for Windows or `SHA256SUMS` for Android and Linux.

## 0.9.16-1

- Fixed a false "System Tunnel did not start" warning on Windows: it no longer appears while connecting or when administrator approval is already granted, and a real tunnel failure now shows its exact reason.
- System Tunnel self-heals on Windows: stale adapters from crashed runs are cleaned up or bypassed, and setup retries with safer settings instead of failing outright.
- Windows updates now install in place from inside the app: the verified Setup installer upgrades your current copy (all-users, per-user or portable folder), keeps your settings and reopens Duru VPN when it finishes.
- Connecting shows which route is being tried and how far bootstrap has progressed.
- One-tap Copy diagnostics in System Tunnel settings for reporting connection problems.

## Unreleased · 0.9.15

- Connect is faster and steadier: the winning route is kept warm, so reconnects and Resume skip the full search.
- No more endless connecting: a stalled attempt now fails with a clear reason and falls back instead of spinning forever.
- Windows status updates are near-instant, so connecting and connected show without the old lag.
- System Tunnel installation is time-bounded; a stuck setup fails cleanly instead of hanging Connect.
- Connecting shows progressive phases, so you can see what the app is doing at each step.

## Unreleased · 0.9.14

- Windows System Tunnel now asks for administrator approval (UAC) when you press Connect, reopens elevated and connects; declining changes nothing and offers local-proxy instead.
- Fixed Windows machines being read as offline forever (no core ever started) on gateway-less links such as PPPoE/mobile broadband.
- Fixed System Tunnel DNS deadlock: engine and bypassed apps resolve through a direct bootstrap resolver instead of the tunnel itself.
- Health checks no longer kill a healthy tunnel during Pause; parked tunnel restarts when its configuration changes.
- Honest kill switch: if the tunnel front-end cannot start with the kill switch on, the connection fails instead of going direct.

## 0.9.13

- Windows is completely silent now: no cmd windows from lyrebird or any helper, ever.
- The desktop window can be resized and maximized; your size is remembered for next launch.
- Desktop intelligence: Lantern joins Auto, dead tunnels are detected and restarted, kill switch protects from the first second.
- Network changes and sleep/wake on Windows and Linux recover the connection automatically.
- Stability hardening across every desktop section: bounded restarts, honest status, no orphan helpers.

### Silent Windows (no console windows)

- The previous no-console claim failed on a real device: lyrebird.exe is a console program and Arti/Aether spawned it without CREATE_NO_WINDOW, so opening the app (bridge probes) opened many cmd windows. Every pluggable transport on Windows now starts through a hidden `duru-vpn pt-launch` launcher in the GUI-subsystem engine, which spawns the real transport with CREATE_NO_WINDOW, proxies stdin/stdout/stderr byte-for-byte, keeps per-transport state separate, and kills the transport when the launcher dies (kill-on-close Job Object). Aether's own Tor/PT spawns and its Psiphon client are covered too. The official lyrebird binary ships unmodified with the same hash verification; packaging smoke-tests the PT greeting through the launcher. The hidden-console AllocConsole hack is gone.

### Resizable desktop window with remembered size

- The Windows/Linux window is resizable (minimum 360×560, default 420×760) and maximizable, with a maximize/restore titlebar button. The chosen logical size is saved atomically beside the user config and restored before the window shows, with DPI-correct scaling; maximized/minimized and corrupt values are never saved. Android is unchanged.

### Desktop intelligence and stability

- Auto now races Lantern as a candidate alongside Tor, Psiphon, Proton, subscriptions and Aether.
- Every engine has a post-ready exit health monitor (Tor, Aether, Lantern, Psiphon, Proton, proxy cores): a tunnel that dies after connecting is detected within minutes and restarted/fallen back instead of showing "connected" forever.
- With TUN + kill switch, the front-end is installed before the engine bootstraps, so traffic is fail-closed from the first second instead of direct during startup. A dead parked TUN front-end no longer poisons later attempts.
- Engine crashes restart with bounded backoff (2s/4s/8s, max 3 consecutive; quick startup failures are not retried). Windows network-change detection is real now (adapter/gateway aware, ignores our own TUN), and sleep/wake is detected and recovered on Windows and Linux.
- Windows sidecars run in a kill-on-close Job Object: Disconnect leaves no orphan lyrebird/helper processes.
- Windows now adopts/stops an external (CLI/service) engine like Linux, stale status snapshots are no longer trusted as "running", the in-app Windows update exits the app so the installer can replace files (close-to-tray no longer deadlocks it), helper commands (bridges/tasklist/netstat/PowerShell) are timeout-bounded, and Linux packages depend on polkit/xdg-utils.
- Bridge probes no longer run while paused; non-A/AAAA DNS queries in the Windows tunnel are rejected instead of leaking to the local resolver; a default-route bypass and an empty SOCKS password are rejected in config; sidecar log output is bounded.

## Unreleased · 0.9.12

- Update downloads can pause and resume; an interrupted download continues where it stopped.
- The traffic graph is redesigned like Speedify: flowing download/upload areas, peak and average.
- Subscriptions show data usage, remaining volume and expiry, with rename and refresh-all.
- Switching language no longer mirrors the layout; the interface stays stable in both languages.
- Persian text now uses the bundled Estedad font, fully offline.

### Resumable app updates

- The update download keeps a partial file plus its state on disk and resumes with HTTP Range and If-Range (ETag/Last-Modified) after a pause, a network drop or closing the app. If the server refuses to resume, the download restarts from the beginning and the interface says so. Progress shows speed, estimated time left and how much was resumed; Pause, Resume and Cancel are in Settings → App Updates, and a paused download is offered again on the next launch.
- Fixes found in the audit: Windows downloaded the portable ZIP and then failed to install it — it now downloads and runs the Setup.exe installer; Linux now picks the deb/rpm/Arch package matching the distribution instead of always Arch; the 180-second total timeout that killed large downloads on slow links is gone (connect/read-stall timeouts remain); the finished file is verified against SHA256SUMS, the asset's own `.sha256` file when published, and the GitHub release digest.

### Speedify-style traffic graph

- Download and upload are separate flowing filled areas with a smooth curve, a peak chip on the highest point, a dashed average line, ceiling/mid/zero scale labels and a Peak/Average statistics row, in light and dark themes on desktop and mobile. No Speedify logo or assets are used.

### Subscriptions

- Subscription cards show the provider title (or your own name — Rename is kept across refreshes), a data-usage bar with used/remaining volume, days left and expiry date from the standard Subscription-Userinfo header, last-updated time, server count and per-core counts, with expired/almost-out warnings. Refresh all updates every subscription and one failure never drops another list's servers. Server rows show their protocol (VLESS, Hysteria2, WireGuard…) and search matches protocol names. An empty state explains where usage and expiry will appear.

### Stable layout and Estedad font

- Changing language no longer flips the interface: rows, controls and charts keep one fixed direction in English and Persian, only the copy changes, and Persian sentences still read correctly. Persian text uses the bundled Estedad variable font (OFL-1.1, 57 KB Arabic subset, works offline); Latin text, digits and protocol names keep Inter.

## Unreleased · 0.9.11

- VLESS, Reality, Hysteria2 and full public WireGuard, alone or in a Chain.
- A compact in-app card announces new releases; it never blocks connecting.
- Honest status everywhere: Pause warnings, instant status, guided Chain builder.
- The whole interface is now in Persian with real RTL layout.
- Lantern gains a location picker: Smart Location or a country it offers you.

### VLESS, Reality, Hysteria2 and WireGuard

- WireGuard is now a full public protocol, not only Proton: `wg://` links, standard multi-peer `.conf` profiles from the clipboard, and native sing-box/Xray JSON, with key, CIDR, MTU, reserved, keepalive and preshared-key validation.
- Hysteria2 gains salamander obfs with a required password, up/down bandwidth, port hopping (`mport`, hop interval), default ALPN `h3` and `pinSHA256`.
- VLESS and Reality validate UUID, flow, fingerprint, packet encoding and the Reality `pbk`/`sid`/`spx` parameters at import; impossible combinations such as WebSocket + Reality are rejected immediately with a clear error.
- All four protocols appear in the server list with health checks and suspension, connect alone or in a Chain, and work behind the TUN and the local proxy on Android, Windows and Linux. Hysteria2 and WireGuard need UDP, so they can only be the first Chain hop.

### In-app update notice

- When a new stable release is published, the app shows a compact, non-blocking card shortly after launch with the new version and a short summary of the changes. Download opens the official download page, which picks the right file for the platform and architecture; "Later" snoozes the reminder for a day and closing the card silences that version, while the next release shows again.
- The check runs in the background at most every 6 hours, never slows down entry or connecting, fails silently offline, and sends no user data. It can be turned off in Settings → App updates, where a manual check remains available. Android updates now select the APK matching the device architecture (arm64-v8a, armeabi-v7a, x86_64 or universal).

### Lantern location choice

- Lantern gains a location picker in Connection Mode: Smart Location (the default) or one of the countries Lantern offered this account on the last connection, cached with their cities. The choice is stored by country, applies standalone and as a Chain hop, and changing it reconnects Lantern.
- Lantern decides which countries each account can use; server selection is officially a Pro feature and a free account sees a smaller list, so a chosen country is never guaranteed. If Lantern no longer offers it, Duru falls back to Smart Location and says so in the log and in Settings instead of failing the connection.

### Honest status everywhere (UI/UX fixes)

- The in-app Pause warning now matches the notification on Android too: "Paused — direct, unprotected" with the same notice as desktop, and "Paused — traffic blocked" under Android lockdown. Pause 5 min, Resume in 5 min and Stay paused are offered on every platform with a live countdown.
- Tapping Pause or Pause 5 min updates the status immediately instead of showing "Connected" until the next poll.
- The Internet Kill Switch reads "Inactive · needs System Tunnel" in Local proxy mode instead of a misleading "On".
- Changing the engine or chain while connected asks before reconnecting; browsing options no longer restarts a live connection.
- Chains are built step by step (first, second, optional third hop) with impossible combinations disabled and explained, replacing the flat hundred-entry dropdown.
- First run explains Auto, Local proxy and System Tunnel/System VPN coverage; the dashboard keeps a one-line coverage note. The main connect toggle is a 44px touch target with a power glyph.
- Disabled test buttons say why, a fresh connection shows "Collecting traffic samples…" instead of an empty chart, and uptime no longer counts paused time.
- Link contrast passes WCAG and small text uses rem with a 12px floor.

### Persian interface

- The whole interface is now translated to Persian with real RTL layout: dashboard, settings and every panel, Chain builder, subscriptions, Bypass, QR sharing, logs, usage, onboarding, update notice and errors. Protocol and engine names (VLESS, Reality, Hysteria2, WireGuard, Tor, Lantern…) stay in Latin. First run follows the device language; the choice in Settings → Appearance is stored. A test fails if new UI copy ships without a Persian translation.

## Unreleased · 0.9.10

### Windows TUN and Tor fixes, fixed desktop window

- Windows system tunnel starts again: `route_exclude_address` entries now always carry an explicit CIDR prefix (`255.255.255.255/32`, host entries `/32` or `/128`). sing-box decodes that list with `netip.ParsePrefix` and rejected the bare broadcast address, which killed the TUN front-end while proxy mode kept working.
- Tor connects on Windows again: the Linux `SO_MARK` socket mark is now a no-op where it does not exist (Windows bypasses engine processes by name instead), instead of failing every Arti connection with "Socket routing marks require Linux". Linux and Android marking is unchanged.
- The desktop window is fixed at a phone-like 420x760 logical size on Windows and Linux: not resizable, not maximizable, no maximize button or double-click maximize. Content scrolls inside the window, and the logical size scales with display DPI.
- Android version code 27. Android code is unchanged in this release; the APK is rebuilt only to keep version numbers aligned.

### Windows installer, no console window

- Windows now ships a simple Inno Setup installer (`DuruVPN-<version>-Setup.exe`) next to the portable ZIP: welcome and finish pages, Program Files install with Desktop and Start Menu shortcuts, launch after install, clean uninstall, and in-place upgrades that keep settings. The first wizard page also offers a per-user install that needs no administrator rights; administrator approval is only for the all-users location (and, later, the System Tunnel adapter). Uninstall keeps settings and profiles unless the user explicitly answers yes to removing them. The installer is not code-signed yet, so SmartScreen may warn on first run; verify its SHA256 against the release checksum.
- Opening Duru VPN on Windows no longer shows a terminal or cmd window: the engine is now a GUI-subsystem binary like the UI (CI verifies the PE subsystem of both), every sidecar core is spawned with `CREATE_NO_WINDOW`, and pluggable-transport helpers inherit a hidden console instead of popping up their own. Engine logs go to `<data_dir>/logs/engine.log` (rotated at 5 MiB) and to the in-app Logs page. CLI subcommands still print into the terminal that launched them, and `DURU_VPN_CONSOLE=1` keeps a visible console for debugging.

## Unreleased · 0.9.9

### Pause means direct internet

- Pause and Pause 5 min now do what they say on Android, Windows and Linux: the system tunnel and kill switch come down, traffic goes direct and unprotected, and the engine stays warm so Resume reconnects fast. The notification, dashboard and tray say plainly that the internet is direct and NOT protected while paused. Desktop gains Pause 5 min with automatic resume. On Android with lockdown (Always-on + Block connections without VPN) direct internet is impossible, so Pause stays fail-closed and says so.
- In local proxy mode, paused SOCKS clients are relayed directly instead of refused, so proxied apps keep working unprotected until Resume.

### Subscription import from the clipboard

- The always-open config box is gone. One tap on "Import from clipboard" reads the clipboard natively (Android plugin, desktop Tauri clipboard plugin), detects an HTTPS subscription link, single or multiple share links, base64 or Xray/sing-box JSON, and shows a short preview (kind, server count, first names, cores) before anything is saved. Manual and file entry remain folded away as a fallback, HTTP links are rejected, duplicates offer Refresh, and after import the app offers to clear the clipboard secret.

### Smart server health

- Subscription servers now have a lifecycle: healthy, slow, unstable and suspended, with a stable identity across refreshes and a recorded failure reason (DNS, TCP, TLS, handshake, HTTP, timeout). A cheap DNS+TCP pre-check runs before any core is started, dead servers are suspended after repeated failures and retried with exponential backoff up to 6 hours, periodic checks only touch the best and stale servers, checks stop while paused, and the old 30-second full retest loop in the UI is gone. Sleeping servers are grouped folded in the list with their reason and last success, automatic selection only picks healthy or slow servers, and a manual retest always overrides suspension.

### Share the app by QR code

- Settings gains "Share Duru VPN": a big QR code (generated offline, encoding only the public download link) that a friend scans to get the latest release matched to their phone. The download page (`site/`, served by GitHub Pages) resolves the newest GitHub release at scan time, recommends the APK for the scanning device's architecture (arm64-v8a, armeabi-v7a, x86_64 or universal, detected from Client Hints/User-Agent with a clear manual choice), and shows sizes and SHA256 checksums with direct official download links. No tracking, no user data in the code.

### Faster CI

- Release workflows cache Cargo, Go, npm, Gradle and pinned sidecar archives with exact keys, and pushes to main warm the cache so tag releases start hot.

- Android version code 26. This release changes Android too (direct Pause, clipboard import, smart health); it is not a version-only rebuild.

## [0.9.8-1](https://github.com/arsalan-codes/duru-vpn/releases/tag/v0.9.8-1) · 2026-12-25

### Lantern in chains

- Lantern can now be any hop in a custom chain on Android, Windows and Linux: as the entry hop the next engine dials through Lantern's SOCKS inbound, and as a later hop Radiance dials its servers through the previous engine's SOCKS listener (new `RADIANCE_OUTBOUND_SOCKS_ADDRESS` carrier detour in the pinned Radiance build). A chain hop shares the standalone Lantern profile, so it does not bootstrap a second identity.
- Proton VPN still cannot follow Lantern: WireGuard needs UDP and a Lantern hop cannot carry it. Place Proton first or directly after Aether. Subscription nodes with TUIC or Hysteria2 still belong first in a chain.
- Chain startup gives a Lantern hop its full first-run bootstrap budget instead of the generic chain deadline.
- Linux System Tunnel chains remain Aether → Proton only; Lantern chains on Linux use the local proxy. On Windows, Lantern chains work behind the System Tunnel (process-name bypass), and on Android behind the VPN service.
- Android version code 25. This release changes Android too: the APK gains Lantern chain support, it is not a version-only rebuild.

## [0.9.7-3](https://github.com/arsalan-codes/duru-vpn/releases/tag/v0.9.7-3) · 2026-12-25

### More Android and Linux packages

- Android now ships every standard ABI: `arm64-v8a`, `armeabi-v7a` (32-bit ARM) and `x86_64` (Chromebooks/emulators), plus a `universal` APK containing all three. Every APK bundles the full engine set for its ABI; the only exception is the Conjure bridge transport on x86_64, which Tor Browser does not publish for that ABI, so Conjure bridges stay unavailable there.
- Linux now ships Debian/Ubuntu (`.deb`) and Fedora/RHEL (`.rpm`) packages next to the Arch package, with the same binaries, sidecars, desktop entry, icons and `cap_net_admin` install step.
- No Android or desktop feature changes in this release; it only adds package variants. The Windows ZIP is rebuilt unchanged apart from its file name.

### Downloads

- Android 8+ APKs (arm64-v8a, armeabi-v7a, x86_64, universal), version code 24.
- Arch, Debian/Ubuntu and Fedora/RHEL x86_64 packages.
- Windows 10/11 x64 portable ZIP (unsigned) with its own SHA256 file.
- Verify the Android and Linux downloads with SHA256SUMS.

## [0.9.7-1](https://github.com/arsalan-codes/duru-vpn/releases/tag/v0.9.7-1) · 2026-12-25

### Windows desktop parity

- Windows is no longer a local-proxy preview: the portable ZIP bundles every engine — Tor with lyrebird bridges (obfs4/WebTunnel/Snowflake), Aether, Psiphon, Proton VPN, Xray/sing-box subscriptions, experimental Lantern and custom chains — plus `wintun.dll` and a license file for each bundled component.
- **System Tunnel** routes the whole device through a Wintun adapter via sing-box. Windows asks for administrator approval when the tunnel starts; declining keeps local proxy mode. The first connection may also show a Windows Firewall prompt for the bundled engines.
- **Pause/Resume** blocks tunneled traffic while keeping the session and engine warm, the app lives in the **system tray** when the window closes, and **per-process bypass** excludes chosen processes from the System Tunnel.

### Downloads

- Android 8+ arm64-v8a APK, version code 24.
- Arch Linux x86_64 package.
- Windows 10/11 x64 portable ZIP (unsigned) with its own SHA256 file.
- Verify the Android and Linux downloads with SHA256SUMS.

## [0.9.6-1](https://github.com/arsalan-codes/duru-vpn/releases/tag/v0.9.6-1) · 2026-12-24

### Lantern on Android

- Fix Lantern failing at startup on Android with "netlink socket in Android is banned by Google". The Lantern core runs without its own TUN (Duru owns the VPN and excludes its own package), so it no longer asks sing-box for an interface monitor on Android; that monitor opened a netlink socket Android bans for app UIDs and made box creation fail before the SOCKS inbound opened. Linux and Windows keep interface detection unchanged.

### Downloads

- Android 8+ arm64-v8a APK, version code 23.
- Arch Linux x86_64 package.
- Windows 10/11 x64 portable ZIP (unsigned) with its own SHA256 file.
- Verify the Android and Linux downloads with SHA256SUMS.

## [0.9.5-1](https://github.com/arsalan-codes/duru-vpn/releases/tag/v0.9.5-1) · 2026-12-24

### Lantern startup fix

- Bundle the Lantern core (`lantern.exe`) in the Windows portable ZIP and enable Lantern in the Windows UI; it previously failed immediately because the core was missing from the package.
- Give Lantern a 15-minute first-run startup budget so creating its anonymous user and fetching its configuration on filtered networks is not cut off mid-bootstrap. Disconnect still cancels immediately and bootstrap progress is shown.
- Surface core stdout/stderr in the Duru log (capped and redacted) and include the core's last meaningful line in startup errors, instead of discarding the real cause.
- Report the real app version to Lantern instead of `dev`.

### Downloads

- Android 8+ arm64-v8a APK, version code 22.
- Arch Linux x86_64 package.
- Windows 10/11 x64 portable ZIP (unsigned) with its own SHA256 file.
- Verify the Android and Linux downloads with SHA256SUMS.

## 0.9.4-1

### Subscriptions and Lantern

- Paste an HTTPS subscription from the clipboard or import a file. Duru chooses Xray or sing-box for each server and ranks available routes across lists.
- Filter by list, search by core and pin a server. Existing server libraries appear in Subscriptions.
- Try experimental Lantern Smart Location on Android or in Linux local proxy mode. Free server access depends on Lantern availability.


### Pair & Share

- Add **Settings → Sharing → Pair & Share** to share the active VPN connection with nearby devices as an authenticated local HTTP and SOCKS5 proxy.
- Show a QR proxy link, copyable HTTP/SOCKS5 links, Wi-Fi/hotspot/Ethernet/USB-tethering addresses, a pairing code with rotation, port selection and active connection count.
- Relay shared sessions through the loopback VPN proxy, block local/private destinations, cap concurrent sessions and stop sharing when the VPN disconnects.

## [0.9.3-1](https://github.com/arsalan-codes/duru-vpn/releases/tag/v0.9.3-1) · 2026-12-22

### Connection and dashboard

- Pause Android VPN traffic from the notification, resume on the same tunnel or set a five-minute pause. Optional sounds signal connection changes.
- Inspect download, upload, latency and packet history. Enable Graph Rotation to cycle through available charts every 20 seconds.
- Improve Auto route selection, Tor bridge management and Proton server refresh when live status data is unavailable.

### Privacy

- Choose Auto DNS, Quad9, Cloudflare, OpenDNS, AdGuard or a custom IPv4 resolver. IP Leak Protection is on by default.
- Android reports the system kill switch when available. Enable Always-on VPN and Block connections without VPN in Android settings for protection after disconnect.
- Save bypass selections and opt into local usage-based suggestions. Service bypass requires Android 10+, Auto DNS, exclusion mode and system blocking off. Selected domains use direct DNS and web TCP connections that can reveal your IP.

### Downloads

- Android 8+ arm64-v8a APK, version code 20.
- Arch Linux x86_64 package.
- Verify downloads with SHA256SUMS.

## [0.9.2-1](https://github.com/arsalan-codes/duru-vpn/releases/tag/v0.9.2-1) · 2026-12-21

### Connection recovery

- Duru VPN pauses the engine when it detects network loss. When connectivity stabilizes, Auto checks routes again. Manual modes retry the selected route. Tap **Cancel** while paused to prevent a restart.
- Tap the connected switch or status banner for **Reconnect**, **Disconnect** or **New connection**. New connection keeps the current route active while you choose another one.
- Auto adjusts its checks to changes in response time. A single unreachable test site no longer triggers a route change. Xray and sing-box try a second destination when the first stalls or fails.

### Proton VPN

- While signed in and connected, open the server picker to refresh data older than 15 minutes through your current proxy. While disconnected, Duru VPN can start a temporary local proxy. Enable **Use proxy only** to skip direct access.
- Automatic selection combines server status and load with recent startup times, response times, transfer estimates and failures. Speed estimates appear only for recently measured tunnels. You can still select a server manually.

### Service Access

- Check YouTube, ChatGPT and Claude alongside Google and Gemini through the active connection. The results describe public web pages. Access to a signed-in account may differ.

### Downloads

- **Android** supports arm64-v8a devices running Android 8 or later. Version code 19 uses the same signing certificate as 0.9.1-1.
- **Arch Linux** includes the x86_64 desktop app, CLI and bundled engines.
- Use **SHA256SUMS** to verify either download.
