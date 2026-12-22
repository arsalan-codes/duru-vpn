# Duru VPN changelog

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
