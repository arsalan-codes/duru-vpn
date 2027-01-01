Duru VPN for Windows 10/11 x64

Recommended: run DuruVPN-<version>-Setup.exe from the GitHub release. It
installs into Program Files with Desktop and Start Menu shortcuts (or, if
you choose "Install for me only" on the first page, into your user profile
with no administrator prompt), upgrades in place keeping your settings,
and uninstalls cleanly from Windows Settings. The installer is not
code-signed yet, so SmartScreen may ask before first run; verify its
SHA256 against the published checksum first.

Portable ZIP: extract the entire ZIP into a private folder and keep all
files together; the engines (aether.exe, duru-vpn-psiphon.exe, lantern.exe,
xray.exe, sing-box.exe, and the DNS tunnel clients masterdns-client.exe,
stormdns-client.exe, dnstt-client.exe, vaydns-client.exe and soar-client.exe),
the lyrebird.exe bridge helper and wintun.dll must stay next to duru-vpn.exe.
Launch duru-vpn-ui.exe. Microsoft Edge WebView2
Runtime is required either way.

No console window opens with the app. Engine logs are in the in-app Logs
page and in <data_dir>\logs\engine.log. Developers can set
DURU_VPN_CONSOLE=1 to keep a visible console, and the duru-vpn.exe CLI
subcommands (check, status, bridges) print into their launching terminal.

Windows now has the same engines and features as Linux and Android:
Auto route selection, Tor (with obfs4/WebTunnel/Snowflake bridges via the
bundled lyrebird), Aether (Cloudflare WARP), Psiphon, Proton VPN,
Subscriptions (Xray/sing-box), experimental Lantern, and custom chains.
Lantern's first connection can take several minutes while it fetches its
configuration; later connections reuse the cached configuration.

System Tunnel (device-wide routing)
-----------------------------------
Enable System Tunnel in Settings to route all applications through the
VPN, not just proxy-aware ones. Duru VPN creates a Wintun network adapter
through sing-box, which needs administrator rights: when you press
Connect with System Tunnel on, Windows asks for administrator approval
(UAC) and the app reopens elevated and connects. The adapter and routes
are removed when you disconnect. If you decline the prompt, nothing
connects and nothing changes; the app then offers to connect without
System Tunnel (local proxy only) instead. Local proxy mode never asks
for administrator approval.

The first connection may also trigger a Windows Defender Firewall prompt
for duru-vpn.exe or one of the bundled engines. Allow access on private
(and, if you use untrusted networks, public) networks, otherwise engines
cannot reach their servers.

Pause, tray and per-process bypass
----------------------------------
Pause takes the tunnel down and traffic goes direct and unprotected while
the engine stays warm; Resume reconnects quickly on the same route. Closing the window keeps
Duru VPN running in the system tray; use the tray icon to pause, resume,
disconnect or quit. In Settings > Bypass you can exclude individual
processes (for example a game or a work app) from the System Tunnel;
excluded processes use your normal connection and can reveal your IP.

Local proxy mode
----------------
Without System Tunnel, configure your browser or application to use
SOCKS5 at 127.0.0.1:19050. For Firefox, use Network Settings > Manual
proxy configuration > SOCKS v5 and enable Proxy DNS when using SOCKS v5.
Only applications configured for this proxy use the tunnel; other traffic
stays direct.

Source and license information
https://github.com/arsalan-codes/duru-vpn
https://github.com/XTLS/Xray-core/tree/v26.11.9
https://github.com/SagerNet/sing-box/tree/v1.14.10
https://github.com/getlantern/radiance
https://github.com/Psiphon-Labs/psiphon-tunnel-core/tree/v2.0.44
https://dist.torproject.org/torbrowser/16.0.4/ (lyrebird, Tor expert bundle)
https://www.wintun.net/ (Wintun 0.14.1)
https://github.com/masterking32/MasterDnsVPN/tree/v2026.11.18.210322-7198b45
https://github.com/nullroute1970/StormDNS/tree/v2026.05.13.223445-87348df
https://github.com/net2share/dnstt/tree/v1.20260501.0
https://github.com/net2share/vaydns/tree/v0.4.1
https://github.com/getlantern/soar/tree/v0.2.6
License texts for every bundled component are in the LICENSE.* files in
this folder.
