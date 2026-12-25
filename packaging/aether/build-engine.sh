#!/usr/bin/env bash
# Build the vendored Aether engine (third_party/aether) for Duru VPN.
#
#   packaging/aether/build-engine.sh host     -> target/aether/release/aether
#   packaging/aether/build-engine.sh windows  -> target/aether-windows/aether.exe
#                                                (run on a Windows host with the
#                                                x86_64-pc-windows-msvc target)
#   packaging/aether/build-engine.sh android  -> packaging/android/jniLibs/<abi>/libaether.so
#                                                (+ libc++_shared.so from the NDK)
#                                                ABI from DURU_ANDROID_ABI
#                                                (arm64-v8a default, armeabi-v7a, x86_64)
#
# The engine is built with the `tor` feature so the Aether -> Tor and
# Tor -> Aether routes (and Aether's own Tor support) are present.
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
SRC="$ROOT/third_party/aether/aether"
TARGET=${1:-host}
API=${ANDROID_API:-26}

[[ -f "$SRC/Cargo.toml" ]] || { echo "missing vendored Aether source at $SRC" >&2; exit 1; }

case "$TARGET" in
  host)
    cargo build --release --bin aether --features tor \
      --manifest-path "$SRC/Cargo.toml" \
      --target-dir "$ROOT/target/aether"
    BIN="$ROOT/target/aether/release/aether"
    [[ -x "$BIN" ]] || { echo "Aether binary was not produced at $BIN" >&2; exit 1; }
    echo "Aether engine (host): $BIN"
    ;;

  windows)
    # Native build on the Windows runner (Git Bash): the MSVC target needs
    # the Windows linker, so this is not a Linux cross-compile.
    cargo build --release --bin aether --features tor \
      --target x86_64-pc-windows-msvc \
      --manifest-path "$SRC/Cargo.toml" \
      --target-dir "$ROOT/target/aether-windows"
    ARTIFACT="$ROOT/target/aether-windows/x86_64-pc-windows-msvc/release/aether.exe"
    [[ -f "$ARTIFACT" ]] || { echo "Aether binary was not produced at $ARTIFACT" >&2; exit 1; }
    cp "$ARTIFACT" "$ROOT/target/aether-windows/aether.exe"
    echo "Aether engine (windows x86_64): $ROOT/target/aether-windows/aether.exe"
    ;;

  android)
    # shellcheck source=packaging/android/abi.sh
    source "$ROOT/packaging/android/abi.sh"
    android_require_single_abi
    : "${NDK_HOME:=${ANDROID_NDK_HOME:-}}"
    [[ -n "$NDK_HOME" && -d "$NDK_HOME" ]] || {
      echo "set NDK_HOME (or ANDROID_NDK_HOME) to the Android NDK" >&2
      exit 1
    }
    export ANDROID_NDK_HOME="$NDK_HOME"
    # Android 15+ 64-bit devices can use 16 KiB pages; align there too.
    if [[ -n "$ANDROID_PAGE_LDFLAGS" ]]; then
      export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-Wl,-z,max-page-size=16384 -C link-arg=-Wl,-z,common-page-size=16384"
    fi
    command -v cargo-ndk >/dev/null || {
      echo "cargo-ndk is required: cargo install cargo-ndk --locked" >&2
      exit 1
    }

    (cd "$SRC" && cargo ndk -t "$DURU_ANDROID_ABI" --platform "$API" build --release --bin aether --features tor \
      --target-dir "$ROOT/target/aether-android")

    TOOLCHAIN="$NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64"
    ARTIFACT="$ROOT/target/aether-android/$ANDROID_RUST_TARGET/release/aether"
    OUT_DIR="$ROOT/packaging/android/jniLibs/$DURU_ANDROID_ABI"
    mkdir -p "$OUT_DIR"
    install -m 755 "$ARTIFACT" "$OUT_DIR/libaether.so"
    "$TOOLCHAIN/bin/llvm-strip" "$OUT_DIR/libaether.so" 2>/dev/null || true
    CPPSHARED="$TOOLCHAIN/sysroot/usr/lib/$ANDROID_NDK_LIB/libc++_shared.so"
    [[ -f "$CPPSHARED" ]] || { echo "libc++_shared.so not found at $CPPSHARED" >&2; exit 1; }
    install -m 644 "$CPPSHARED" "$OUT_DIR/libc++_shared.so"
    echo "Aether engine (android $DURU_ANDROID_ABI): $OUT_DIR/libaether.so"
    "$TOOLCHAIN/bin/llvm-readelf" -d "$OUT_DIR/libaether.so" | grep NEEDED || true
    ;;

  *)
    echo "usage: $0 [host|windows|android]" >&2
    exit 2
    ;;
esac
