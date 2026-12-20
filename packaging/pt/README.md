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

Duru VPN looks for PT binaries in this order:

1. `[bridges.pt_paths] <transport> = "/path/to/binary"` in the config
2. `$DURU_VPN_PT_DIR`
3. `/usr/lib/duru-vpn/pt`, `/usr/libexec/duru-vpn/pt`, `/usr/local/lib/duru-vpn/pt`
4. a `pt` directory next to the `duru-vpn` executable or `../lib/duru-vpn/pt`
5. `PATH` (`lyrebird`, `obfs4proxy`, `snowflake-client`, `webtunnel-client`)

System `obfs4proxy` or `snowflake-client` packages also work without this
binary; Lyrebird simply covers several transports with one file.
