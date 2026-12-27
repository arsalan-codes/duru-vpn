#!/usr/bin/env bash
# Build an installable Fedora/RHEL package (.rpm) from the release
# binaries, with the same /usr tree as the Arch package:
#
#   cargo build --release
#   (cd ui && npm run build)
#   (cd ui/src-tauri && cargo build --release --features custom-protocol)
#   packaging/rpm/build-release.sh
#
# Requires rpmbuild (Fedora: dnf install rpm-build; Debian/Ubuntu CI:
# apt install rpm). Install with:
#   sudo dnf install ./release/duru-vpn-<version>-<rel>.x86_64.rpm
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
# shellcheck source=packaging/linux/common.sh
source "$ROOT/packaging/linux/common.sh"
ARCH=x86_64
PKGFILE="$OUT/$PKGNAME-$VERSION-$PKGREL.$ARCH.rpm"

command -v rpmbuild >/dev/null || { echo "rpmbuild is required (dnf install rpm-build, or apt install rpm)" >&2; exit 1; }

STAGE=$(mktemp -d "${TMPDIR:-/tmp}/duru-vpn-rpm.XXXXXX")
trap 'rm -rf "$STAGE"' EXIT
# rpmbuild wipes its buildroot in %install, so stage beside it and
# copy the tree in from the spec instead of staging into it directly.
BUILDROOT="$STAGE/buildroot"
STAGED="$STAGE/staged"
mkdir -p "$BUILDROOT" "$STAGED" "$STAGE/rpms"

linux_stage_package "$STAGED"
# Same documentation files as the .deb so both packages ship one tree.
install -Dm644 "$ROOT/LICENSE" "$STAGED/usr/share/doc/duru-vpn/copyright"
if [[ -f "$ROOT/CHANGELOG.md" ]]; then
  gzip -9cn "$ROOT/CHANGELOG.md" > "$STAGED/usr/share/doc/duru-vpn/changelog.gz"
  chmod 644 "$STAGED/usr/share/doc/duru-vpn/changelog.gz"
fi

# The %files list is generated from the staged tree so the RPM can never
# silently miss a file the other Linux packages ship. Directories are
# listed explicitly so they are owned by the package; shared system
# directories (/usr, /usr/bin, ...) are left to the base system.
FILES_LIST="$STAGE/files.list"
(
  cd "$STAGED"
  find usr -type d \
    ! -path usr ! -path usr/bin ! -path usr/lib ! -path usr/share \
    ! -path usr/share/applications ! -path usr/share/doc \
    ! -path usr/share/icons ! -path 'usr/share/icons/hicolor' \
    ! -path 'usr/share/icons/hicolor/*/apps' \
    ! -path usr/share/licenses \
    -printf '%%dir /%p\n' | sort
  find usr \( -type f -o -type l \) -printf '/%p\n' | sort
) > "$FILES_LIST"

cat > "$STAGE/$PKGNAME.spec" <<EOF
Name:           $PKGNAME
Version:        $VERSION
Release:        $PKGREL%{?dist}
Summary:        $PKG_DESC
License:        AGPL-3.0-only AND MIT AND Apache-2.0
URL:            $PKG_URL
BuildArch:      $ARCH
# The staged tree contains prebuilt release binaries; do not let rpmbuild
# strip them or invent soname dependencies from the bundled sidecars.
%global __strip /bin/true
%global debug_package %{nil}
AutoReqProv:    no
Requires:       glibc, libgcc, libstdc++, cairo, dbus-libs, gdk-pixbuf2, glib2, gtk3, libayatana-appindicator-gtk3, libcap, libsoup3, openssl-libs, sqlite-libs, webkit2gtk4.1, xz-libs, iproute, nftables, polkit, xdg-utils
Conflicts:      torbor
Obsoletes:      torbor

%description
Duru VPN is a multi-engine VPN client (Tor/Arti, Aether/WARP, Psiphon,
Proton WireGuard, Xray, sing-box and Lantern) with automatic route
selection, a system-wide TUN mode with kill switch, custom chains,
subscriptions and per-process bypass.

%install
cp -a $STAGED/. %{buildroot}/

%post
$(cat "$ROOT/packaging/linux/maintainer.sh")
_duru_vpn_setcap

%preun
$(cat "$ROOT/packaging/linux/maintainer.sh")
if [ "\$1" -eq 0 ]; then
    _duru_vpn_dropcap
fi

%files -f $FILES_LIST
EOF

mkdir -p "$OUT"
rpmbuild -bb \
  --define "_topdir $STAGE" \
  --define "_rpmdir $STAGE/rpms" \
  --define "_build_id_links none" \
  --buildroot "$BUILDROOT" \
  "$STAGE/$PKGNAME.spec" > "$STAGE/rpmbuild.log" 2>&1 || {
    cat "$STAGE/rpmbuild.log" >&2
    exit 1
  }
BUILT=$(find "$STAGE/rpms" -name '*.rpm' | head -1)
[[ -n "$BUILT" ]] || { echo "rpmbuild produced no package" >&2; cat "$STAGE/rpmbuild.log" >&2; exit 1; }
install -m644 "$BUILT" "$PKGFILE"
linux_update_sha256sums "$OUT"

echo "built $PKGFILE ($(du -h "$PKGFILE" | cut -f1))"
if command -v rpm >/dev/null; then
  rpm -qip "$PKGFILE" | sed -n '1,14p'
fi
echo
echo "install with: sudo dnf install $PKGFILE"
