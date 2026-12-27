#!/usr/bin/env bash
# Build an installable Debian/Ubuntu package (.deb) from the release
# binaries, with the same /usr tree as the Arch package:
#
#   cargo build --release
#   (cd ui && npm run build)
#   (cd ui/src-tauri && cargo build --release --features custom-protocol)
#   packaging/deb/build-release.sh
#
# Install with: sudo apt install ./release/duru-vpn_<version>-<rel>_amd64.deb
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
# shellcheck source=packaging/linux/common.sh
source "$ROOT/packaging/linux/common.sh"
ARCH=amd64
PKGFILE="$OUT/${PKGNAME}_${VERSION}-${PKGREL}_${ARCH}.deb"

command -v dpkg-deb >/dev/null || { echo "dpkg-deb is required (apt install dpkg-dev)" >&2; exit 1; }

STAGE=$(mktemp -d "${TMPDIR:-/tmp}/duru-vpn-deb.XXXXXX")
trap 'rm -rf "$STAGE"' EXIT

linux_stage_package "$STAGE"
# Debian policy: documentation and the machine-readable copyright file
# live under /usr/share/doc/<package>/.
install -Dm644 "$ROOT/LICENSE" "$STAGE/usr/share/doc/duru-vpn/copyright"
if [[ -f "$ROOT/CHANGELOG.md" ]]; then
  gzip -9cn "$ROOT/CHANGELOG.md" > "$STAGE/usr/share/doc/duru-vpn/changelog.gz"
  chmod 644 "$STAGE/usr/share/doc/duru-vpn/changelog.gz"
fi

INSTALLED_SIZE=$(find "$STAGE/usr" -type f -printf '%s\n' | awk '{ total += $1 } END { print int(total / 1024) + 1 }')

mkdir -p "$STAGE/DEBIAN"
chmod 755 "$STAGE/DEBIAN"
cat > "$STAGE/DEBIAN/control" <<EOF
Package: $PKGNAME
Version: $VERSION-$PKGREL
Section: net
Priority: optional
Architecture: $ARCH
Maintainer: Duru VPN release script <arsalan-codes@users.noreply.github.com>
Installed-Size: $INSTALLED_SIZE
Depends: libc6, libgcc-s1, libstdc++6, libcairo2, libdbus-1-3, libgdk-pixbuf-2.0-0, libglib2.0-0t64 | libglib2.0-0, libgtk-3-0t64 | libgtk-3-0, libayatana-appindicator3-1, libcap2, libcap2-bin, libsoup-3.0-0, libssl3t64 | libssl3, libsqlite3-0, libwebkit2gtk-4.1-0, liblzma5, iproute2, nftables, polkitd | policykit-1, xdg-utils
Conflicts: torbor
Replaces: torbor
Homepage: $PKG_URL
Description: $PKG_DESC
 Duru VPN is a multi-engine VPN client (Tor/Arti, Aether/WARP, Psiphon,
 Proton WireGuard, Xray, sing-box and Lantern) with automatic route
 selection, a system-wide TUN mode with kill switch, custom chains,
 subscriptions and per-process bypass.
EOF

# Maintainer scripts: grant/drop CAP_NET_ADMIN for TUN mode, mirroring
# the Arch package scriptlet.
{
  echo '#!/bin/sh'
  echo 'set -e'
  cat "$ROOT/packaging/linux/maintainer.sh"
  cat <<'EOS'
case "$1" in
  configure) _duru_vpn_setcap ;;
esac
exit 0
EOS
} > "$STAGE/DEBIAN/postinst"
{
  echo '#!/bin/sh'
  echo 'set -e'
  cat "$ROOT/packaging/linux/maintainer.sh"
  cat <<'EOS'
case "$1" in
  remove|deconfigure) _duru_vpn_dropcap ;;
esac
exit 0
EOS
} > "$STAGE/DEBIAN/prerm"
chmod 755 "$STAGE/DEBIAN/postinst" "$STAGE/DEBIAN/prerm"

mkdir -p "$OUT"
dpkg-deb --build --root-owner-group "$STAGE" "$PKGFILE" >/dev/null
linux_update_sha256sums "$OUT"

echo "built $PKGFILE ($(du -h "$PKGFILE" | cut -f1))"
dpkg-deb --info "$PKGFILE" | sed -n '1,16p'
echo
echo "install with: sudo apt install $PKGFILE"
