# lyrebird (pluggable transport client)

`lyrebird` is the Tor Browser / Tor Project pluggable transport client. It
implements obfs4, WebTunnel, Snowflake, meek_lite, obfs2/obfs3 and
scramblesuit behind one binary. Duru VPN ships it unmodified from the official
Tor Browser release so bridges work out of the box:

- Source: https://dist.torproject.org/torbrowser/16.0.4/tor-expert-bundle-linux-x86_64-16.0.4.tar.gz
- Path in bundle: `tor/pluggable_transports/lyrebird`
- SHA256 of the bundle:
  `a5ac5838df392c793e98170ff86b4de01d85e9ac11a6471e5c8b6b60c83fc6c7`
  (matches `sha256sums-signed-build.txt` from the same release directory)
- License: same as Tor Browser / Tor Project (see the Tor Browser license
  files and the tor-browser-build repository).

On Windows the portable ZIP ships `lyrebird.exe` next to `duru-vpn.exe`,
extracted unmodified by `packaging/pt/build-windows.ps1` from the Windows
expert bundle of the same Tor Browser 16.0.4 release
(`tor-expert-bundle-windows-x86_64-16.0.4.tar.gz`, path in bundle
`tor/pluggable_transports/lyrebird.exe`). The script verifies the bundle
against Tor's `sha256sums-signed-build.txt` from the same release directory
and prints the verified hash so it can be pinned in the script. Upstream
publishes no standalone lyrebird Windows release asset, so the expert bundle
is the pinned source, exactly as on Linux and Android.

Duru VPN looks for PT binaries in this order:

1. `[bridges.pt_paths] <transport> = "/path/to/binary"` in the config
2. `$DURU_VPN_PT_DIR`
3. `/usr/lib/duru-vpn/pt`, `/usr/libexec/duru-vpn/pt`, `/usr/local/lib/duru-vpn/pt`
4. a `pt` directory next to the `duru-vpn` executable, `../lib/duru-vpn/pt`, or the executable's own directory (the Windows ZIP layout)
5. `PATH` (`lyrebird`, `obfs4proxy`, `snowflake-client`, `webtunnel-client`)

System `obfs4proxy` or `snowflake-client` packages also work without this
binary; Lyrebird simply covers several transports with one file.

On Windows the official binary ships unmodified as `lyrebird.exe` (same
name, same hash verification), but it is never launched directly by the
app: Arti and Aether start it through `duru-vpn pt-launch`, a hidden
subcommand of the GUI-subsystem engine that spawns the real transport
with `CREATE_NO_WINDOW` and proxies stdin/stdout/stderr, so no cmd
window ever appears. The packaging smoke test proves the managed-PT
greeting (`VERSION 1` / `CMETHODS DONE`) survives that path.
