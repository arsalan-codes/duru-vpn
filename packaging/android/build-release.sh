#!/usr/bin/env bash
# Build and sign one Android release APK.
#
#   DURU_ANDROID_ABI=arm64-v8a    (default) 64-bit ARM
#   DURU_ANDROID_ABI=armeabi-v7a             32-bit ARM
#   DURU_ANDROID_ABI=x86_64                  Intel/AMD Chromebooks, emulators
#   DURU_ANDROID_ABI=universal               every ABI above in one APK
#
# Requires an Android SDK (platform 36, build-tools, NDK r27+), JDK 17, the
# Rust Android target(s) and the Tauri CLI (ui/node_modules):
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
# Before this script, build/fetch every engine for each ABI in the APK:
#   DURU_ANDROID_ABI=<abi> packaging/aether/build-engine.sh android
#   DURU_ANDROID_ABI=<abi> packaging/psiphon/build-engine.sh android
#   DURU_ANDROID_ABI=<abi> packaging/android/fetch-pt.sh
# (proxies and Lantern are (re)built by this script itself.)
#
# The pluggable-transport executables in packaging/android/jniLibs come from
# the official Tor Browser Android APK (see packaging/android/pt-provenance.md).
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
# shellcheck source=packaging/android/abi.sh
source "$ROOT/packaging/android/abi.sh"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)
OUT=${OUT:-$ROOT/release}
GEN="$ROOT/ui/src-tauri/gen/android"
MAIN="$GEN/app/src/main"

if [[ "$DURU_ANDROID_ABI" == universal ]]; then
  # shellcheck disable=SC2206
  ABIS=($ANDROID_ABIS)
else
  ABIS=("$DURU_ANDROID_ABI")
fi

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

# Every engine must be present for every ABI in this APK; never ship an
# APK whose UI offers a core that is missing for the device ABI.
# libConjure.so is the one exception: Tor Browser ships no Conjure for
# x86_64, and the app already treats that transport as unavailable.
REQUIRED_SOS="libaether.so libc++_shared.so libduru_vpn_psiphon.so libxray.so libsingbox.so liblantern.so libmasterdns_client.so libstormdns_client.so libdnstt_client.so libvaydns_client.so libsoar_client.so libLyrebird.so"
for abi in "${ABIS[@]}"; do
  for so in $REQUIRED_SOS; do
    [[ -f "$ROOT/packaging/android/jniLibs/$abi/$so" ]] || {
      case "$so" in
        libaether.so|libc++_shared.so) hint="DURU_ANDROID_ABI=$abi packaging/aether/build-engine.sh android" ;;
        libduru_vpn_psiphon.so)        hint="DURU_ANDROID_ABI=$abi packaging/psiphon/build-engine.sh android" ;;
        libLyrebird.so)                hint="DURU_ANDROID_ABI=$abi packaging/android/fetch-pt.sh" ;;
        *)                             hint="built by this script; check the proxies/Lantern build above" ;;
      esac
      # xray/sing-box/lantern are built below, so only pre-built engines
      # are hard requirements at this point.
      case "$so" in
        libxray.so|libsingbox.so|liblantern.so|libmasterdns_client.so|libstormdns_client.so|libdnstt_client.so|libvaydns_client.so|libsoar_client.so) ;;
        *) echo "missing packaging/android/jniLibs/$abi/$so; run: $hint" >&2; exit 1 ;;
      esac
    }
  done
done

for abi in "${ABIS[@]}"; do
  DURU_ANDROID_ABI="$abi" "$ROOT/packaging/proxies/fetch.sh" android
  DURU_ANDROID_ABI="$abi" "$ROOT/packaging/lantern/build.sh" android
  DURU_ANDROID_ABI="$abi" "$ROOT/packaging/dns/build-android.sh"
  for so in $REQUIRED_SOS; do
    [[ -f "$ROOT/packaging/android/jniLibs/$abi/$so" ]] || {
      echo "missing packaging/android/jniLibs/$abi/$so after engine builds" >&2
      exit 1
    }
  done
done
for name in xray sing-box lantern; do
  install -Dm644 "$ROOT/target/proxies/LICENSE.$name" "$MAIN/assets/duru-vpn/LICENSE.$name"
