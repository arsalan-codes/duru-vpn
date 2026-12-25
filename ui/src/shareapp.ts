// Share-the-app QR target and APK architecture detection.
//
// The QR code shown in Settings encodes only this fixed public URL — no user
// data, no tokens. The page behind it (site/ in this repository, served by
// GitHub Pages) asks the GitHub API for the latest release at scan time, so
// the QR never goes stale and always offers the newest version. The same
// detection logic is mirrored in site/arch.js for that page; keep both in
// sync (ui/tests/shareapp.test.mjs checks parity).

export const SHARE_APP_URL = "https://arsalan-codes.github.io/duru-vpn/";
export const REPOSITORY_URL = "https://github.com/arsalan-codes/duru-vpn";
export const LATEST_RELEASE_URL = `${REPOSITORY_URL}/releases/latest`;

export type ApkArch = "arm64-v8a" | "armeabi-v7a" | "x86_64" | "universal";

export const APK_ARCHES: ApkArch[] = [
  "arm64-v8a",
  "armeabi-v7a",
  "x86_64",
  "universal",
];

export interface ArchHints {
  architecture?: string;
  bitness?: string;
  platform?: string;
}

export interface ArchGuess {
  arch: ApkArch;
  /** high = the browser stated it; medium = strong convention; low = fallback */
  confidence: "high" | "medium" | "low";
  reason: string;
}

/**
 * Best-effort APK architecture for the device that opened the download page.
 * Browsers rarely state the CPU architecture outright, so this layers
 * Client Hints (when present) over User-Agent tokens, and otherwise falls
 * back to arm64-v8a for Android (every mainstream phone since ~2017) with
 * the universal APK always offered as the safe manual choice.
 */
export function detectApkArch(userAgent: string, hints: ArchHints = {}): ArchGuess {
  const arch = (hints.architecture ?? "").toLowerCase();
  const bitness = (hints.bitness ?? "").trim();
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

  const ua = userAgent.toLowerCase();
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

/** Architecture encoded in a release asset name, or null for non-APK assets. */
export function assetArch(name: string): ApkArch | null {
  if (!name.toLowerCase().endsWith(".apk")) return null;
  for (const arch of APK_ARCHES) {
    if (name.includes(`-${arch}.apk`)) return arch;
  }
  return null;
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "—";
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB"];
  let value = bytes / 1024;
  let unit = units[0];
  for (let i = 1; i < units.length && value >= 1024; i += 1) {
    value /= 1024;
    unit = units[i];
  }
  return `${value >= 100 ? value.toFixed(0) : value.toFixed(1)} ${unit}`;
}
