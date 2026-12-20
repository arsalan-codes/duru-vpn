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
