#!/usr/bin/env bash
# Build and sign the Android release APK (arm64-v8a).
#
# Requires an Android SDK (platform 36, build-tools, NDK r27+), JDK 17, the
# Rust Android target and the Tauri CLI (ui/node_modules):
#
#   export JAVA_HOME=/path/to/jdk-17
#   export ANDROID_HOME=/path/to/android-sdk
#   export NDK_HOME=$ANDROID_HOME/ndk/27.2.12479018
#   export DURU_VPN_KEYSTORE=/path/to/duru-vpn-release.keystore
#   export DURU_VPN_KEYSTORE_PASSWORD=...
#   export DURU_VPN_KEY_ALIAS=duru-vpn
#   export DURU_VPN_KEY_PASSWORD=...
#   packaging/android/build-release.sh
#
# The pluggable-transport executables in packaging/android/jniLibs come from
# the official Tor Browser Android APK (see packaging/android/pt-provenance.md).
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)
OUT=${OUT:-$ROOT/release}
GEN="$ROOT/ui/src-tauri/gen/android"
MAIN="$GEN/app/src/main"

for var in JAVA_HOME ANDROID_HOME NDK_HOME DURU_VPN_KEYSTORE_PASSWORD DURU_VPN_KEY_PASSWORD; do
  [[ -n "${!var:-}" ]] || { echo "$var must be set" >&2; exit 1; }
done
for var in JAVA_HOME ANDROID_HOME NDK_HOME; do
  [[ -d "${!var}" ]] || { echo "$var is not a directory" >&2; exit 1; }
done
export PATH="$JAVA_HOME/bin:$PATH"
export ANDROID_NDK_HOME=${ANDROID_NDK_HOME:-$NDK_HOME}
export CI=${CI:-1}

DURU_VPN_KEYSTORE=${DURU_VPN_KEYSTORE:-$HOME/.android/duru-vpn-release.keystore}
DURU_VPN_KEY_ALIAS=${DURU_VPN_KEY_ALIAS:-duru-vpn}
[[ -f "$DURU_VPN_KEYSTORE" ]] || { echo "keystore not found: $DURU_VPN_KEYSTORE" >&2; exit 1; }
export DURU_VPN_KEYSTORE_PASSWORD DURU_VPN_KEY_PASSWORD

BUILD_TOOLS=$(ls -d "$ANDROID_HOME"/build-tools/* 2>/dev/null | sort -V | tail -1)
[[ -x "$BUILD_TOOLS/apksigner" ]] || { echo "apksigner not found under $ANDROID_HOME/build-tools" >&2; exit 1; }

[[ -f "$ROOT/packaging/android/jniLibs/arm64-v8a/libduru_vpn_psiphon.so" ]] || {
  echo "missing libduru_vpn_psiphon.so; run packaging/psiphon/build-engine.sh android first" >&2
  exit 1
}
"$ROOT/packaging/proxies/fetch.sh" android
"$ROOT/packaging/lantern/build.sh" android
for name in xray sing-box lantern; do
  install -Dm644 "$ROOT/target/proxies/LICENSE.$name" "$MAIN/assets/duru-vpn/LICENSE.$name"
done
install -Dm644 "$ROOT/target/psiphon/LICENSE" "$MAIN/assets/duru-vpn/LICENSE.psiphon"
install -Dm644 "$ROOT/target/psiphon/SOURCE" "$MAIN/assets/duru-vpn/PSIPHON-SOURCE"

# Keep the generated Android project in sync with the sources under packaging/.
cp "$ROOT"/packaging/android/java/dev/torbor/app/*.kt "$MAIN/java/dev/torbor/app/"
cp -r "$ROOT"/packaging/android/res/. "$MAIN/res/"
for abi in arm64-v8a; do
  mkdir -p "$MAIN/jniLibs/$abi"
  for so in "$ROOT"/packaging/android/jniLibs/$abi/*.so; do
    install -m 755 "$so" "$MAIN/jniLibs/$abi/$(basename "$so")"
  done
done
[[ -f "$ROOT/packaging/android/jniLibs/arm64-v8a/libaether.so" ]] || {
  echo "missing libaether.so; run packaging/aether/build-engine.sh android first" >&2
  exit 1
}

(cd "$ROOT/ui" && npx tauri android build --apk --target aarch64 --ci)

UNSIGNED="$GEN/app/build/outputs/apk/universal/release/app-universal-release-unsigned.apk"
[[ -f "$UNSIGNED" ]] || { echo "unsigned APK not found at $UNSIGNED" >&2; exit 1; }

STAGE=$(mktemp -d "${TMPDIR:-/tmp}/duru-vpn-apk.XXXXXX")
trap 'rm -rf "$STAGE"' EXIT
mkdir -p "$OUT"
APK="$OUT/duru-vpn-$VERSION-arm64-v8a.apk"

"$BUILD_TOOLS/zipalign" -f -P 16 4 "$UNSIGNED" "$STAGE/aligned.apk"
"$BUILD_TOOLS/apksigner" sign \
  --ks "$DURU_VPN_KEYSTORE" \
  --ks-key-alias "$DURU_VPN_KEY_ALIAS" \
  --ks-pass env:DURU_VPN_KEYSTORE_PASSWORD \
  --key-pass env:DURU_VPN_KEY_PASSWORD \
  --out "$APK" \
  "$STAGE/aligned.apk"
"$BUILD_TOOLS/apksigner" verify "$APK"
rm -f "$APK.idsig"

(
  cd "$OUT"
  LINE="$(sha256sum "$(basename "$APK")")"
  if [[ -f SHA256SUMS ]]; then
    grep -v "  $(basename "$APK")\$" SHA256SUMS > SHA256SUMS.tmp || true
    mv SHA256SUMS.tmp SHA256SUMS
  fi
  printf '%s\n' "$LINE" >> SHA256SUMS
  sort -k2 -o SHA256SUMS SHA256SUMS
)

echo "Signed APK: $APK"
cat "$OUT/SHA256SUMS"
