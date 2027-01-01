<div align="center">
  <img src="site/logo.png" width="84" height="84" alt="">
  <h1>Duru VPN</h1>
  <p>One open-source client for <strong>Windows, Android and Linux</strong>.<br>Compare routes automatically, use a personal subscription or build a multi-hop connection.</p>
  <a href="https://arsalan-codes.github.io/duru-vpn/"><img alt="Download Duru VPN" src="https://img.shields.io/badge/Download-Duru%20VPN-62efd0?style=for-the-badge&amp;labelColor=102341"></a>
  <a href="https://github.com/arsalan-codes/duru-vpn/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/arsalan-codes/duru-vpn?style=for-the-badge&amp;color=1474df&amp;labelColor=102341"></a>
  <p><a href="#quick-start">Quick start</a> · <a href="#connection-modes">Connection modes</a> · <a href="docs/guide.md">Technical guide</a> · <a href="CHANGELOG.md">Changelog</a></p>
</div>

![Duru VPN dashboard and live network charts with sample traffic](docs/images/dashboard.png)

## Quick start

**[Choose a download for your device](https://arsalan-codes.github.io/duru-vpn/)** or [browse all release files on GitHub](https://github.com/arsalan-codes/duru-vpn/releases/latest).

| Platform | Which file should I use? |
| :--- | :--- |
| [Windows 10/11 · x64](docs/guide.md#windows) | Run **Setup.exe** for installation and in-place updates. For portable use, extract the entire **ZIP** and launch `duru-vpn-ui.exe`. Requires WebView2. |
| [Android 8+](docs/guide.md#android) | Install the **arm64-v8a APK** on most recent phones. Choose **Universal** if unsure. Approve the VPN request on first connection. |
| [Linux · x86_64](docs/guide.md#linux-packages-arch-debianubuntu-fedorarhel) | Install **DEB** on Debian or Ubuntu, **RPM** on Fedora or RHEL, or **pkg.tar.zst** on Arch. |

Windows builds are unsigned. Before installing, compare the file’s SHA256 with its matching `.sha256` file. Android and Linux checksums are in `SHA256SUMS`.

1. Open **Settings → Connection Mode** and choose **Auto**.
2. On desktop, enable **System Tunnel** for device-wide routing. Windows asks for administrator approval. For a local proxy, configure each app to use SOCKS5 at `127.0.0.1:19050` with proxy DNS.
3. Press **Connect**. Check the selected route and tunnel status on the dashboard.

> [!IMPORTANT]
> In local proxy mode, only configured apps use the tunnel. If you need a Tor exit, select **Tor** explicitly. Auto can choose another route.

## Connection modes

| Mode | When to use it |
| :--- | :--- |
| [Auto](docs/guide.md#automatic-route-selection) | Compare eligible routes using verified responses, startup time, latency, throughput and recent failures. |
| Subscriptions | Paste an HTTPS subscription or import a file. Duru selects **Xray** or **sing-box** per server. Compare latency, pin a server or let Auto choose. |
| [Tor](docs/guide.md#bridges) | Connect directly through Arti or use ranked bridges and custom bridge lines. |
| [Aether](docs/guide.md#aether-engine-warp-masque-wireguard) | Connect to Cloudflare WARP through MASQUE or WireGuard. |
| [Psiphon](docs/guide.md#psiphon) | Start with the bundled configuration and optionally select a region or transport. |
| [Proton VPN](docs/guide.md#custom-chains-and-proton-vpn) | Import a WireGuard profile or try experimental guest access and device sign-in. |
| Lantern · Experimental | Try Radiance Smart Location. The first connection may take several minutes. Availability and limits depend on Lantern. |
| DNS Tunnel | Last resort when only DNS still works: **MasterDNS**, **StormDNS**, **DNSTT**, **VayDNS** or **Soar** over your own delegated tunnel domain. Slower than a VPN; on Linux use Local proxy mode. |
| [Chain](docs/guide.md#custom-chains-and-proton-vpn) | Combine compatible engines in entry-to-exit order, such as **Aether → Proton VPN**. |

## Traffic and privacy

![DNS and bypass controls in light and dark themes](docs/images/privacy.png)

- **Dashboard** shows traffic, latency and packet rates. Graph Rotation cycles through charts every 20 seconds. Run a UDP loss test on supported routes.
- **[DNS and bypass](docs/guide.md#privacy-and-dashboard-settings)** let you choose a resolver and exclude supported services, apps or networks. Bypassed traffic can expose your real IP.
- **[Pair & Share](docs/guide.md#pair--share-local-proxy-sharing)** provides an authenticated HTTP or SOCKS5 proxy for nearby devices on the same local network. Keep the pairing code private.
- **[Diagnostics](docs/guide.md#accounts-updates-and-support)** are optional. Review what gets shared before enabling feedback, which can publish summaries to a public GitHub issue.

> [!WARNING]
> **Pause behaves differently by platform.** On Windows and Linux, Pause keeps the engine warm and allows direct, unprotected traffic. On Android, Pause blocks traffic routed through the VPN. Excluded apps can still connect directly.

## Development

The CLI and Tauri apps share a Rust engine. The interface uses React and TypeScript.

[Build from source](docs/guide.md#quick-start-development) · [Example configuration](examples/duru-vpn.toml) · [Report a bug](https://github.com/arsalan-codes/duru-vpn/issues) · [AGPL-3.0](LICENSE)
