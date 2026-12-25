// APK architecture detection for the download page.
// Mirror of ui/src/shareapp.ts — keep both in sync; the parity cases in
// ui/tests/shareapp.test.mjs import this file directly.
(function (global) {
  "use strict";

  var APK_ARCHES = ["arm64-v8a", "armeabi-v7a", "x86_64", "universal"];

  function detectApkArch(userAgent, hints) {
    hints = hints || {};
    var arch = String(hints.architecture || "").toLowerCase();
    var bitness = String(hints.bitness || "").trim();
    if (arch === "arm" && bitness === "64") {
      return { arch: "arm64-v8a", confidence: "high", reason: "Client Hints: ARM 64-bit" };
    }
    if (arch === "arm" && bitness === "32") {
      return { arch: "armeabi-v7a", confidence: "high", reason: "Client Hints: ARM 32-bit" };
    }
    if (arch === "x86" && bitness === "64") {
      return { arch: "x86_64", confidence: "high", reason: "Client Hints: x86 64-bit" };
    }
    if (arch === "x86" && bitness === "32") {
      return {
        arch: "universal",
        confidence: "medium",
        reason: "Client Hints: x86 32-bit has no dedicated APK; universal covers it",
      };
    }

    var ua = String(userAgent || "").toLowerCase();
    if (/aarch64|arm64/.test(ua)) {
      return { arch: "arm64-v8a", confidence: "high", reason: "User-Agent: arm64" };
    }
    if (/armv7|armv8l|armeabi/.test(ua)) {
      return { arch: "armeabi-v7a", confidence: "high", reason: "User-Agent: 32-bit ARM" };
    }
    if (/x86_64|amd64/.test(ua)) {
      return { arch: "x86_64", confidence: "high", reason: "User-Agent: x86_64" };
    }
    if (/i686|i386/.test(ua)) {
      return {
        arch: "universal",
        confidence: "medium",
        reason: "User-Agent: 32-bit x86 has no dedicated APK; universal covers it",
      };
    }
    if (/android/.test(ua)) {
      return {
        arch: "arm64-v8a",
        confidence: "low",
        reason:
          "Android without an architecture token: arm64-v8a covers mainstream phones since ~2017; universal is the safe fallback",
      };
    }
    return {
      arch: "universal",
      confidence: "low",
      reason: "Unknown device: universal APK works on every Android architecture",
    };
  }

  function assetArch(name) {
    if (!/\.apk$/i.test(name)) return null;
    for (var i = 0; i < APK_ARCHES.length; i += 1) {
      if (name.indexOf("-" + APK_ARCHES[i] + ".apk") !== -1) return APK_ARCHES[i];
    }
    return null;
  }

  function formatBytes(bytes) {
    if (!isFinite(bytes) || bytes < 0) return "—";
    if (bytes < 1024) return bytes + " B";
    var units = ["KB", "MB", "GB"];
    var value = bytes / 1024;
    var unit = units[0];
    for (var i = 1; i < units.length && value >= 1024; i += 1) {
      value /= 1024;
      unit = units[i];
    }
    return (value >= 100 ? value.toFixed(0) : value.toFixed(1)) + " " + unit;
  }

  var api = {
    APK_ARCHES: APK_ARCHES,
    detectApkArch: detectApkArch,
    assetArch: assetArch,
    formatBytes: formatBytes,
  };
  global.DuruArch = api;
  if (typeof module !== "undefined" && module.exports) module.exports = api;
})(typeof window !== "undefined" ? window : globalThis);
