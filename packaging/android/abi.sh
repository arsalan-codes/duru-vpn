# shellcheck shell=bash
# Shared Android ABI mapping for the packaging scripts.
#
# Select the ABI with DURU_ANDROID_ABI (default arm64-v8a). Supported
# values are the three standard ABIs the release ships:
#
#   arm64-v8a    64-bit ARM phones/tablets (the original release ABI)
#   armeabi-v7a  32-bit ARM devices
#   x86_64       Intel/AMD Chromebooks and emulators
#
# "universal" is only meaningful for packaging/android/build-release.sh,
# which combines every ABI below into one APK; the per-engine build
# scripts reject it because they produce one ABI at a time.
#
# Sourcing this file sets:
#   ANDROID_GOARCH / ANDROID_GOARM   Go cross-compile target
#   ANDROID_CLANG                    NDK clang wrapper (API 26)
#   ANDROID_RUST_TARGET              Rust target triple
#   ANDROID_TAURI_TARGET             `tauri android build --target` value
#   ANDROID_NDK_LIB                  NDK sysroot library directory
#   ANDROID_TOR_ARCH                 Tor Browser APK architecture name
#   ANDROID_PAGE_LDFLAGS             16 KiB page alignment (64-bit only)
#   ANDROID_ABIS                     every shipped ABI, space separated

ANDROID_ABIS="arm64-v8a armeabi-v7a x86_64"
DURU_ANDROID_ABI=${DURU_ANDROID_ABI:-arm64-v8a}

case "$DURU_ANDROID_ABI" in
  arm64-v8a)
    ANDROID_GOARCH=arm64
    ANDROID_GOARM=
    ANDROID_CLANG=aarch64-linux-android26-clang
    ANDROID_RUST_TARGET=aarch64-linux-android
    ANDROID_TAURI_TARGET=aarch64
    ANDROID_NDK_LIB=aarch64-linux-android
    ANDROID_TOR_ARCH=aarch64
    ANDROID_PAGE_LDFLAGS="-Wl,-z,max-page-size=16384"
    ;;
  armeabi-v7a)
    ANDROID_GOARCH=arm
    ANDROID_GOARM=7
    ANDROID_CLANG=armv7a-linux-androideabi26-clang
    ANDROID_RUST_TARGET=armv7-linux-androideabi
    ANDROID_TAURI_TARGET=armv7
    ANDROID_NDK_LIB=arm-linux-androideabi
    ANDROID_TOR_ARCH=armv7
    # 32-bit devices always use 4 KiB pages.
    ANDROID_PAGE_LDFLAGS=
    ;;
  x86_64)
    ANDROID_GOARCH=amd64
    ANDROID_GOARM=
    ANDROID_CLANG=x86_64-linux-android26-clang
    ANDROID_RUST_TARGET=x86_64-linux-android
    ANDROID_TAURI_TARGET=x86_64
    ANDROID_NDK_LIB=x86_64-linux-android
    ANDROID_TOR_ARCH=x86_64
    ANDROID_PAGE_LDFLAGS="-Wl,-z,max-page-size=16384"
    ;;
  universal)
    ANDROID_GOARCH=
    ANDROID_GOARM=
    ANDROID_CLANG=
    ANDROID_RUST_TARGET=
    ANDROID_TAURI_TARGET=
    ANDROID_NDK_LIB=
    ANDROID_TOR_ARCH=
    ANDROID_PAGE_LDFLAGS=
    ;;
  *)
    echo "unsupported DURU_ANDROID_ABI: $DURU_ANDROID_ABI (expected one of: $ANDROID_ABIS universal)" >&2
    exit 2
    ;;
esac

# Per-engine scripts call this to reject the universal pseudo-ABI.
android_require_single_abi() {
  if [[ "$DURU_ANDROID_ABI" == universal ]]; then
    echo "DURU_ANDROID_ABI=universal is only valid for packaging/android/build-release.sh;" >&2
    echo "build each engine per ABI first: $ANDROID_ABIS" >&2
    exit 2
  fi
}