done
install -Dm644 "$ROOT/target/psiphon/LICENSE" "$MAIN/assets/duru-vpn/LICENSE.psiphon"
install -Dm644 "$ROOT/target/psiphon/SOURCE" "$MAIN/assets/duru-vpn/PSIPHON-SOURCE"
install -Dm644 "$ROOT/packaging/dns/licenses/masterdns.LICENSE" "$MAIN/assets/duru-vpn/LICENSE.dns-masterdns"
install -Dm644 "$ROOT/packaging/dns/licenses/stormdns.LICENSE" "$MAIN/assets/duru-vpn/LICENSE.dns-stormdns"
install -Dm644 "$ROOT/packaging/dns/licenses/dnstt.COPYING" "$MAIN/assets/duru-vpn/LICENSE.dns-dnstt"
install -Dm644 "$ROOT/packaging/dns/licenses/vaydns.COPYING" "$MAIN/assets/duru-vpn/LICENSE.dns-vaydns"
install -Dm644 "$ROOT/packaging/dns/licenses/soar.LICENSE" "$MAIN/assets/duru-vpn/LICENSE.dns-soar"

# Keep the generated Android project in sync with the sources under packaging/.
cp "$ROOT"/packaging/android/java/dev/torbor/app/*.kt "$MAIN/java/dev/torbor/app/"
cp -r "$ROOT"/packaging/android/res/. "$MAIN/res/"
# Start from a clean jniLibs so a previous ABI build cannot leak its
# libraries into this APK (a wrong-ABI .so would break native loading).
rm -rf "$MAIN/jniLibs"
for abi in "${ABIS[@]}"; do
  mkdir -p "$MAIN/jniLibs/$abi"
  for so in "$ROOT"/packaging/android/jniLibs/$abi/*.so; do
    install -m 755 "$so" "$MAIN/jniLibs/$abi/$(basename "$so")"
  done
done

TAURI_TARGETS=()
for abi in "${ABIS[@]}"; do
  case "$abi" in
    arm64-v8a)   TAURI_TARGETS+=(--target aarch64) ;;
    armeabi-v7a) TAURI_TARGETS+=(--target armv7) ;;
    x86_64)      TAURI_TARGETS+=(--target x86_64) ;;
  esac
done
(cd "$ROOT/ui" && npx tauri android build --apk "${TAURI_TARGETS[@]}" --ci)

UNSIGNED="$GEN/app/build/outputs/apk/universal/release/app-universal-release-unsigned.apk"
[[ -f "$UNSIGNED" ]] || { echo "unsigned APK not found at $UNSIGNED" >&2; exit 1; }

# Verify the APK really contains exactly the requested ABIs, each with
# the app library and every required engine, before signing it.
python3 - "$UNSIGNED" "${ABIS[@]}" <<'PYEOF'
import sys
import zipfile

apk, abis = sys.argv[1], sys.argv[2:]
required = {
    "libaether.so", "libc++_shared.so", "libduru_vpn_psiphon.so",
    "libxray.so", "libsingbox.so", "liblantern.so",
    "libmasterdns_client.so", "libstormdns_client.so", "libdnstt_client.so",
    "libvaydns_client.so", "libsoar_client.so", "libLyrebird.so",
}
with zipfile.ZipFile(apk) as zf:
    libs = {}
    for name in zf.namelist():
        parts = name.split("/")
        if len(parts) == 3 and parts[0] == "lib" and parts[2].endswith(".so"):
            libs.setdefault(parts[1], set()).add(parts[2])
if set(libs) != set(abis):
    sys.exit(f"APK ABIs {sorted(libs)} != requested {sorted(abis)}")
for abi in abis:
    missing = required - libs[abi]
    if missing:
        sys.exit(f"APK lib/{abi} is missing engines: {sorted(missing)}")
    if not any(name.startswith("libduru") or name.startswith("libui") or "tauri" in name
               for name in libs[abi]):
        print(f"note: lib/{abi} contents: {sorted(libs[abi])}")
print(f"APK native libraries verified for: {', '.join(abis)}")
PYEOF

STAGE=$(mktemp -d "${TMPDIR:-/tmp}/duru-vpn-apk.XXXXXX")
trap 'rm -rf "$STAGE"' EXIT
mkdir -p "$OUT"
APK="$OUT/duru-vpn-$VERSION-$DURU_ANDROID_ABI.apk"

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
