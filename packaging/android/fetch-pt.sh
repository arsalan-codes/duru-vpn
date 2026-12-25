#!/usr/bin/env bash
# Fetch the pluggable-transport executables (Lyrebird, Conjure) for one
# Android ABI from the official Tor Browser for Android APK and install
# them as lib<name>.so in packaging/android/jniLibs/<abi>/, where the
# package manager extracts them into nativeLibraryDir for execution.
#
#   DURU_ANDROID_ABI=armeabi-v7a packaging/android/fetch-pt.sh
#
# The arm64-v8a copies are committed to the repository (see
# pt-provenance.md); this script verifies them against the same pinned
# APK instead of overwriting. Tor Browser ships no Conjure for x86_64,
# so that ABI gets Lyrebird only and the Conjure transport simply stays
# unavailable there (pt_available() already handles a missing binary).
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
# shellcheck source=packaging/android/abi.sh
source "$ROOT/packaging/android/abi.sh"
android_require_single_abi

TOR_VERSION=16.0.4
case "$DURU_ANDROID_ABI" in
  arm64-v8a)   APK_SHA256=3d451868886e53a6443605b2cee6f782c61c84343b023f9ef0eb9220a1adc00a ;;
  armeabi-v7a) APK_SHA256=627a84add32a16f382f6aa8ee397463783ea2273799078a269c243434614a91c ;;
  x86_64)      APK_SHA256=ba74e4847c8aafc4b5755b21295727d27496677bbb315409ddecdb1f7eaf70f2 ;;
esac
APK="tor-browser-android-$ANDROID_TOR_ARCH-$TOR_VERSION.apk"
URL="https://archive.torproject.org/tor-package-archive/torbrowser/$TOR_VERSION/$APK"
CACHE="$ROOT/target/android-pt"
DEST="$ROOT/packaging/android/jniLibs/$DURU_ANDROID_ABI"
mkdir -p "$CACHE" "$DEST"

if ! echo "$APK_SHA256  $CACHE/$APK" | sha256sum -c --status 2>/dev/null; then
  curl -fsSL --retry 5 --retry-all-errors -C - "$URL" -o "$CACHE/$APK.part"
  echo "$APK_SHA256  $CACHE/$APK.part" | sha256sum -c -
  mv "$CACHE/$APK.part" "$CACHE/$APK"
fi

# Extract exactly the PT entries for this ABI; fail if Lyrebird (the
# obfs4/WebTunnel/Snowflake/meek client) is not in the APK.
python3 - "$CACHE/$APK" "$DURU_ANDROID_ABI" "$DEST" <<'PYEOF'
import hashlib
import os
import sys
import zipfile

apk, abi, dest = sys.argv[1], sys.argv[2], sys.argv[3]
wanted = {f"lib/{abi}/libLyrebird.so", f"lib/{abi}/libConjure.so"}
found = set()
with zipfile.ZipFile(apk) as zf:
    for name in sorted(wanted & set(zf.namelist())):
        data = zf.read(name)
        out = os.path.join(dest, os.path.basename(name))
        if os.path.exists(out):
            with open(out, "rb") as fh:
                if fh.read() == data:
                    print(f"verified {out} (already present, identical)")
                    found.add(name)
                    continue
            sys.exit(f"{out} exists but differs from the pinned Tor Browser APK; refusing to overwrite")
        with open(out, "wb") as fh:
            fh.write(data)
        os.chmod(out, 0o755)
        print(f"installed {out} sha256={hashlib.sha256(data).hexdigest()}")
        found.add(name)
if f"lib/{abi}/libLyrebird.so" not in found:
    sys.exit(f"libLyrebird.so for {abi} not found in {apk}")
if f"lib/{abi}/libConjure.so" not in found:
    print(f"note: Tor Browser ships no Conjure for {abi}; Conjure bridges stay unavailable on this ABI")
PYEOF
