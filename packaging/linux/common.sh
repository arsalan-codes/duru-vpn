# shellcheck shell=bash
# Shared Linux package staging for the Arch, Debian and RPM packages.
#
# Sourcing this file sets ROOT, VERSION, PKGREL and the release binary
# paths, and provides:
#
#   linux_require_release_binaries   fail early with build instructions
#   linux_stage_package <dir>        install the full /usr tree into <dir>
#   linux_update_sha256sums <dir>    refresh SHA256SUMS for release files
#
# Every Linux package ships exactly the same tree: /usr/bin/duru-vpn
# (engine + CLI), /usr/bin/duru-vpn-ui (desktop app), the sidecar engines
# under /usr/lib/duru-vpn, the lyrebird pluggable-transport helper, the
# desktop entry, hicolor icons, licenses and documentation. No system
# configuration is shipped: the app creates ~/.config/duru-vpn/config.toml
# on first run, so it works without root.

LINUX_ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
ROOT=${ROOT:-$LINUX_ROOT}
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)
PKGREL=${PKGREL:-1}
PKGNAME=duru-vpn
PKG_DESC="Duru VPN multi-engine client with automatic routing, TUN mode and custom chains"
PKG_URL="https://github.com/arsalan-codes/duru-vpn"
CORE="$ROOT/target/release/duru-vpn"
GUI="$ROOT/ui/src-tauri/target/release/duru-vpn-ui"
AETHER="$ROOT/target/aether/release/aether"
PSIPHON="$ROOT/target/psiphon/duru-vpn-psiphon"
ICONS="$ROOT/ui/src-tauri/icons"
OUT=${OUT:-$ROOT/release}

linux_require_release_binaries() {
  local bin
  for bin in "$CORE" "$GUI" "$AETHER" "$PSIPHON" "$ROOT/packaging/pt/lyrebird"; do
    if [[ ! -x "$bin" ]]; then
      echo "missing $bin; build the release binaries first:" >&2
      echo "  cargo build --release" >&2
      echo "  (cd ui && npm run build) && (cd ui/src-tauri && cargo build --release --features custom-protocol)" >&2
      echo "  packaging/aether/build-engine.sh host" >&2
      echo "  packaging/psiphon/build-engine.sh host" >&2
      exit 1
    fi
  done
}

# Fetch/build the proxy sidecars, then install the complete package tree.
linux_stage_package() {
  local stage=$1 name
  chmod 755 "$stage"
  "$ROOT/packaging/proxies/fetch.sh" host
  "$ROOT/packaging/lantern/build.sh" host
  bash "$ROOT/packaging/dns/fetch.sh" host
  linux_require_release_binaries

  for name in xray sing-box lantern; do
    install -Dm755 "$ROOT/target/proxies/$name" "$stage/usr/lib/duru-vpn/$name"
    install -Dm644 "$ROOT/target/proxies/LICENSE.$name" "$stage/usr/share/licenses/duru-vpn/LICENSE.$name"
  done
  for name in masterdns-client stormdns-client dnstt-client vaydns-client soar-client; do
    install -Dm755 "$ROOT/target/dns-tunnels/$name" "$stage/usr/lib/duru-vpn/$name"
  done
  for name in masterdns stormdns dnstt vaydns soar; do
    install -Dm644 "$ROOT/target/dns-tunnels/LICENSE.$name" "$stage/usr/share/licenses/duru-vpn/LICENSE.dns-$name"
  done
  install -Dm755 "$CORE" "$stage/usr/bin/duru-vpn"
  install -Dm755 "$GUI" "$stage/usr/bin/duru-vpn-ui"
  install -Dm755 "$AETHER" "$stage/usr/lib/duru-vpn/aether"
  install -Dm755 "$PSIPHON" "$stage/usr/lib/duru-vpn/duru-vpn-psiphon"
  install -Dm644 "$ROOT/target/psiphon/LICENSE" "$stage/usr/share/licenses/duru-vpn/LICENSE.psiphon"
  install -Dm644 "$ROOT/target/psiphon/SOURCE" "$stage/usr/share/doc/duru-vpn/PSIPHON-SOURCE"
  install -Dm755 "$ROOT/packaging/pt/lyrebird" "$stage/usr/lib/duru-vpn/pt/lyrebird"
  install -Dm644 "$ROOT/packaging/pt/README.md" "$stage/usr/share/doc/duru-vpn/pt/README.md"
  install -Dm644 "$ROOT/LICENSE" "$stage/usr/share/licenses/duru-vpn/LICENSE"
  install -Dm644 "$ROOT/third_party/aether/LICENSE" "$stage/usr/share/licenses/duru-vpn/LICENSE.aether"
  mkdir -p "$stage/usr/share/licenses/duru-vpn"
  cp -a "$ROOT/third_party/aether/license-texts" "$stage/usr/share/licenses/duru-vpn/aether-license-texts"
  install -Dm644 "$ROOT/packaging/duru-vpn.desktop" "$stage/usr/share/applications/duru-vpn.desktop"
  install -Dm644 "$ROOT/README.md" "$stage/usr/share/doc/duru-vpn/README.md"

  install -Dm644 "$ICONS/32x32.png" "$stage/usr/share/icons/hicolor/32x32/apps/duru-vpn.png"
  install -Dm644 "$ROOT/packaging/duru-vpn-64.png" "$stage/usr/share/icons/hicolor/64x64/apps/duru-vpn.png"
  install -Dm644 "$ICONS/128x128.png" "$stage/usr/share/icons/hicolor/128x128/apps/duru-vpn.png"
  install -Dm644 "$ICONS/128x128@2x.png" "$stage/usr/share/icons/hicolor/256x256/apps/duru-vpn.png"
  install -Dm644 "$ICONS/icon.png" "$stage/usr/share/icons/hicolor/512x512/apps/duru-vpn.png"
}

# SHA256SUMS covers every release asset present in the output directory,
# so whichever package was built last leaves a complete checksum file.
linux_update_sha256sums() {
  local out=$1
  (
    cd "$out"
    shopt -s nullglob
    local files=(duru-vpn-*.pkg.tar.zst duru-vpn*.deb duru-vpn-*.rpm duru-vpn-*.apk duru-vpn-*-windows-x64.zip)
    if (( ${#files[@]} > 0 )); then
      sha256sum "${files[@]}" | sort -k2 > SHA256SUMS
    fi
  )
}
