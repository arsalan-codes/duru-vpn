# Shared maintainer-script logic for the Debian and RPM packages.
# TUN mode needs CAP_NET_ADMIN. Granting the single capability to the
# engine binary lets the desktop app start the engine as the normal user
# without a password prompt. Removal drops the capability again.
# This file is embedded verbatim into the .deb maintainer scripts and the
# .rpm scriptlets by their build scripts; keep it POSIX sh compatible.

_duru_vpn_setcap() {
    bin="/usr/bin/duru-vpn"
    if [ ! -x "$bin" ]; then
        return 0
    fi
    if ! command -v setcap >/dev/null 2>&1; then
        echo "Duru VPN: warning: setcap (libcap) not found; TUN mode needs CAP_NET_ADMIN." >&2
        echo "Duru VPN: install libcap and run: sudo setcap cap_net_admin=ep $bin" >&2
        return 0
    fi
    if setcap cap_net_admin=ep "$bin" 2>/dev/null; then
        echo "Duru VPN: granted cap_net_admin to $bin for TUN mode."
    else
        echo "Duru VPN: warning: could not grant cap_net_admin to $bin." >&2
        echo "Duru VPN: run 'sudo setcap cap_net_admin=ep $bin' to enable TUN mode." >&2
    fi
}

_duru_vpn_dropcap() {
    if command -v setcap >/dev/null 2>&1 && [ -e /usr/bin/duru-vpn ]; then
        setcap -r /usr/bin/duru-vpn 2>/dev/null || true
    fi
}
