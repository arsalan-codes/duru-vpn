# Duru VPN

Duru VPN is an open-source VPN client for **Android and Linux**, with a portable local proxy preview for **Windows**. Let Auto compare available routes, connect to a personal server, or combine two or three engines in a chain.

[Download the latest release](https://github.com/arsalan-codes/duru-vpn/releases/latest) · [Technical guide](docs/guide.md) · [Changelog](CHANGELOG.md) · [Report a bug](https://github.com/arsalan-codes/duru-vpn/issues)

![Duru VPN dashboard showing a Proton VPN connection and live download and upload graphs with sample data](docs/images/dashboard.png)

## Get connected

| Platform | Install |
| --- | --- |
| Windows 10/11 · x64 preview | [Download the unsigned ZIP](https://github.com/arsalan-codes/duru-vpn/releases/download/v0.9.5-1/duru-vpn-0.9.5-1-windows-x64.zip) · [SHA256](https://github.com/arsalan-codes/duru-vpn/releases/download/v0.9.5-1/duru-vpn-0.9.5-1-windows-x64.zip.sha256). Extract all files and launch `duru-vpn-ui.exe` with WebView2 installed. |
| Android 8+ · ARM64 | [Download the signed APK](https://github.com/arsalan-codes/duru-vpn/releases/download/v0.9.5-1/duru-vpn-0.9.5-arm64-v8a.apk), open it and approve the VPN request on first connection. |
| Arch Linux · x86_64 | [Download the Arch package](https://github.com/arsalan-codes/duru-vpn/releases/download/v0.9.5-1/duru-vpn-0.9.5-1-x86_64.pkg.tar.zst) and install it with `sudo pacman -U ./duru-vpn-0.9.5-1-x86_64.pkg.tar.zst`. |

[Verify the Android and Linux downloads with SHA256SUMS](https://github.com/arsalan-codes/duru-vpn/releases/download/v0.9.5-1/SHA256SUMS).

Open **Settings → Connection Mode**, choose **Auto**, then tap the connection switch. Auto weighs startup time, latency, throughput and recent failures. **Choose Tor explicitly if you need a Tor exit.** Auto can use any eligible engine.

**Windows preview** supports direct Tor and Xray or sing-box subscriptions. Configure each app for SOCKS5 at `127.0.0.1:19050` and enable proxy DNS. Other traffic stays direct. System Tunnel and Kill Switch are unavailable. [Setup](packaging/windows/README.txt)

On Linux, enable **System Tunnel** for device-wide routing. In local proxy mode, configure individual apps to use SOCKS5 at `127.0.0.1:19050`.

## Choose a route

| Engine | What you can do |
| --- | --- |
| Tor (Arti) | Connect directly or use automatically ranked bridges and custom bridge lines. |
| Aether | Connect to Cloudflare WARP over MASQUE or WireGuard. |
| Psiphon | Use the bundled bootstrap list and select a region or transport. |
| Proton VPN | Import a WireGuard profile or try experimental guest access and device sign-in. |
| Subscriptions | Paste an HTTPS link from the clipboard or import a file. Duru chooses Xray or sing-box per server. Compare latency or pin a server. |
| Lantern (experimental) | Try Radiance Smart Location on Android or in local proxy mode (Linux/Windows). First connection can take several minutes while Lantern fetches its configuration. Provider limits apply. |

For a multi-hop route, select **Chain** and choose engines from entry to exit, such as **Aether → Proton VPN**. [Supported combinations](docs/guide.md#custom-chains-and-proton-vpn) depend on the platform and transport.

![Duru VPN in light and dark themes showing the DNS provider picker and service bypass controls](docs/images/privacy.png)

## Monitor and protect your connection

- **Dashboard** tracks tunnel traffic, latency and packet rates. Inspect a sample or rotate graphs every 20 seconds. Run a UDP loss test on supported routes.
- **Pause** blocks tunneled traffic on Android while keeping the session open. Resume manually or after five minutes.
- **DNS Service** offers virtual DNS, Quad9, Cloudflare, OpenDNS, AdGuard and a custom IPv4 resolver.
- **Bypass** excludes Android apps, selected web services or Linux network ranges. Direct connections can reveal your IP. [Check service requirements](docs/guide.md#privacy-and-dashboard-settings).
- **Pair & Share** shares the active VPN with nearby devices on the same Wi-Fi or hotspot through an authenticated local HTTP/SOCKS5 proxy with a QR pairing code. [Setup and security notes](docs/guide.md#pair--share-local-proxy-sharing).
- **Internet Kill Switch** uses Android’s *Always-on VPN* and *Block connections without VPN*. On Linux, nftables protects the active System Tunnel until you disconnect.

The screenshots use sample traffic. Usage-based bypass suggestions stay on the device. Optional feedback publishes diagnostic summaries to a public GitHub issue. [Review what gets shared](docs/guide.md#accounts-updates-and-support) before enabling it.

## Build and configure

The Rust core powers the CLI and the Tauri desktop and Android apps. The interface uses React and TypeScript.

[Build from source](docs/guide.md#quick-start-development) · [Example configuration](examples/duru-vpn.toml) · [AGPL-3.0 license](LICENSE)
