# Pluggable-transport binaries on Android

Android does not let an app execute files from its data directory. Tor Browser
for Android solves this by shipping the pluggable-transport clients as
`lib<name>.so` files inside the APK's `lib/arm64-v8a/` directory: the package
manager extracts them into `nativeLibraryDir`, where execution is allowed.
Duru VPN uses the same mechanism.

The two files in `jniLibs/arm64-v8a/` were extracted unmodified from the
official Tor Browser for Android 16.0.4 (aarch64) APK:

- Source: `tor-browser-android-aarch64-16.0.4.apk`
- URL: https://archive.torproject.org/tor-package-archive/torbrowser/16.0.4/tor-browser-android-aarch64-16.0.4.apk
- APK SHA-256: `3d451868886e53a6443605b2cee6f782c61c84343b023f9ef0eb9220a1adc00a`

| File | APK entry | SHA-256 | Role |
| --- | --- | --- | --- |
| `libLyrebird.so` | `lib/arm64-v8a/libLyrebird.so` | `7386c845289e1df7ac0f8c143b9492e04d215971e4e812906c669080a7533f71` | obfs4, WebTunnel, Snowflake, meek_lite |
| `libConjure.so` | `lib/arm64-v8a/libConjure.so` | `48076b93a7247bff1bc638a5daac6ea8b5a351120148ac15ba811143709204d9` | Conjure (optional, custom bridges only) |

Both are AArch64 ELF PIE executables built for Android 26+. The APK is built
for `arm64-v8a`; the files carry their original Tor Browser provenance and
are not needed for Tor's built-in (non-pluggable) transports.

## Other ABIs (armeabi-v7a, x86_64)

The `armeabi-v7a` and `x86_64` copies are not committed; they are fetched
at build time by `packaging/android/fetch-pt.sh` from the official Tor
Browser for Android 16.0.4 APKs for those architectures, verified against
these pinned APK SHA-256 hashes (matching Tor's published `sha256sums`):

| ABI | Source APK | APK SHA-256 | Entries taken |
| --- | --- | --- | --- |
| `armeabi-v7a` | `tor-browser-android-armv7-16.0.4.apk` | `627a84add32a16f382f6aa8ee397463783ea2273799078a269c243434614a91c` | `lib/armeabi-v7a/libLyrebird.so`, `lib/armeabi-v7a/libConjure.so` |
| `x86_64` | `tor-browser-android-x86_64-16.0.4.apk` | `ba74e4847c8aafc4b5755b21295727d27496677bbb315409ddecdb1f7eaf70f2` | `lib/x86_64/libLyrebird.so` only |

Tor Browser ships no Conjure binary for x86_64, so the x86_64 APK has no
`libConjure.so` and Conjure bridges stay unavailable on that ABI
(`pt_available()` already treats a missing PT binary as unavailable).
The fetch script also re-verifies the committed arm64-v8a copies against
the pinned aarch64 APK and refuses to overwrite a differing file.
