# Duru VPN technical guide

[Project overview and downloads](../README.md) · [Example configuration](../examples/duru-vpn.toml) · [Release history](../CHANGELOG.md)

Run the commands below from the repository root.

## Quick start (development)

```sh
cargo run -- core --config examples/duru-vpn.toml
```

In another terminal:

```sh
curl --socks5-hostname 127.0.0.1:19050 https://check.torproject.org/api/ip
cargo run -- status --config examples/duru-vpn.toml
```

Expected: `{"IsTor":true,...}`. The first run bootstraps Tor and can take anywhere from a few seconds to a minute.

Without `--config`, the CLI looks for `/etc/duru-vpn/config.toml`, then a repository checkout's `examples/duru-vpn.toml`, then `~/.config/duru-vpn/config.toml` (created on first run). `DURU_VPN_CONFIG` overrides these defaults. Existing configuration, data and cache paths remain in use when present.

## Desktop app

The Tauri 2 shell lives in [`ui/`](../ui/). It controls the same `duru-vpn core` process and edits the same TOML file, so the CLI stays authoritative.

Prerequisites: Rust 1.92+, Node 20+, and the WebKitGTK stack. On Debian/Ubuntu: `sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libssl-dev`. On Arch: `sudo pacman -S webkit2gtk-4.1 libsoup3 gtk3 librsvg openssl`.

```sh
cargo build --release            # the app prefers the release binary
sudo install -Dm755 target/release/duru-vpn /usr/local/bin/duru-vpn
cd ui
npm install
npm run tauri dev                # development window (live Vite server)
npm run tauri build              # .deb and AppImage bundles
```

A standalone release binary can also be built with plain cargo. The `custom-protocol` feature is what embeds `ui/dist` instead of pointing at the dev server:

```sh
(cd ui && npm run build)
(cd ui/src-tauri && cargo build --release --features custom-protocol)
```

- **Connection** lets you connect or cancel from the dashboard. While connected, tap the switch or status banner for **Reconnect**, **Disconnect** or **New connection**. Android, Linux and Windows offer **Pause** and **Resume**; on Windows they are also in the system-tray menu. Reconnect restarts the current settings. New connection opens the route picker and keeps the previous route running until you apply a valid choice.
- **Settings → Service Access** checks the public pages for Google, Gemini, YouTube, ChatGPT and Claude in parallel through the active proxy. Each request has a 12-second deadline and uses no browser cookies. An HTTP response describes public web access only. Regional restrictions and account permissions still apply.
- **Settings:** connection mode (Auto, Tor/Arti, Aether, Psiphon, Subscriptions, experimental Lantern, Proton VPN or Chain), lanes, exit country, connect mode, timeouts, attempts, prewarm, listen address, log privacy, TUN and bridges. Settings save automatically and restart a connection managed by the app. Text fields apply after you leave them. TOML comments are preserved.
- **Appearance:** light, dark or follow-system theme with a Speedify-inspired palette, applied live and remembered on the device.
- **Logs:** live engine output with level filters, search, follow mode and copy.
- **Keyboard shortcuts:** Use `1`/`2`/`3` for Connection, Settings, and Logs.

The desktop window uses the same compact, phone-style shell as the Android build: a 430×860 portrait window by default (resizable between 360 and 520 px wide) with a slim frameless titlebar, a live dashboard, touch-sized controls and a settings menu with diagnostic logs. Platform-specific features stay different: Linux uses TUN mode, Windows uses a Wintun System Tunnel via sing-box, Android uses `VpnService`. `DURU_VPN_CONFIG` and `DURU_VPN_BIN` override the auto-detected configuration and engine binary. If you close the window while the engine is running, the process keeps running (useful for keeping the tunnel alive); the next launch detects it as an external engine and can still stop it from the dashboard.

The app shows a slow-connection message when Arti reports a persistent blockage. The Logs tab shows the connection attempts.

The desktop app defaults to WebKitGTK's shared-memory renderer (`WEBKIT_DISABLE_DMABUF_RENDERER=1`) because the DMA-BUF renderer can paint uninitialized GPU memory — colored horizontal stripes across cards — on drivers such as Intel Haswell with Mesa on Wayland. Set the variable yourself before launching to choose a different renderer.

## Automatic route selection

Choose **Auto** in **Settings → Connection Mode**. From 0.7 onward this can send traffic through **non-Tor exits**, including imported services. Choose **Tor (Arti)** when Tor-only routing is required. A manually pinned Tor bridge or a nonstandard or authenticated local listener keeps Auto on Tor.

Duru VPN races direct Tor and up to three available bridges as one group, Psiphon, Aether and the configured Proton, Xray and sing-box profiles. Manual pins and explicit fallback policies remain in force. Automatic personal libraries compare eligible servers across subscriptions. Multi-hop chains remain explicit. Aether tests MASQUE over HTTP/3 and HTTP/2 plus WireGuard in separate working directories. A saved GOOL or MIM preference adds that candidate. These trials preserve explicit gateway and IP-family constraints.

The Tor group compares exit streams and recent bridge results for up to 1.25 seconds after its first success. The full race requires two successful HTTPS requests. It repeats the first successful check on a new socket while the other endpoint is still in flight. Once two responses succeed, the remaining check gets 0.6 to 2 seconds of extra time. An unanswered request counts as loss. After a verified result, Auto allows 0.65 to 5 seconds to compare contenders (6 seconds when a check was missed). The window depends on speed and missed checks. Scoring combines startup, a bounded 32 KiB download, average and peak response time, timing variation and missed requests. Tests use speed.cloudflare.com and example.com through the trial SOCKS listeners. Route history is local. Its weight halves each hour and expires after a day. Losing an active route adds a two-minute penalty. Slow candidates may miss the window. No route is guaranteed to work in a total outage.

