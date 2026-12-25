#!/usr/bin/env bash
# Pin upstream release archives and preserve their license texts.
#
#   packaging/proxies/fetch.sh host
#   DURU_ANDROID_ABI=armeabi-v7a packaging/proxies/fetch.sh android
#
# Android ABIs: arm64-v8a (default), armeabi-v7a, x86_64. Xray publishes
# official Android zips for arm64-v8a and amd64 only, so armeabi-v7a is
# built from the same pinned release source with the NDK, exactly like
# sing-box already is for every ABI.
set -euo pipefail
cd "$(dirname "$0")/../.."
cache=$PWD/target/proxies
mkdir -p "$cache"
fetch() {
  local file=$cache/$1
  if ! echo "$2  $file" | sha256sum -c --status 2>/dev/null; then
    curl -fsSL --retry 3 "$3" -o "$file.part"
    echo "$2  $file.part" | sha256sum -c -
    mv "$file.part" "$file"
  fi
}
case "${1:-host}" in
  host)
    x=Xray-linux-64.zip
    sx=b651f7e1d9966ee2c1b1ee1bf8b52c72771824d3065dce96bbc8bcc19ed95f82
    dest=$cache
    a=xray b=sing-box ;;
  android)
    # shellcheck source=packaging/android/abi.sh
    source packaging/android/abi.sh
    android_require_single_abi
    dest=packaging/android/jniLibs/$DURU_ANDROID_ABI
    a=libxray.so b=libsingbox.so
    case "$DURU_ANDROID_ABI" in
      arm64-v8a)
        x=Xray-android-arm64-v8a.zip
        sx=edcefc25b9b3195b11e18624c8269a969d6aabc39c6298a9a5ab29de15d46f3b ;;
      x86_64)
        x=Xray-android-amd64.zip
        sx=48c266cdb9660dade968814e2f91d84e6aff534b7c3762ca3e385fb8aa475bd8 ;;
      armeabi-v7a)
        x= ;;
    esac ;;
  *) exit 2 ;;
esac
mkdir -p "$dest"
if [[ -n "${x:-}" ]]; then
  fetch "$x" "$sx" "https://github.com/XTLS/Xray-core/releases/download/v26.11.9/$x"
  unzip -p "$cache/$x" xray > "$dest/$a"
  unzip -p "$cache/$x" LICENSE > "$cache/LICENSE.xray"
else
  # No official Xray Android arm32 build: compile the pinned v26.11.9
  # release source for armeabi-v7a with the NDK (android/arm requires
  # external cgo linking).
  tools="${NDK_HOME:?Android NDK required}/toolchains/llvm/prebuilt/linux-x86_64/bin"
  fetch xray-src.tar.gz d5a47bed1b85e1cdfe3cb2f88a02e2db7144f0f8bee541d20b84fafa8fdf6c8d \
    "https://codeload.github.com/XTLS/Xray-core/tar.gz/refs/tags/v26.11.9"
  xsrc=$(mktemp -d "$cache/xray-source.XXXXXXXX")
  tar -xzf "$cache/xray-src.tar.gz" -C "$xsrc" --strip-components=1
  cp "$xsrc/LICENSE" "$cache/LICENSE.xray"
  (cd "$xsrc" && GOOS=android GOARCH=arm GOARM=7 CGO_ENABLED=1 \
    CC="$tools/armv7a-linux-androideabi26-clang" \
    go build -mod=readonly -trimpath -buildmode=pie \
      -ldflags '-s -w -buildid= -checklinkname=0' -o "$cache/xray-android-arm" ./main)
  cp "$cache/xray-android-arm" "$dest/$a"
  rm -rf "$xsrc"
fi
if [[ "$b" == sing-box ]]; then
  s=sing-box-1.14.10-linux-amd64
  fetch "$s.tar.gz" 735c69efe07748af75f29ab5cb6c75b233980cc8591cb8439b037e2d1d1d00ef "https://github.com/SagerNet/sing-box/releases/download/v1.14.10/$s.tar.gz"
  tar xOf "$cache/$s.tar.gz" "$s/sing-box" > "$dest/$b"
  tar xOf "$cache/$s.tar.gz" "$s/LICENSE" > "$cache/LICENSE.sing-box"
else
  # The official Android tarball uses 4 KiB pages. Relink the same source with the NDK.
  tools="${NDK_HOME:?Android NDK required}/toolchains/llvm/prebuilt/linux-x86_64/bin"
  revision=b6687472371b340a3eb800beeba34d899c5df659
  fetch sing-src.tar.gz a086893117f8f1605a875ddbf881690ca49860bc3d836b106ae41d17ad86e43c "https://codeload.github.com/SagerNet/sing-box/tar.gz/$revision"
  src=$(mktemp -d "$cache/source.XXXXXXXX")
  tar -xzf "$cache/sing-src.tar.gz" -C "$src" --strip-components=1
  cp "$src/LICENSE" "$cache/LICENSE.sing-box"
  sing_ldflags="-X github.com/sagernet/sing-box/constant.Version=1.14.10 -s -w -checklinkname=0"
  [[ -n "$ANDROID_PAGE_LDFLAGS" ]] && sing_ldflags="$sing_ldflags -extldflags=$ANDROID_PAGE_LDFLAGS"
  (cd "$src" && GOOS=android GOARCH="$ANDROID_GOARCH" GOARM="$ANDROID_GOARM" CGO_ENABLED=1 CC="$tools/$ANDROID_CLANG" \
    go build -mod=readonly -trimpath -buildmode=pie -tags with_quic,with_utls,http2legacy,badlinkname,tfogo_checklinkname0 \
      -ldflags "$sing_ldflags" \
      -o "$cache/sing-box-android-$DURU_ANDROID_ABI" ./cmd/sing-box)
  cp "$cache/sing-box-android-$DURU_ANDROID_ABI" "$dest/$b"
  rm -rf "$src"
  if [[ -n "$ANDROID_PAGE_LDFLAGS" ]]; then
    for bin in "$dest/$a" "$dest/$b"; do
      "$tools/llvm-readelf" -lW "$bin" | awk '$1=="LOAD"{n++; if($NF !~ /^0x(4000|8000|10000|20000|100000|200000)$/) bad=1} END{exit(!n || bad)}'
    done
  fi
fi
chmod 755 "$dest/$a" "$dest/$b"
