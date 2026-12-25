#!/usr/bin/env bash
# Build the standalone Psiphon client with its vendored Go dependencies.
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
if command -v python3 >/dev/null; then
  python3 "$ROOT/packaging/psiphon/verify-servers.py"
else
  python "$ROOT/packaging/psiphon/verify-servers.py"
fi
variant=${DURU_VPN_PSIPHON_VARIANT:-official}
case "$variant" in
  official)
    repository=Psiphon-Labs/psiphon-tunnel-core
    ref=v2.0.44
    revision=97c7eb11de4e7f5ebb3cfe7ee4c823764ca6aa21
    ;;
  cluvex)
    repository=CluvexStudio/psiphon-tunnel-core
    ref=shirokhorshid
    revision=2956a96b56fe09b99e72a8eb4bed3e79d29e3543
    ;;
  *) echo "DURU_VPN_PSIPHON_VARIANT must be official or cluvex" >&2; exit 1 ;;
esac

build_root="$ROOT/target/psiphon"
source_dir="$build_root/$revision"
# Cached target directories may contain an incomplete .git tree. Never let
# git climb out of target/psiphon into the parent repository.
export GIT_CEILING_DIRECTORIES="$build_root"
if [[ "$(git -C "$source_dir" rev-parse --show-toplevel 2>/dev/null || true)" != "$source_dir" ]]; then
  rm -rf "$source_dir"
  mkdir -p "$source_dir"
  git -C "$source_dir" init --quiet
fi
if ! git -C "$source_dir" cat-file -e "$revision^{commit}" 2>/dev/null; then
  # Fetch the pinned commit. The advertised release/branch is a fallback
  # for mirrors which disallow a SHA in the fetch request.
  git -C "$source_dir" fetch --quiet --depth 1 "https://github.com/$repository.git" "$revision" ||
    git -C "$source_dir" fetch --quiet --depth 1 "https://github.com/$repository.git" "$ref"
fi
git -C "$source_dir" checkout --quiet --detach "$revision"
test "$(git -C "$source_dir" rev-parse HEAD)" = "$revision"
if [[ -n "$(git -C "$source_dir" status --porcelain -- . ':(exclude)DuruClient/' ':(exclude)TorborClient/')" ]]; then
  echo "Psiphon build checkout contains local changes: $source_dir" >&2
  exit 1
fi
# Materialize the adapter inside the upstream module to use its vendor tree.
mkdir -p "$source_dir/DuruClient"
cp "$ROOT/packaging/psiphon/main.go" \
  "$ROOT/packaging/psiphon/mark_linux.go" \
  "$ROOT/packaging/psiphon/mark_other.go" \
  "$source_dir/DuruClient/"

case "${1:-host}" in
  host)
    output="$build_root/duru-vpn-psiphon"
    (cd "$source_dir" && CGO_ENABLED=0 go build -mod=vendor -trimpath -o "$output" ./DuruClient)
    ;;
  windows)
    # Pure-Go build (CGO off), native on the Windows runner or cross-compiled.
    output="$build_root/duru-vpn-psiphon.exe"
    (cd "$source_dir" && GOOS=windows GOARCH=amd64 CGO_ENABLED=0 go build -mod=vendor -trimpath -o "$output" ./DuruClient)
    ;;
  android)
    # shellcheck source=packaging/android/abi.sh
    source "$ROOT/packaging/android/abi.sh"
    android_require_single_abi
    : "${NDK_HOME:?Set NDK_HOME to the Android NDK directory}"
    toolchain="$NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin"
    output="$ROOT/packaging/android/jniLibs/$DURU_ANDROID_ABI/libduru_vpn_psiphon.so"
    mkdir -p "$(dirname "$output")"
    psiphon_ldflags="-checklinkname=0"
    [[ -n "$ANDROID_PAGE_LDFLAGS" ]] && psiphon_ldflags="$psiphon_ldflags -extldflags=$ANDROID_PAGE_LDFLAGS"
    # Upstream Android/make.bash uses checklinkname=0 for anet's Android
    # interface enumeration, which references Go's IPv6 zone caches.
    (cd "$source_dir" && GOOS=android GOARCH="$ANDROID_GOARCH" GOARM="$ANDROID_GOARM" CGO_ENABLED=1 \
      CC="$toolchain/$ANDROID_CLANG" \
      go build -mod=vendor -trimpath -buildmode=pie \
        -ldflags "$psiphon_ldflags" -o "$output" ./DuruClient)
    ;;
  *) echo "usage: $0 [host|windows|android]" >&2; exit 1 ;;
esac

cp "$source_dir/LICENSE" "$build_root/LICENSE"
printf '%s %s\n' "$repository" "$revision" > "$build_root/SOURCE"
printf 'Built %s\n' "$output"
