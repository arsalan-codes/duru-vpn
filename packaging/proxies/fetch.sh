#!/usr/bin/env bash
# Pin upstream release archives and preserve their license texts.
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
    x=Xray-android-arm64-v8a.zip
    sx=edcefc25b9b3195b11e18624c8269a969d6aabc39c6298a9a5ab29de15d46f3b
    dest=packaging/android/jniLibs/arm64-v8a
    a=libxray.so b=libsingbox.so ;;
  *) exit 2 ;;
esac
fetch "$x" "$sx" "https://github.com/XTLS/Xray-core/releases/download/v26.11.9/$x"
mkdir -p "$dest"
unzip -p "$cache/$x" xray > "$dest/$a"
unzip -p "$cache/$x" LICENSE > "$cache/LICENSE.xray"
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
  (cd "$src" && GOOS=android GOARCH=arm64 CGO_ENABLED=1 CC="$tools/aarch64-linux-android26-clang" \
    go build -mod=readonly -trimpath -buildmode=pie -tags with_quic,with_utls,http2legacy,badlinkname,tfogo_checklinkname0 \
      -ldflags '-X github.com/sagernet/sing-box/constant.Version=1.14.10 -s -w -checklinkname=0 -extldflags=-Wl,-z,max-page-size=16384' \
      -o "$cache/sing-box-android" ./cmd/sing-box)
  cp "$cache/sing-box-android" "$dest/$b"
  for bin in "$dest/$a" "$dest/$b"; do
    "$tools/llvm-readelf" -lW "$bin" | awk '$1=="LOAD"{n++; if($NF !~ /^0x(4000|8000|10000|20000|100000|200000)$/) bad=1} END{exit(!n || bad)}'
  done
fi
chmod 755 "$dest/$a" "$dest/$b"
