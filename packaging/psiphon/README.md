# Psiphon sidecar

Build with Go 1.26.10 from the repository root:

```bash
packaging/psiphon/build-engine.sh host
```

The build pins the official Psiphon Labs v2.0.44 source and compiles against its vendored Go dependencies. To build the CluvexStudio fork set `DURU_VPN_PSIPHON_VARIANT=cluvex`. That variant is pinned separately and keeps the same adapter interface. The script records the source revision and copies the upstream GPLv3 license beside its output. The fork contains changes to tunnel transports and QUIC behavior. The official release is the default.

For Windows use `packaging/psiphon/build-engine.sh windows`; it produces `target/psiphon/duru-vpn-psiphon.exe` (pure Go, `CGO_ENABLED=0`) for the portable ZIP.

For Android use `packaging/psiphon/build-engine.sh android` with `NDK_HOME` set to the Android NDK. It builds an arm64 PIE with 16 KiB page alignment and puts it in the packaged native library directory.

The sidecar exposes only a loopback SOCKS5 listener. It reads a trusted provider profile through stdin and writes only tunnel counts to stdout. Duru VPN stores the imported profile privately and the sidecar keeps separate server databases for different profiles. Linux TUN uses the existing Duru VPN routing mark on Psiphon sockets. Upstream DNS servers come from the system resolver configuration or the space-separated `DURU_VPN_PSIPHON_DNS` override when using TUN.

Upstream source and licensing:

- [Psiphon Labs v2.0.44](https://github.com/Psiphon-Labs/psiphon-tunnel-core/tree/97c7eb11de4e7f5ebb3cfe7ee4c823764ca6aa21)
- [CluvexStudio fork](https://github.com/CluvexStudio/psiphon-tunnel-core/tree/2956a96b56fe09b99e72a8eb4bed3e79d29e3543)
