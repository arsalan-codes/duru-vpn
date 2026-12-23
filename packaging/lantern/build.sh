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
mkdir "$src/cmd/duru"
cp packaging/lantern/main.go "$src/cmd/duru/"
linker_flags="-Wl,-z,max-page-size=16384"
case "${1:-host}" in
  host) out="$cache/lantern" ;;
  android)
    export GOOS=android GOARCH=arm64 CGO_ENABLED=1
    export CC="${NDK_HOME:?}/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android26-clang"
    linker_flags="$linker_flags -static-libstdc++"
    export CXX="${CC}++"
    out="$PWD/packaging/android/jniLibs/arm64-v8a/liblantern.so" ;;
  *) exit 2 ;;
esac
mkdir -p "$(dirname "$out")"
cd "$src"
GOTOOLCHAIN=go1.26.12 go build -mod=readonly -buildmode=pie -trimpath \
  -tags novpn,with_gvisor,with_quic,with_dhcp,with_wireguard,with_utls,with_acme \
  -ldflags "-s -w -checklinkname=0 '-extldflags=$linker_flags'" -o "$out" ./cmd/duru
