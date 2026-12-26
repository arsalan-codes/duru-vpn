#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
cache="$PWD/target/proxies"
mkdir -p "$cache"
rev=ea33a3b5de1f
archive="$cache/radiance-$rev.tar.gz"
if [[ ! -f $archive ]]; then
  curl -fsSL --retry 3 "https://codeload.github.com/getlantern/radiance/tar.gz/$rev" -o "$archive.part"
  mv "$archive.part" "$archive"
fi
echo "b7dc6e2c91bb21965d062df43b5a11260daa7f588dcbfdee5264597a1eee24c3  $archive" | sha256sum -c -
src=$(mktemp -d "$cache/radiance.XXXXXXXX")
trap 'rm -rf "$src"' EXIT
tar xzf "$archive" -C "$src" --strip-components=1
cp "$src/LICENSE" "$cache/LICENSE.lantern"
# Duru owns the TUN and excludes its own package from the VPN, so the novpn
# core must not ask sing-box for an interface monitor: on Android that opens
# a netlink socket Android bans for app UIDs and box creation fails fatally.
# The patch turns auto_detect_interface off for the novpn Android build only.
# Idempotent and CRLF-proof: skip when the patch is already applied (cached
# or reused source tree), tolerate CRLF in either the patch or the sources,
# and fail loudly on a real mismatch. .gitattributes keeps the patch LF.
# Second patch: RADIANCE_OUTBOUND_SOCKS_ADDRESS lets managed servers dial
# through a loopback SOCKS5 carrier, so Lantern can sit behind another
# engine in a Duru chain. Absent from the pinned upstream revision.
for patch_file in \
  "$PWD/packaging/lantern/radiance-novpn-android.patch" \
  "$PWD/packaging/lantern/radiance-outbound-socks.patch"; do
  if git -C "$src" apply --reverse --check --ignore-whitespace "$patch_file" 2>/dev/null; then
    echo "Radiance patch already applied; skipping: $(basename "$patch_file")"
  else
    git -C "$src" apply --ignore-whitespace "$patch_file"
  fi
done
mkdir "$src/cmd/duru"
cp packaging/lantern/main.go packaging/lantern/location.go \
  packaging/lantern/umask_unix.go packaging/lantern/umask_windows.go \
  "$src/cmd/duru/"
# Report the real app version to Lantern instead of upstream's "dev".
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -1)
[[ -n $version ]]
version_flag="-X github.com/getlantern/radiance/common.Version=$version"
linker_flags="-Wl,-z,max-page-size=16384"
case "${1:-host}" in
  host) out="$cache/lantern" ;;
  android)
    # shellcheck source=packaging/android/abi.sh
    source packaging/android/abi.sh
    android_require_single_abi
    export GOOS=android GOARCH="$ANDROID_GOARCH" GOARM="$ANDROID_GOARM" CGO_ENABLED=1
    export CC="${NDK_HOME:?}/toolchains/llvm/prebuilt/linux-x86_64/bin/$ANDROID_CLANG"
    linker_flags="${ANDROID_PAGE_LDFLAGS:-} -static-libstdc++"
    export CXX="${CC}++"
    out="$PWD/packaging/android/jniLibs/$DURU_ANDROID_ABI/liblantern.so" ;;
  windows)
    # Pure-Go cross-compile; the Windows package bundles lantern.exe next
    # to duru-vpn.exe, where binary() in src/engine/proxy.rs looks for it.
    export GOOS=windows GOARCH=amd64 CGO_ENABLED=0
    out="$cache/lantern.exe" ;;
  *) exit 2 ;;
esac
mkdir -p "$(dirname "$out")"
cd "$src"
if [[ ${1:-host} == windows ]]; then
  GOTOOLCHAIN=go1.26.12 go build -mod=readonly -trimpath \
    -tags novpn,with_gvisor,with_quic,with_dhcp,with_wireguard,with_utls,with_acme \
    -ldflags "-s -w -checklinkname=0 $version_flag" -o "$out" ./cmd/duru
else
  GOTOOLCHAIN=go1.26.12 go build -mod=readonly -buildmode=pie -trimpath \
    -tags novpn,with_gvisor,with_quic,with_dhcp,with_wireguard,with_utls,with_acme \
    -ldflags "-s -w -checklinkname=0 $version_flag '-extldflags=$linker_flags'" -o "$out" ./cmd/duru
fi