Android and local proxy sessions keep the verified listener. Linux system TUN reopens the winner with routing marks. Auto tracks response time and variation separately for the two test sites, using the smoothing weights from [quiche's RTT estimator](https://github.com/cloudflare/quiche/blob/master/quiche/src/recovery/rtt.rs). Stable routes are checked every 75 seconds. Slow responses shorten this interval to 20 seconds. If both sites fail, Auto checks again after 10 and 6 seconds. Three consecutive double failures or an unexpected exit trigger a new race, with up to two consecutive re-selections. Ten minutes on one route resets that limit.

**Android traffic pause** keeps the VPN interface, local forwarder and engine running. Duru VPN drops packets in both directions for apps routed through the VPN. Excluded apps, explicit local proxy clients and the engine’s own control traffic remain outside this gate. A manual pause lasts until Resume or Disconnect. The five-minute timer uses elapsed time and is checked when the service wakes. The dashboard also offers Pause and Resume. Changes to connection settings while paused are saved for the next connection. Resuming does not restart a healthy tunnel. Remote sessions can time out and a real network loss can still cause route recovery.

**Connection sounds** play on connection and disconnection. To mute both cues, turn off **Settings → Appearance → Connection sounds**. Android uses the notification service to play the cues and respects silent and vibrate modes.

**Network loss** pauses the engine after 800 ms. The existing system VPN interface stays in place while the engine is paused. After 1.2 seconds of stable connectivity, Auto runs a fresh race and explicit modes retry their selected route. Failed recovery starts back off for 2, 4 and 8 seconds. Cancel or Disconnect clears the pending restart. Android tracks non-VPN networks through [network callbacks](https://github.com/aosp-mirror/platform_frameworks_base/blob/android-11.0.0_r1/core/java/android/net/ConnectivityManager.java#L3345). It allows initial use on networks that block Android validation, ignores captive portals and suspended networks, and detects loss of prior validation. Linux watches default routes and carrier state. An upstream outage that leaves the link and route intact may only be detected by the engine's own checks.

The dashboard obtains the exit IP and country together from Cloudflare's HTTPS trace through the selected SOCKS proxy on connection and periodically while visible. The Latency tab also samples the trace every six seconds while open. A different destination may see a different exit, particularly on Tor. If no valid trace is available no location is inferred from the requested region.

For CLI use, set `backend = "auto"` in `[engine]`. On mobile and desktop the selected route appears after the connection starts serving traffic.

## Bridges

Bridges keep Tor reachable when direct connections to Tor relays are blocked, and disguise the traffic as obfuscated (obfs4), HTTPS (WebTunnel) or WebRTC/domain-fronted (Snowflake) connections. Manual Tor uses direct connections by default. To require bridges, select Tor and enable **Use bridges** in **Settings → Tor Bridges**. The app can rank bridges automatically or use a manual selection. You can also configure bridges in TOML:

```toml
[bridges]
enabled = true
mode = "auto"          # or "manual" with `selected = "Bridge ..."`
include_builtin = true # Tor Browser's obfs4 + Snowflake lines as candidates
auto_update = true     # fresh lines from Tor Moat/BridgeDB + Onionoo relays
monitor = true         # background health checks and auto re-ranking
fetch_relays = true    # fresh plain Tor relays as fallback bridges
update_interval_s = 21600   # 6 hours
monitor_interval_s = 1200   # 20 minutes
max_fresh = 24
top_n = 3                   # bridges handed to Arti in auto mode
startup_probe_limit = 0     # 0 = rank in background; no blocking probes at startup
# fetch_country = "IR"      # empty = auto-detect, then IR fallback

# Extra lines of your own (also accepted here for convenience):
# [tor]
# bridges = ["Bridge obfs4 192.0.2.1:443 FINGERPRINT cert=... iat-mode=0"]
```

**Candidates.** Duru VPN gathers bridge lines from `tor.bridges` (your own, e.g. from bridges.torproject.org or the Telegram bridge bot), from Tor Browser's built-in obfs4 and Snowflake lines (`include_builtin`), and from a **fresh online feed**: Tor Project's Moat/BridgeDB (`/moat/circumvention/settings` + `/builtin`) and, optionally, working plain relays from Onionoo. Fresh lines are validated, deduplicated, marked `fresh` in the list, capped by `max_fresh` and persisted in `data_dir/bridge-probes.json`. Moat chooses the distribution unless `bridges.fetch_country` is set. If the feed is unavailable, the working local cache remains available.

**Pluggable transports.** Arti's PT manager launches external binaries: Duru VPN's bundled `lyrebird` (covers obfs4, WebTunnel, Snowflake, meek_lite in one binary) or system `obfs4proxy`, `snowflake-client` or `webtunnel-client`. Binary lookup order: `[bridges.pt_paths] <transport> = "/path"`, `$DURU_VPN_PT_DIR`, `/usr/lib/duru-vpn/pt`, `/usr/libexec/duru-vpn/pt`, `/usr/local/lib/duru-vpn/pt`, a `pt/` directory next to the `duru-vpn` binary, the binary's own directory (the Windows ZIP layout, `lyrebird.exe`), then `PATH`. The Arch package ships Lyrebird at `/usr/lib/duru-vpn/pt/lyrebird` and the Windows ZIP ships `lyrebird.exe` next to `duru-vpn.exe`, so obfs4/WebTunnel/Snowflake work out of the box without extra packages.

**How ranking works.** Duru VPN starts an isolated Arti client for each bridge. Up to three tests run concurrently. Bootstrap has a configurable timeout of 15 to 300 seconds, with a default of 90 seconds. After bootstrap the client opens streams to `example.com`, `speed.cloudflare.com` and `www.torproject.org` on port 443 in parallel. Two must open within eight seconds.

Scores use up to six recent probes and ignore results more than a week older than the latest measurement. Recent samples carry more weight. Slow startup, high median stream latency, latency swings and failed checks reduce the score. The app stores up to ten results per bridge locally. A working result stays fresh for 24 hours. Failed routes become eligible for startup retesting after one hour, or earlier when no fresh route works.

**Bridge maintenance.** The app interleaves validated feed results and reserves up to a third of the pool for the strongest recently working bridges. Daily maintenance tests up to eight candidates, including new lines across providers and transports and an overdue failure when available. Open **Settings → Tor Bridges** to search by address, provider or transport, filter by health, inspect success counts and pin a route. Auto picks are candidates for the next connection. The Aether `tor-aether` route also uses the ranked list. Linux TUN defers probe tests until disconnection so its routing rules do not distort the results.

**Automatic mode.** Ranks available candidates, picks the best `top_n` working ones (default 3, so Arti can fail over between them) and hands them to Arti's bridge manager. At startup `startup_probe_limit` top unprobed/stale candidates may be probed synchronously; the default is `0`, so startup uses cached/built-in scores immediately and the background monitor probes and re-ranks candidates without delaying the first connection.

**Manual mode.** Uses exactly the bridge line in `bridges.selected` (the row you pick in the app). If no bridge is selected yet, it falls back to automatic selection instead of refusing to start.

**CLI:**

```sh
duru-vpn bridges                 # list candidates ranked, with scores and last probe
duru-vpn bridges --json          # same as JSON (used by the app)
duru-vpn bridges --probe         # probe every candidate now and refresh the ranking
duru-vpn bridges --update        # fetch fresh Moat/BridgeDB + Onionoo bridges now
duru-vpn bridges --update --probe --json   # refresh, probe and print JSON
```

Example (real output from a probe with Lyrebird):

```
probing 9 bridge candidate(s), timeout 90s each...
[1/9] ok   obfs4      212.83.43.74:443       score 41  bootstrap 39639ms latency 822ms
...
   transport  address                score  chosen bootstrap latency  source
*  obfs4      212.83.43.95:443       51     yes    26160ms   945ms    builtin
*  obfs4      212.83.43.74:443       41     yes    39639ms   822ms    builtin
```

**With TUN mode.** When TUN + kill switch are active, the PT helper's own sockets carry no engine mark, so the literal IP endpoints of the selected bridges are added automatically to the TUN bypass (routing rule + nftables accept). Domain-fronted bridges (WebTunnel/Snowflake) resolve their front hostname separately; if they are blocked in TUN mode, add the resolved front IPs to `tun.bypass`.

**Status.** `duru-vpn status` and the dashboard show the active bridges, e.g. `bridges: auto (obfs4, 3 bridge(s))`. The status JSON contains `[bridges] enabled/mode/active/count/transports/summary` plus `fresh`, `feed_at`, `feed_source`, `feed_country`, `feed_error`, `monitor_at` and `monitor_interval_s`; `duru-vpn bridges --json` adds every candidate with its source (`builtin`, `user`, `fresh`), score, chosen flag and last probe time.

## TUN mode

TUN mode covers every app on the machine, not only SOCKS-aware ones. It is off by default; enable it in the app (**Settings → TUN mode** and **Kill switch**) or in the configuration:

```toml
[tun]
enabled = true
kill_switch = true
```

or for one run: `duru-vpn core --tun` (and `--no-tun` to override a config that enables it).

How traffic flows:

```
apps -> TUN duru0 -> tun2proxy -> SOCKS5 (127.0.0.1:19050) -> Arti -> Tor -> exit -> target
```

- **Policy routing.** A TUN device (`duru0`, 10.0.0.33/24) is created and routing table `202` gets the default route to it. Rules in priority band 20000–20099 send everything there, with three exceptions evaluated first: the engine's own traffic (its sockets carry `SO_MARK 0x7a01`, so Tor relay and directory connections use the normal table and never loop), DNS queries (marked `0x7a02`, so they enter the TUN) and DHCP (`0x7a03`).
- **Fake-IP DNS.** DNS is answered locally by tun2proxy's virtual resolver from `198.18.0.0/15`. The fake IP maps back to the hostname, which is handed to the SOCKS front-end, so the Tor exit resolves the name and no DNS query leaks. `/etc/resolv.conf` is not modified; queries sent to any DNS server on port 53 are simply routed into the TUN. `dns = "over-tcp"` or `"direct"` are available as alternatives.
- **Kill switch.** An nftables table (`inet duru_vpn`) marks DNS/DHCP and, with `kill_switch = true`, drops every outgoing packet that is not loopback, is not the TUN device, does not carry the engine's or DHCP mark, or is not in a bypass range. Blocked connections fail with `EPERM`; routing changes made by other software cannot leak traffic.
- **Bypass.** With `bypass_lan = true` (default) private ranges (`10/8`, `172.16/12`, `192.168/16`, link-local, multicast) go directly through the normal table so routers, printers and NAS stay reachable. Add more with `bypass = ["203.0.113.0/24", ...]`. The fake-IP pool must not overlap a bypass range.
- **IPv6 fails fast.** Table 202 has an `unreachable` IPv6 default route and the catch-all v6 rule points at it, so IPv6 sockets fail immediately instead of leaking or hanging.
- **Privileges.** The engine needs `CAP_NET_ADMIN` (TUN, routes, rules, nftables) plus the `nftables` and `iproute2` tools. The Arch package sets the capability on `/usr/bin/duru-vpn` in its post-install script, so the app can turn TUN mode on as your user. Without the package: `sudo setcap cap_net_admin=ep $(command -v duru-vpn)` or run `sudo duru-vpn core ...`. `sudo setcap -r /usr/bin/duru-vpn` removes it again. The engine raises the capability into the ambient set for its `ip`/`nft` helpers, since file capabilities alone do not survive `execve` into those tools.
- **Crash recovery.** The engine removes its routes, rules and nftables table on normal exit. If it is killed hard (or the kill switch is left behind), the next start clears stale state automatically; to clear it by hand run `sudo duru-vpn recover` (or `duru-vpn recover` when the capability is set).

Reserved names: routing table `202`, ip rule priorities `20000–20099`, nft table `inet duru_vpn`, packet marks `0x7a01–0x7a03`, TUN address `10.0.0.33/24`. `duru-vpn status` and the desktop dashboard show the TUN device and kill-switch state when it is active.

## Aether engine (WARP, MASQUE, WireGuard)

Duru VPN can run the [Aether](https://github.com/QW-AI-Code/Aether) engine instead of, or around, Arti. Aether connects to Cloudflare WARP with MASQUE (HTTP/3 or HTTP/2) or WireGuard, can hide Tor inside that tunnel when Tor itself is blocked, and can carry WARP over Tor. The engine is vendored in `third_party/aether` and built with its `tor` feature.

Choose it in **Settings → Tunnel engine** (or edit `[engine]` in the configuration):

```toml
[engine]
backend = "aether"          # "tor" (default) or "aether"
aether_mode = "aether"      # "aether" | "aether-tor" | "tor-aether"
aether_protocol = "masque"  # "masque" | "wg" | "gool" | "mim"
aether_scan = "balanced"    # "turbo" | "balanced" | "thorough" | "verified" | "ironclad"
aether_ip = "v4"            # "v4" | "v6" | "dual"
aether_noize = "default"    # "default" | "off" | "light" | "firewall" | "balanced" | "gfw" | "aggressive"
aether_h2 = false           # MASQUE over HTTP/2 (TCP) instead of QUIC
aether_fragment = false     # fragment TLS ClientHello
aether_quick_reconnect = true
# aether_peer = "162.159.192.1:2408"   # pin one gateway, skip scanning
# aether_exit_loc = "!IR,RU"           # optional exit-country policy
# aether_binary = "/opt/aether/aether" # override engine path (desktop)
```

Routes:

| `aether_mode` | Path | Notes |
| --- | --- | --- |
| `aether` | device → WARP → internet | Fastest; WARP exit IP |
| `aether-tor` | device → WARP → Tor → internet | Aether runs Tor inside the WARP tunnel; useful where Tor is blocked; bridges are not needed |
| `tor-aether` | device → Tor → WARP → internet | Aether's Tor faces the network directly; Duru VPN's bridge settings (built-in/custom lines, probe ranking, `auto`/`manual`) are passed to Aether and their endpoints bypass the Linux TUN kill switch |

How it fits Duru VPN:

- **SOCKS proxy.** Aether serves its own local SOCKS5 proxy on `socks.listen` (no authentication, so it must stay on loopback; Duru VPN rejects non-loopback listeners in Aether mode). The SOCKS username/password settings are ignored in this mode.
- **TUN mode (Linux).** Aether is spawned with `--mark 0x7a01` so its sockets bypass the nftables kill switch; Duru VPN's tun2proxy and routing are otherwise unchanged. Aether's `--tor-pt` helpers (lyrebird) connect outside the mark, so selected bridge endpoints are added to the bypass list.
- **Android.** The engine ships in the APK as `libaether.so` (plus `libc++_shared.so`) next to `libLyrebird.so`. The Android app's `VpnService` excludes the Duru VPN app from the tunnel, so Aether's sockets go straight out while all other apps are captured by tun2proxy. No second VPN app is needed.
- **Status and logs.** Duru VPN mirrors Aether's stdout/stderr into the live log and writes the same status file (`state = ready` once Aether announces its SOCKS5 listener), so the desktop dashboard, `duru-vpn status` and the Android VPN orchestration work unchanged.
- Aether covers WARP and its built-in Tor chaining. Psiphon runs as a separate engine.

Build the engine sidecar/toolchain binaries:

```sh
packaging/aether/build-engine.sh host     # Linux: target/aether/release/aether (arch package installs it to /usr/lib/duru-vpn/aether)
packaging/aether/build-engine.sh windows  # Windows host: target/aether-windows/aether.exe (x86_64-pc-windows-msvc)
packaging/aether/build-engine.sh android  # cross-compile for $DURU_ANDROID_ABI (default arm64-v8a): packaging/android/jniLibs/<abi>/libaether.so (+ libc++_shared.so)
```

The Arch package (`packaging/arch/build-release.sh`) bundles `/usr/lib/duru-vpn/aether` and its licence texts. Duru VPN looks for the desktop engine at `engine.aether_binary`, `$DURU_VPN_AETHER_BIN`, next to itself, `/usr/lib/duru-vpn/aether`, `/usr/libexec/duru-vpn/aether`, the Cargo target directory, or `PATH`.

**License.** Aether is licensed under AGPL-3.0-only. Because Duru VPN links and distributes it, the combined work is distributed under AGPL-3.0-only; see `LICENSE`, `third_party/aether/LICENSE` and `third_party/aether/THIRD_PARTY_NOTICES.md`.

## Psiphon

Choose **Psiphon** in Settings. Duru VPN ships a signed bootstrap list from [PattN 8.0.5-P49](https://github.com/patterniha/PattN/releases/tag/8.0.5-P49) and the public verification key used by [Hiddify](https://github.com/hiddify/hiddify-sing-box/blob/077dbab/protocol/psiphon/outbound.go). Packaging verifies the original signed payload with OpenSSL. The Psiphon core can fetch signed updates. Custom JSON profiles take priority. Restore defaults in Settings to back up the local override. A configured CLI path must be removed from TOML separately. The signed list and custom profiles can also participate in Auto.

Country, protocol and aggressive mode are applied in memory, including in chains. The [MahsaNG settings](https://github.com/GFW-knocker/MahsaNG/blob/master/V2rayNG/app/src/main/kotlin/com/v2ray/ang/service/PsiphonVpnService.kt) informed the region and transport controls. Duru VPN uses the [official core's worker controls](https://github.com/Psiphon-Labs/psiphon-tunnel-core/blob/v2.0.44/psiphon/config.go). Selecting a region restricts available servers. Conduit depends on provider broker support. Fronted transports require compatible servers. Auto honors the provider defaults. The local listener stays loopback-only.

For CLI use set `backend = "psiphon"` and `psiphon_profile = "/path/to/provider-profile.json"` in `[engine]`. A profile can be raw provider JSON or an object with `config` and an optional `server_list` string. The normal listener is `127.0.0.1:19050`. Rebuild the [sidecar](../packaging/psiphon/README.md) for a development checkout.

### Daily bridge maintenance

The open app checks whether a bridge refresh or probe batch is due, including while disconnected. Tor also maintains the cache during connections when Auto or bridges are enabled. The default feed interval is 24 hours and each daily test run checks up to eight candidates. It gives new entries a chance alongside previously measured bridges. A candidate must pass two of three exit stream checks to count as working. Recent scores weigh bootstrap time, latency and prior failures. A failed refresh preserves the local ranking.

To schedule maintenance on a headless machine, run `duru-vpn bridges --daily --config /path/to/config.toml` from your scheduler. The open-app scheduler runs while the app process is available and catches up on the next launch. Fresh bridge availability depends on what the official feed returns. Optional Onionoo candidates are public Tor relays and are labeled separately.

## Privacy and dashboard settings

**Graph Rotation** under Personalization advances every 20 seconds on the visible dashboard. It starts off. Loss only participates after a manual test. Bypass and a paused connection suspend rotation.

**DNS Service** defaults to virtual DNS. Quad9, Cloudflare, OpenDNS, AdGuard and a custom IPv4 address use DNS over TCP through the tunnel. The resolver must accept TCP port 53. Android Private DNS and applications with their own encrypted DNS can select a different resolver. The exit-to-resolver hop uses plain DNS. A legacy `tun.dns = "direct"` setting is ignored while **IP Leak Protection** is on (virtual DNS is used instead) because direct UDP DNS bypasses the tunnel.

**IP Leak Protection** is on by default. Android prevents apps from requesting a physical network outside the VPN unless compatibility mode is enabled. Both IPv4 and IPv6 default routes remain in place; when Android Private DNS is set to a hostname the app shows a warning and a shortcut to Private DNS settings because Android lets that resolver take precedence over the VPN resolver. Linux guards DNS and IPv6 with nftables even if the broader kill switch is off. Windows keeps `strict_route` (WFP DNS/IPv6 leak rules) enabled whenever either the kill switch or IP leak protection is on; a firewall setup failure fails closed instead of retrying unprotected. Explicit exclusions still apply. Desktop routing settings require System Tunnel.

**Bypass** keeps saved selections when switched off. Android app selections apply to entire packages. Optional Bypass Suggestions use recent foreground usage, require Android usage access and never select an app automatically. The ranked list stays on the device. Linux supports LAN and address exclusions.

**Bypass → Services** on Android 10+ sends web TCP traffic on ports 80 and 443 for selected domains and subdomains directly, exposing your IP and DNS queries for those names. This requires Auto DNS, Bypass selected mode and Android lockdown off. Reconnect after changing lockdown. The service list uses names from virtual DNS, so shared IPs, QUIC and names hidden by encrypted DNS do not independently trigger an exclusion. Some sites depend on other domains. The dashboard counts packets at the TUN, including these service requests. Whole-app exclusions skip the TUN entirely.

## Pair & Share (local proxy sharing)

**Settings → Sharing → Pair & Share** shares the active VPN connection with nearby devices on the same Wi-Fi, hotspot or USB tethering network. It is off by default. Enabling it generates a 16-character pairing code (80 bits) and opens one LAN port (default `19051`) that accepts both **HTTP** (`CONNECT` and plain HTTP) and **SOCKS5** proxy clients. The panel shows a QR code plus copyable proxy links, the local address and port, username, pairing code, and the number of active shared connections. Devices can select among available Wi-Fi, hotspot, Ethernet and USB-tethering addresses. **New pairing code** rotates the secret immediately; connected devices must re-enter the new code.

How it works:

- One TCP port autodetects SOCKS5 (`0x05`) or HTTP on the first byte. Every session must authenticate: SOCKS5 uses RFC 1929 username/password; HTTP uses `Proxy-Authorization: Basic`.
- Authenticated requests are relayed through the engine's loopback SOCKS listener (`127.0.0.1:<socks port>`), so shared devices use the active route (Aether, Proton, Tor and chains all work) and never get a direct fallback if the tunnel is unavailable.
- Plain HTTP proxy requests are rewritten to origin-form requests with `Connection: close`; proxy headers are stripped. HTTPS and arbitrary TCP use `CONNECT`.
- Loopback, private (`10/8`, `172.16/12`, `192.168/16`), link-local, CGNAT, multicast, documentation and other non-public destinations are blocked before connecting to upstream. Single-label, `.local` and `.localhost` hostnames are rejected too.
- Up to 64 concurrent sessions are allowed. Handshakes time out after 15 seconds. Credentials are compared in constant time.
- Pair & Share starts and stops with the VPN. Changing only Pair & Share settings (toggle, port, pairing code) updates the LAN listener without restarting the VPN. The **Proxy port** field can use any port from 1024 to 65535 and is saved in `[share] port`; the pairing code is stored in `[share] password` in the private config file.
- On Android the app already has local-network access at target SDK 36 (`INTERNET` grants it implicitly); Android 17's `ACCESS_LOCAL_NETWORK` runtime permission is not needed until the app targets SDK 37. Sharing requires the app process to remain alive, which the foreground VPN service provides.

Security notes: the local proxy protocol itself is not encrypted between the sharing phone and nearby devices, and HTTP Basic / SOCKS5 credentials cross the local network inside the proxy handshake. Use Pair & Share only on trusted Wi-Fi or a hotspot you control, and rotate the pairing code when someone should lose access. Anyone with the QR code or pairing code can use your VPN while sharing is on. The proxied client can see the destination it requests; the sharing device does not inspect or log destinations (hostnames are forwarded to the VPN exit and target logging stays off unless `log.log_targets` is enabled).

Pause gates tunneled traffic (Android TUN, desktop System Tunnel) while the engine stays warm; on Android, an explicit local proxy client such as Pair & Share stays outside that packet gate, just like the loopback SOCKS listener. Disconnect the VPN or turn Pair & Share off to stop sharing immediately.

## Android

The Android build produces one signed APK per standard ABI — `duru-vpn-0.9.7-arm64-v8a.apk` (most phones), `duru-vpn-0.9.7-armeabi-v7a.apk` (32-bit ARM), `duru-vpn-0.9.7-x86_64.apk` (Intel/AMD Chromebooks and emulators) — plus `duru-vpn-0.9.7-universal.apk` containing all three (Android 8.0 / API 26 or newer). Verify the APK with the `SHA256SUMS` file from the same GitHub release. The x86_64 APK has no Conjure bridge transport because Tor Browser publishes no Conjure binary for that ABI; Conjure bridges are simply unavailable there and every other engine is bundled.

Install it over ADB or by opening the APK on the phone and allowing installs from the file manager:

```sh
adb install -r release/duru-vpn-0.9.7-arm64-v8a.apk
```

Open Duru VPN and press **Connect**. Android asks for VPN permission (and notification permission on Android 13+). The compact Android notification shows the route, connection status, elapsed time and VPN traffic rates. Expand it for **Pause**, **Pause 5 min** and **Disconnect**. During a pause, use **Resume** to continue early. The chart and notification measure IP packets at the VPN interface, excluding bypassed traffic, packets discarded during pause and outer tunnel overhead. Their sampling intervals can differ. Pressing **Disconnect** tears the VPN down before stopping the engine, and the service begins teardown immediately instead of waiting for a lifecycle callback. If the engine dies or is stopped, the app removes the VPN, and while Tor is not ready the tunnel has no working route, so traffic fails closed rather than leaking.

How it works on Android:

- **In-process engine.** The app can't execute a separate `duru-vpn` binary from its data directory, so the same Rust engine is linked into the app as a library (`duru_vpn` + `duru_vpn_ui_lib`) and started on Tauri's Tokio runtime. Configuration, status and Tor state live under the app's config/data directories; the engine runs with `[tun] enabled = false` because system routing is the `VpnService`'s job.
- **VPN tunnel.** A Kotlin `VpnService` (`DuruVpnService`) builds a TUN interface with IPv4 and IPv6 default routes, default fake-IP DNS (`10.111.222.2`), MTU 1500, and passes its file descriptor to the embedded `tun2proxy` through the `Tun2proxy` JNI wrapper. The adapter forwards TCP streams to the local SOCKS5 listener (`socks.listen`), which routes them through the selected engine or chain. In virtual DNS mode, the resolver maps hostnames to addresses in `198.18.0.0/15` and passes the original hostnames to the proxy for resolution.
- **Bypass for Tor itself.** The app calls `addDisallowedApplication(packageName)` on the VPN builder, so Duru VPN's own sockets, including Arti's relay/bridge connections and the tun2proxy-to-SOCKS loopback, are outside the tunnel. All other apps are captured.
- **App Bypass (per-app split tunneling).** In **Settings → Bypass → Apps**, choose **Bypass selected** to keep chosen apps on the normal connection, or **Only selected** to route only chosen apps through Tor. The picker lists installed apps with their icons, labels and package IDs, supports search, system-app filtering, select-all/clear, refresh, and manual package entry for hidden apps. Duru VPN is always excluded from the tunnel; packages uninstalled after selection are skipped safely instead of failing the connection. Selections are stored in `[tun] bypass_apps` and `bypass_mode`.
- **Internet Kill Switch.** Android enforces blocking before and after the tunnel exists. Open Android VPN settings from the panel, choose Duru VPN, then enable Always-on VPN and Block connections without VPN. Android 10+ reports lockdown to the running VPN service. Without lockdown, traffic can go directly when the VPN stops. Blocking can also deny bypassed apps internet access and may require a manual connection after reboot.
- **Bridges.** The built-in obfs4/Snowflake lines, custom bridge lines, probing/ranking and auto/manual modes work the same as on desktop. `lyrebird` (obfs4, WebTunnel, Snowflake, meek_lite) and `conjure` ship inside the APK as `libLyrebird.so` / `libConjure.so`, extracted from the official Tor Browser for Android 16.0.4 APK (`packaging/android/pt-provenance.md` has URLs and SHA-256 hashes). They are stored as native libraries so Android extracts them to `nativeLibraryDir`, the only app-owned location where executables may run.
- **Aether engine.** Selecting `Aether` in Settings ships the Aether engine inside the APK as `libaether.so` alongside `libc++_shared.so`. It is spawned from `nativeLibraryDir` with its state under the app's data directory, exactly like the desktop sidecar, so `Aether`, `Aether → Tor` and `Tor → Aether` work on Android with the same `VpnService` + tun2proxy tunnel. The app is excluded from the VPN, so the engine's own sockets go straight out; every other app is captured. Build it with `packaging/aether/build-engine.sh android` before packaging.

Building the Android release requires JDK 17, Android SDK platform 36 with build-tools, NDK r27c (`27.2.12479018`), the Rust targets `aarch64-linux-android`, `armv7-linux-androideabi` and `x86_64-linux-android`, and the Tauri CLI from `ui/node_modules`. Select the ABI with `DURU_ANDROID_ABI` (`arm64-v8a` default, `armeabi-v7a`, `x86_64`, or `universal` for the packaging step after building every engine per ABI):

```sh
export JAVA_HOME=/path/to/jdk-17
export ANDROID_HOME=/path/to/android-sdk
export NDK_HOME=$ANDROID_HOME/ndk/27.2.12479018
export DURU_VPN_KEYSTORE=/path/to/duru-vpn-release.keystore
export DURU_VPN_KEYSTORE_PASSWORD=...
export DURU_VPN_KEY_ALIAS=duru-vpn
export DURU_VPN_KEY_PASSWORD=...
for abi in arm64-v8a armeabi-v7a x86_64; do
  DURU_ANDROID_ABI=$abi packaging/aether/build-engine.sh android   # needs cargo-ndk
  DURU_ANDROID_ABI=$abi packaging/psiphon/build-engine.sh android  # needs Go 1.26.10 and the NDK
  DURU_ANDROID_ABI=$abi packaging/android/fetch-pt.sh              # lyrebird/conjure from Tor Browser
done
DURU_ANDROID_ABI=universal packaging/android/build-release.sh
```

The Tauri Android project lives in `ui/src-tauri/gen/android` (generated by `tauri android init` and checked in with the VPN service, permissions and packaging settings). The script rebuilds the selected APK, verifies it contains exactly the requested ABIs with every required engine, aligns it for 16 KiB pages with `zipalign -P 16`, signs it with APK Signature Scheme v2/v3 via `apksigner`, writes it to `release/` and updates `release/SHA256SUMS`. On the 64-bit ABIs the Rust library, the bundled PT executables and `libaether.so` are linked for 16 KiB page devices, and `android.packagingOptions.jniLibs.useLegacyPackaging = true` keeps them in `nativeLibraryDir`. `gen/android/app/src/main/AndroidManifest.xml` declares the `VpnService` with `BIND_VPN_SERVICE`, `foregroundServiceType="specialUse"` and `PROPERTY_SPECIAL_USE_FGS_SUBTYPE`.

Android limitations at this stage: no Conjure bridges on x86_64 (no upstream binary); TCP only (UDP other than DNS and ICMP are dropped, like desktop TUN mode); the app does not survive Android's "force stop" or battery-optimisation kills of the engine (the VPN is then torn down).

## Linux packages (Arch, Debian/Ubuntu, Fedora/RHEL)

All three Linux packages ship the same `/usr` tree from the shared staging in `packaging/linux/common.sh`. `packaging/arch/build-release.sh` assembles an installable pacman package from the release binaries into `release/`:

```sh
packaging/psiphon/build-engine.sh host    # Go 1.26.10
packaging/arch/build-release.sh
sudo pacman -U release/duru-vpn-0.9.7-3-x86_64.pkg.tar.zst
packaging/deb/build-release.sh   # needs dpkg-deb
sudo apt install ./release/duru-vpn_0.9.7-3_amd64.deb
packaging/rpm/build-release.sh   # needs rpmbuild
sudo dnf install ./release/duru-vpn-0.9.7-3.x86_64.rpm
```

The package includes the Aether and Psiphon sidecars in `/usr/lib/duru-vpn` with their license texts. Increment `PKGREL` when shipping another package for the same application version.

Releases are built by GitHub Actions (`.github/workflows/release.yml`): the `linux` job builds the core, the host Aether and Psiphon engines, the desktop app and the Arch, Debian and RPM packages on Ubuntu 24.04; the `android` job runs once per ABI (`arm64-v8a`, `armeabi-v7a`, `x86_64`, `universal`), sets up JDK 17, the Android SDK/NDK and `cargo-ndk`, rebuilds the Aether and Psiphon sidecars per ABI, and builds and signs each APK using the `DURU_VPN_KEYSTORE_BASE64`, `DURU_VPN_KEYSTORE_PASSWORD`, `DURU_VPN_KEY_ALIAS` and `DURU_VPN_KEY_PASSWORD` repository secrets; and the `release` job refuses to publish unless every APK and Linux package is present, then attaches them plus `SHA256SUMS` to the GitHub Release. Run it from the Actions tab (or push a `v*` tag); a manual run publishes `v<version>-<PKGREL>` (currently `v0.9.7-3`). The Windows ZIP is attached afterwards by the `windows` and `publish-windows` workflows.

It installs `duru-vpn-ui` with a desktop launcher (search for *Duru VPN*), hicolor icons, documentation, the `duru-vpn` CLI and the `lyrebird` pluggable-transport client under `/usr/lib/duru-vpn/pt/` so bridge support works without extra packages. No system configuration is shipped: on first launch the app creates `~/.config/duru-vpn/config.toml`, so the app itself runs as your user without root.

The package's install script grants `/usr/bin/duru-vpn` the `cap_net_admin` file capability (via `setcap`) so TUN mode works from the desktop app without a root password; it is re-applied on every upgrade. The engine clears stale TUN state at startup, and `duru-vpn recover` removes leftovers manually. `nftables` and `iproute2` are declared as dependencies.

| Package | Contents |
| --- | --- |
| `release/duru-vpn-<version>-<rel>-x86_64.pkg.tar.zst` | the pacman package |
| `release/duru-vpn_<version>-<rel>_amd64.deb` | the Debian/Ubuntu package |
| `release/duru-vpn-<version>-<rel>.x86_64.rpm` | the Fedora/RHEL package |
| `release/SHA256SUMS` | checksums |

The binaries are built for the current Arch `x86_64` package set and link against `gtk3`, `webkit2gtk-4.1`, `libsoup3`, `glib2`, `cairo`, `gdk-pixbuf2`, `dbus`, `openssl`, `sqlite`, `xz`, `glibc` and `libgcc`.

## Windows

Windows ships an Inno Setup installer (`DuruVPN-<version>-Setup.exe`, built by `packaging/windows/build-installer.ps1` from the same staged payload) and a portable ZIP (`duru-vpn-<version>-<rel>-windows-x64.zip`), each unsigned for now with its own `.sha256` file, so SmartScreen may warn on first run — verify the checksum against the release first. The installer defaults to Program Files with Desktop and Start Menu shortcuts and administrator approval, offers a per-user install with no administrator prompt on its first page, upgrades in place keeping settings, and uninstalls cleanly (settings are kept unless the user explicitly answers yes to removing them). Code signing (an OV/EV certificate or Microsoft Trusted Signing, applied to the UI, engine and installer in CI) is the planned fix for the SmartScreen warning. Both forms have full desktop parity with Linux: every engine is bundled next to `duru-vpn.exe` — Aether (`aether.exe`), Psiphon (`duru-vpn-psiphon.exe`), Lantern (`lantern.exe`), Xray and sing-box for subscriptions, `lyrebird.exe` for Tor bridges (obfs4/WebTunnel/Snowflake/meek_lite, unmodified from the Tor Browser 16.0.4 expert bundle) and `wintun.dll` (Wintun 0.14.1) for the System Tunnel — each with its `LICENSE.*` file. Keep the extracted files together and launch `duru-vpn-ui.exe` (WebView2 required).

| Engine | Windows | Linux | Android |
| --- | --- | --- | --- |
| Tor (Arti) + bridges | yes (lyrebird.exe) | yes (lyrebird) | yes (libLyrebird.so) |
| Aether / Psiphon / Proton VPN | yes | yes | yes |
| Subscriptions (Xray/sing-box) | yes | yes | yes |
| Lantern (experimental) | yes | yes | yes |
| Custom chains | yes | yes | yes |
| System Tunnel | Wintun via sing-box | TUN + nftables | VpnService |
| Pause / tray / bypass | Pause, tray, per-process | Pause, LAN/CIDR | Pause, per-app |

- **System Tunnel.** Enable it in Settings for device-wide routing. Duru VPN starts sing-box with a TUN inbound on a Wintun adapter, so Windows shows a UAC administrator prompt when the tunnel starts; declining keeps local proxy mode (SOCKS5 at `127.0.0.1:19050`). The adapter and routes are removed on disconnect. The first connection may also trigger a Windows Defender Firewall prompt for `duru-vpn.exe` or a bundled engine — allow it, or engines cannot reach their servers.
- **Pause and tray.** Pause blocks tunneled traffic while the session and engine stay warm; Resume reconnects quickly on the same route. Closing the window keeps Duru VPN in the system tray, where Pause/Resume, Disconnect and Quit live.
- **Per-process bypass.** Settings → Bypass excludes chosen processes from the System Tunnel; excluded processes use the normal connection and can reveal your IP.
- **No console window.** The UI and the engine are GUI-subsystem binaries (CI asserts the PE subsystem of both), every sidecar is spawned with `CREATE_NO_WINDOW`, and pluggable-transport helpers inherit a hidden console instead of opening their own. Engine logs go to `<data_dir>/logs/engine.log` (rotated at 5 MiB) and the in-app Logs page; CLI subcommands re-attach to their launching terminal and `DURU_VPN_CONSOLE=1` keeps a visible console for debugging.
- **Building the ZIP and installer.** `.github/workflows/windows.yml` builds the core and UI, the Aether and Psiphon sidecars (`packaging/aether/build-engine.sh windows`, `packaging/psiphon/build-engine.sh windows`), then `packaging/windows/package.ps1` fetches Xray, sing-box, Wintun and lyrebird (`packaging/pt/build-windows.ps1`), builds Lantern, smoke-tests every bundled binary plus a sing-box TUN `check`, and writes the ZIP; `packaging/windows/build-installer.ps1` then compiles `packaging/windows/installer.iss` with a pinned, SHA-256-verified Inno Setup (the windows-2025 runner image ships neither Inno Setup nor NSIS). `publish-windows.yml` verifies the expected entries and attaches both files with their SHA256 checksums to a release.

## How it works

```
apps -> SOCKS5 (Duru VPN) -> Arti -> Tor network -> exit -> target
apps -> TUN duru0 -> tun2proxy -> SOCKS5 (Duru VPN) -> ...
```

- The SOCKS5 front-end receives hostnames, not just IPs, so the exit performs DNS resolution. No DNS leak.
- With `connect_mode = "optimistic"`, the app's local TCP handshake completes immediately; the Tor stream is established while the app's first bytes wait in the kernel buffer. With `"strict"`, the SOCKS reply waits for the exit's confirmation.
- `lanes` controls how many isolated circuit pools are used (default 4). One lane shares circuits and benefits from Arti's preemptive circuits; two or more lanes spread destinations across exits for throughput and failure isolation. Prewarming builds one circuit per lane in parallel, and `connect_attempts` starts staggered parallel attempts across lanes so a single slow circuit does not delay every connection.

## Configuration

See [`examples/duru-vpn.toml`](../examples/duru-vpn.toml). Notable options:

| Option | Meaning |
| --- | --- |
| `tor.lanes` | Isolated circuit pools (1–16) |
| `tor.connect_mode` | `optimistic` or `strict` |
| `tor.exit_country` | Prefer exits from an ISO 3166-1 alpha-2 country (e.g. `NL`) |
| `tor.connect_timeout_s` | Per-attempt stream timeout |
| `tor.connect_attempts` | Failover attempts across lanes |
| `tor.prewarm` | Build one circuit per lane at startup |
| `socks.password_file` | Require SOCKS username/password auth |
| `share.enabled` | Pair & Share: open the authenticated LAN HTTP/SOCKS5 proxy while connected |
| `share.port` | Pair & Share LAN port (default 19051, differs from `socks.listen`) |
| `share.username` / `share.password` | Pair & Share credentials; the app generates the pairing code |
| `log.log_targets` | Log destination hostnames (off by default) |
| `tun.enabled` | Route the system's TCP traffic through a TUN device |
| `tun.kill_switch` | Fail-closed nftables kill switch (default on) |
| `tun.name` / `tun.mtu` | TUN interface name (`duru0`) and MTU |
| `tun.dns` | `virtual` (fake-IP, default), `over-tcp` or `direct` |
| `tun.virtual_dns_pool` | Fake-IP pool for `dns = "virtual"` (`198.18.0.0/15`) |
| `tun.bypass_lan` | Route private/LAN ranges directly and allow DHCP |
| `tun.bypass` | Extra IPs/CIDRs that bypass the tunnel |
| `tun.bypass_mode` | Android split tunneling: `exclude` (selected apps bypass the VPN) or `only` (only selected apps use the VPN) |
| `tun.bypass_apps` | Android package IDs selected in App Bypass (up to 512) |
| `bridges.enabled` | Connect to Tor through bridges |
| `bridges.mode` | `auto` (probe + rank) or `manual` (use `bridges.selected`) |
| `bridges.selected` | Exact bridge line used in manual mode |
| `bridges.include_builtin` | Include Tor Browser's built-in obfs4/Snowflake lines |
| `bridges.auto_update` | Fetch fresh Moat/BridgeDB + Onionoo bridges in the background (default on) |
| `bridges.monitor` | Background health checks and automatic re-ranking (default on) |
| `bridges.fetch_relays` | Add fresh Onionoo relays as fallback vanilla bridges |
| `bridges.update_interval_s` | Fresh feed refresh interval (default 86400 s) |
| `bridges.monitor_interval_s` | Background re-check interval (default 1200 s) |
| `bridges.max_fresh` | Maximum fresh lines kept in the list (default 24) |
| `bridges.top_n` | Best bridges used by `auto` mode (default 3) |
| `bridges.startup_probe_limit` | Bounded startup probes (default 0 = background only) |
| `bridges.fetch_country` | Moat country override, e.g. `IR` (empty = auto-detected, then IR fallback) |
| `bridges.pt_paths` | Per-transport PT binary overrides (`obfs4 = "/usr/bin/lyrebird"`) |
| `bridges.probe_timeout_s` | Bootstrap budget per probe (default 90) |
| `tor.bridges` | Custom bridge lines (list of strings) |

## Tor and Linux TUN limitations

- Tor carries TCP streams. UDP support depends on the selected engine. The UDP loss check requires an Aether or Proton exit.
- In Linux TUN mode, IPv6 is blocked (fail fast); use the SOCKS front-end for IPv6-capable applications.
- Tor latency and throughput are what they are; this is not a WireGuard replacement.
- Many sites block Tor exits.
- An open TCP stream cannot migrate to a new circuit if its circuit dies.
- Bridges are chosen by probing through the current network, with a fresh Moat/BridgeDB feed and a background monitor keeping scores up to date. A bridge that worked may stop working later; it is re-checked by the monitor or on demand (`--probe`, or **Probe bridges** in the UI). WebTunnel lines fetched from Moat are used automatically; Snowflake bridges depend on available volunteer proxies and may take longer than obfs4 to bootstrap.

## Custom chains and Proton VPN

Open **Settings → Connection Mode → Chain**. Select two or three distinct engines in entry-to-exit order. For WARP followed by Proton VPN, choose **Aether → Proton VPN**. Choose **Connect as guest**, approve a sign-in code, or use a manual profile. For manual setup, generate a full-tunnel WireGuard profile for the desired server under Downloads in your [Proton VPN account](https://account.protonvpn.com/). Import the .conf file in Settings. Duru VPN applies the route once the required profiles are present. For a single hop select **Proton VPN**.

Manual configuration uses the exported WireGuard key. Duru VPN stores the imported file with mode 0600 under the data directory as proton.conf or replaces the file at the configured path. The private key reaches the bundled Aether executable through stdin. Use a trusted executable and keep the exported file private. To switch servers, import another profile. The importer accepts one peer, a numeric endpoint, IPv4 /32, an optional IPv6 /128, IPv4 DNS and a default IPv4 route. Shell hooks and split routes are rejected.

For CLI use, build the matching sidecar with packaging/aether/build-engine.sh host and set the profile and binary paths.

```toml
[engine]
backend = "chain"
chain = ["aether", "proton"]
aether_mode = "aether"
aether_protocol = "masque"
proton_profile = "/absolute/path/to/proton.conf"
aether_binary = "/absolute/path/to/target/aether/release/aether"
```

WireGuard needs UDP. Place Proton first or immediately after Aether. The carrier uses SOCKS5 UDP ASSOCIATE. A failed association stops the chain. Downstream Aether requires MASQUE over HTTP/2. Place Tor first for bridge support. Psiphon uses the built-in list unless a custom profile is installed. Linux supports system tunneling for standalone Proton and Aether → Proton. Other custom chains expose a loopback SOCKS proxy on Linux. Android attaches the VPN service after startup. Dashboard counters include all traffic on the reported interface or device.

Lantern can be any chain hop, for example `chain = ["lantern", "tor"]` or `chain = ["subscription", "lantern"]`. As the entry hop, the next engine dials through Lantern's SOCKS inbound. As a later hop, Radiance dials its servers through the previous engine's SOCKS listener. A chain hop shares the standalone Lantern profile and cached configuration. Proton cannot follow Lantern, because a Lantern hop cannot carry WireGuard UDP; place Proton first or directly after Aether. Subscription nodes with TUIC or Hysteria2 still belong first. On Linux, Lantern chains use the local proxy; on Windows they work behind the System Tunnel, and on Android behind the VPN service. A Lantern hop gets its full first-run bootstrap budget during chain startup.

## Monitoring and bypass

The dashboard samples established TCP connections on the local proxy. Short streams between polls can be missed. Daily totals in the webview combine observed traffic while connected across monitored interfaces. Older Android history may include device totals. Android measures tunnel traffic across transports. Linux monitors the active TUN by default when configured and lets you select another interface. The live chart uses elapsed time, breaks lines across long gaps and shows up to 60 seconds of samples. Drag across the chart or use the arrow keys to inspect a reading. Transport labels follow the operating system. Duru VPN runs one route at a time.

The optional download test retrieves 1 MB from speed.cloudflare.com through SOCKS. The UDP loss check sends ten DNS queries for example.com through the local UDP relay to 1.1.1.1. Missing replies can also reflect DNS filtering. Both tests run on request.

Settings → Bypass accepts one Android package ID per line on Android, IP addresses and CIDRs for the Linux system tunnel, or process names for the Windows System Tunnel. Excluded connections use the regular network. Run the statistics tests with Node 24 using `node --test ui/tests/*.mjs`.


## Experimental Lantern

Build the [Radiance](https://github.com/getlantern/radiance/tree/ea33a3b5de1f) adapter with `packaging/lantern/build.sh host` (Go 1.26.12); `packaging/lantern/build.sh windows` cross-compiles `lantern.exe`, and Android packaging builds the same pinned revision with the NDK. Release packages bundle the core on Android, Linux and Windows. The `novpn` build exposes a loopback proxy to Duru. Select **Lantern** explicitly in Connection Mode, or place it in a custom chain as the entry or exit hop. It works in local proxy mode, behind the Windows System Tunnel and behind the Android VPN service; on Linux it requires local proxy mode because its sockets cannot bypass the kill switch. Auto races Lantern only after its Smart Location profile is cached from an earlier standalone or chain connection; a cold first run fetches its configuration for minutes and is skipped in the race instead of slowing every other candidate. As a later chain hop, Radiance's server traffic dials through the previous engine, while its kindling control plane keeps its own circumvention transports. The adapter requests Smart Location without an account and disables optional telemetry. Lantern receives your IP and a persistent installation identifier. Service availability and quotas are provider-controlled.

The first Lantern connection creates an anonymous user and fetches its configuration through Lantern's transports before the proxy opens; on a filtered network that can take several minutes, so Duru waits up to 15 minutes (Disconnect cancels immediately) and shows bootstrap progress. Later connections reuse the cached configuration and start in seconds. Core log lines appear in the Duru log, and a startup failure quotes the core's last message.

## Personal servers

Run `packaging/proxies/fetch.sh host` for Linux development. Release packages include [Xray-core 26.11.9](https://github.com/XTLS/Xray-core/releases/tag/v26.11.9) and [sing-box 1.14.10](https://github.com/SagerNet/sing-box/releases/tag/v1.14.10). The build script pins the source and artifact hashes. Android builds sing-box from source for 16 KiB page support.

Choose **Settings → Connection Mode → Subscriptions**. Paste a trusted HTTPS URL, share links, a Base64 list or outbound JSON, or choose a file. Confirm with **Add & use automatically**. Xray handles compatible share links by default. Duru uses sing-box for links requiring it and follows the schema of each JSON outbound. Existing libraries appear together. The first edit saves the combined library separately. Legacy files remain for older chain configurations. Refresh is manual and uses HTTPS without redirects. A failed refresh leaves the previous list in place. Credentials and URLs are stored unencrypted in owner-only files in the data directory. Removing a list does not terminate an already running session. Disconnect first.

- Common link formats include VLESS, VMess, Trojan and Shadowsocks. WebSocket, gRPC, HTTPUpgrade and TLS/Reality parameters are supported. XHTTP requires Xray. TUIC, Hysteria2 and AnyTLS require sing-box. Place UDP-only transports first in chains.
- Use matching native outbound JSON for advanced options. Duru VPN owns the listener, routing and upstream SOCKS detour. Inbound definitions, plugins, unsafe TLS flags and unsupported protocols are excluded. Check skipped counts. Only use sources you trust.
- Open a library to check all supported entries across its lists. While visible, it tests up to three at a time and starts a new round after 30 seconds. Ping is a tunneled HTTP HEAD round trip. Latency uses HTTPS HEAD including TLS verification. Both prefer example.com and try speed.cloudflare.com over HTTPS if the first check fails or stalls for 900 ms. The server sees a connection from the device or its current route. Only import trusted lists.
- Tap a row to select it manually. **Follow connection mode** uses automatic ranking in global Auto and the selected server in explicit modes. **Automatic** also ranks servers in explicit modes. It weights HTTPS latency, ping, variation and previous failures, using samples from the last five minutes. If there is no success from the last minute, startup interleaves subscriptions and tests up to twelve candidates, three at a time. It keeps completed measurements when the ten-second budget or the 1.1-second comparison window after the first success expires. A full live round gives broader coverage. Auto tries up to four candidates. Chain startup measurements are stored separately from direct server checks.
- The initial readiness check sends an HTTP HEAD request to example.com through the selected server. Optional failover tries up to three additional servers in the same list. The last working candidate is preferred for a day in manual fallback mode. Three periodic checks failing on both origins trigger another attempt if candidates remain. Linux system TUN keeps its forwarder in place during this switch. This cannot restore connectivity during total network isolation.

## Accounts, updates and support

**Proton guest access** is experimental. In Connection Mode choose Proton or an eligible chain and tap **Connect as guest**. Duru VPN asks Proton for a credentialless session, checks VPN permissions and selects an eligible free server using current load, measured performance and recent failures. When every hop is configured the app saves settings and starts the route. Use Refresh servers to select another exit. Select Proton first or directly after Aether. Linux system TUN has narrower chain support.

The reference is [usque-app at f0358c56](https://github.com/GeorgeXie2333/usque-app/tree/f0358c5638929e7ad76565fcbdf3a38270498bda/crates/usque-transport/src/proton_vpn). Guest enrollment uses the Android VPN client identity and device frame that Proton's credentialless flow accepts (`android-vpn@5.20.74.0+apk`), and device sign-in forks a session under the Android TV client identity (`android_tv-vpn@5.22.38.0+apk`). Proton may still decline third-party requests or require verification; use device sign-in or a manual WireGuard export in that case. The in-tunnel control agent uses mutual TLS with the [public VPN roots](../third_party/aether/aether/src/proton-ca.pem) from that project ([MIT notice](../third_party/aether/aether/src/proton-ca.LICENSE)). Only an authorized agent session opens the local listener for these generated profiles. On certificate expiry, select a server again from the saved session.

Proton device sign-in is experimental. Approve your own code at Proton, return to Duru VPN and request the list of active servers available on your plan. **Automatic** refreshes and ranks eligible servers. You can also pin a server from the list. Selecting a server requests a session certificate and writes a local WireGuard profile that lasts until certificate expiry or removal. The session (tokens, refresh token and profile seed) is stored in an owner-only file under the app data directory and restored on the next launch, so you stay signed in across app restarts until you press **Sign out and remove session profile** (which revokes the session with Proton and deletes the profile). Disconnect before signing out. Manual WireGuard imports remain available if the provider declines third-party device sign-in.

**Proton server updates** use the current SOCKS connection, including remote DNS. Opening the picker while signed in and connected refreshes directories older than 15 minutes, following the [Proton Android load refresh interval](https://github.com/ProtonVPN/android-app/blob/c27fe28ca9218b251dd3940a3cafaf58bc9b0ab8/app/src/main/java/com/protonvpn/android/ui/home/ServerListUpdater.kt). If disconnected, Duru VPN first checks direct TLS reachability unless proxy-only mode or a pinned Tor bridge is in effect. If a proxy is needed, it tries the configured engine or the chain before Proton. Auto and Proton without a preceding hop can try temporary Psiphon and Aether listeners. These run on isolated loopback ports for the request and install no system routes. A failed directory request preserves the saved list. If the directory arrives without usable live status data, the picker keeps validated entries, shows unavailable loads as unknown and uses local history for ranking. Explicit offline flags, plan limits and manual-only restrictions still apply.

The picker combines Proton's [binary status data](https://github.com/ProtonVPN/proton-vpn-binary-status/tree/c751e8cec075498096455a7e17e0802cdec1d6b4/src/status) or inline load with local startup times, response times, transfer estimates and failures. A 32 KiB HTTPS check runs through the active account tunnel after five seconds and then every three minutes. Mbps includes request overhead. Unmeasured peers have no speed label. Local measurements expire after 24 hours. Manual-only servers stay available below eligible automatic choices.

**App Updates** checks stable GitHub Releases, shows recent release notes with a changelog timeline and downloads with live percentage and stage progress. It verifies both the GitHub asset digest and SHA256SUMS before handing off to Android or Arch Linux with polkit and pacman. Both hashes come from the same GitHub release. **Feedback** is off by default. To opt in, review the public snapshot and provide a dedicated expiring GitHub token that can create and edit issues in this repository. Prefer Issues read/write only. GitHub may restrict tokens for repositories you do not own. Never provide an administrator token. Enabling this feature creates a public issue attributed to your GitHub account and updates its body automatically. Duru VPN checks at launch, after route changes and once a minute while the app runs. It skips duplicates, groups up to eight recent snapshots, waits five minutes between uploads and backs off on errors. Overlapping windows count log categories, not distinct incidents. Only platform, version, route enums, error status and event counts are published. Raw logs, keys, subscription URLs and server addresses are excluded. The token and pending summaries are stored unencrypted in an owner-only file in the application data directory. Disable the feature to delete this file, then revoke the token on GitHub. Public issue history remains visible. **Service Access** checks public Google and Gemini pages through SOCKS without cookies. A refusal may depend on the exit, region or account and cannot always be resolved by changing routes.
