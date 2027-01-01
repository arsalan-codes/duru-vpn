#!/usr/bin/env bash
# Build the DNS tunnel clients for one Android ABI into packaging/android/jniLibs.
#
#   DURU_ANDROID_ABI=arm64-v8a packaging/dns/build-android.sh
#
# Output files (the names dns_tunnel::find_binary looks for):
#   libmasterdns_client.so libstormdns_client.so libdnstt_client.so
#   libvaydns_client.so libsoar_client.so
#
# The four upstream Go sources are pinned tarballs in target/dns-tunnels/src;
# the Soar client is our small wrapper in packaging/dns/soar.
set -euo pipefail
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
# shellcheck source=packaging/android/abi.sh
source "$ROOT/packaging/android/abi.sh"
android_require_single_abi

if ! command -v go >/dev/null 2>&1; then
  echo "Go is required to build the Android DNS tunnel clients" >&2
  exit 1
fi

GOARCH_TARGET=$ANDROID_GOARCH
GOARM_TARGET=$ANDROID_GOARM
CGO_ENABLED_TARGET=0
CC_TARGET=""
if [[ "$DURU_ANDROID_ABI" == "armeabi-v7a" || "$DURU_ANDROID_ABI" == "x86_64" ]]; then
  # android/arm and android/amd64 require external (cgo) linking; use the
  # NDK clang like the other Android sidecars. arm64 builds with Go's own
  # linker and stays a pure-Go PIE.
  : "${NDK_HOME:=${ANDROID_NDK_HOME:-}}"
  if [[ -z "$NDK_HOME" || ! -d "$NDK_HOME" ]]; then
    echo "set NDK_HOME (or ANDROID_NDK_HOME) to build the $DURU_ANDROID_ABI DNS clients" >&2
    exit 1
  fi
  CC_TARGET="$NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/$ANDROID_CLANG"
  [[ -x "$CC_TARGET" ]] || { echo "NDK compiler not found: $CC_TARGET" >&2; exit 1; }
  CGO_ENABLED_TARGET=1
fi

cache="$ROOT/target/dns-tunnels"
srcroot="$cache/src"
libs="$ROOT/packaging/android/jniLibs/$DURU_ANDROID_ABI"
mkdir -p "$srcroot" "$libs"

fetch_src() {
  local name=$1 hash=$2 url=$3
  local file="$srcroot/$name.tar.gz"
  if ! echo "$hash  $file" | sha256sum -c --status 2>/dev/null; then
    curl -fsSL --retry 3 "$url" -o "$file.part"
    echo "$hash  $file.part" | sha256sum -c -
    mv "$file.part" "$file"
  fi
  rm -rf "$srcroot/$name"
  mkdir -p "$srcroot/$name"
  tar -xzf "$file" -C "$srcroot/$name" --strip-components=1
}

build_go() {
  local name=$1 srcdir=$2 pkg=$3 dest=$4
  local out="$dest.tmp"
  local extra=()
  if [[ "$CGO_ENABLED_TARGET" == "1" ]]; then
    extra+=("-buildmode=pie")
  fi
  (
    cd "$srcdir"
    env GOOS=android GOARCH="$GOARCH_TARGET" GOARM="$GOARM_TARGET" \
      CGO_ENABLED="$CGO_ENABLED_TARGET" CC="$CC_TARGET" \
      go build -mod=readonly -trimpath "${extra[@]}" -ldflags "-s -w" -o "$out" "$pkg"
  )
  chmod 755 "$out"
  mv "$out" "$dest"
  echo "DNS tunnel (android $DURU_ANDROID_ABI): $dest"
}

fetch_src masterdns 3afc27bd5f7410fb47ddffae27bfef71a7a0229eb2bbb75a9eeb1d7474e7569d \
  https://codeload.github.com/masterking32/MasterDnsVPN/tar.gz/refs/tags/v2026.11.18.210322-7198b45
fetch_src stormdns ed74c0a3ea03028b6387f1b0f93c50f14de1b293de0abf116778a0ac71d279ec \
  https://codeload.github.com/nullroute1970/StormDNS/tar.gz/refs/tags/v2026.05.13.223445-87348df
fetch_src dnstt 47be954e5310ef4b74314da052c45f2b5957d4229102afd6e3e75df06e7d7fe5 \
  https://codeload.github.com/net2share/dnstt/tar.gz/refs/tags/v1.20260501.0
fetch_src vaydns 6e66200f9de8d902234c7f9b3e4f21aeaa8ab1e907b83b44dc73e6987a9bd3f7 \
  https://codeload.github.com/net2share/vaydns/tar.gz/refs/tags/v0.4.1

build_go masterdns "$srcroot/masterdns" ./cmd/client "$libs/libmasterdns_client.so"
build_go stormdns "$srcroot/stormdns" ./cmd/client "$libs/libstormdns_client.so"
build_go dnstt "$srcroot/dnstt" ./dnstt-client "$libs/libdnstt_client.so"
build_go vaydns "$srcroot/vaydns" ./vaydns-client "$libs/libvaydns_client.so"
build_go soar "$ROOT/packaging/dns/soar" . "$libs/libsoar_client.so"
