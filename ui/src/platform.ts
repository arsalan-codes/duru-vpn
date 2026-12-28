import { tr } from "./i18n.ts";
import type { Platform, Snapshot } from "./types";

/**
 * Runtime platform handling. The backend reports `platform`; older backends
 * only sent the `mobile` boolean, so fall back to android/linux from that.
 * Windows must never be inferred from a build-time flag again.
 */
export function normalizePlatform(
  raw: unknown,
  mobile: boolean | undefined,
): Platform {
  if (raw === "android" || raw === "linux" || raw === "windows") return raw;
  return mobile ? "android" : "linux";
}

export function isDesktop(platform: Platform): boolean {
  return platform !== "android";
}

export function platformLabel(platform: Platform): string {
  return platform === "android"
    ? "Android"
    : platform === "windows"
      ? "Windows"
      : "Linux";
}

/**
 * Manual pause as the UI should show it. The engine snapshot's `paused`
 * field wins when present; older engines omit it, so fall back to the
 * pause flag the desktop backend reports through `trafficPaused`.
 */
export function trafficPausedFrom(
  snapshot: Pick<Snapshot, "paused" | "state"> | null | undefined,
  backendPaused: boolean | undefined,
): boolean {
  if (typeof snapshot?.paused === "boolean") return snapshot.paused;
  return Boolean(backendPaused);
}

/**
 * Desktop Pause is direct internet, unprotected, with the engine warm.
 * The warning copy lives here so the dashboard (and any future surface)
 * says exactly that instead of implying traffic is merely held.
 */
export const PAUSE_DIRECT_WARNING =
  "Direct internet — you are not protected by the VPN. The engine stays ready for a fast resume.";

/** "4:32" left until a timed pause auto-resumes, or null when there is
 * no pending deadline (indefinite pause, resumed, or already due). */
export function formatPauseCountdown(
  resumeAtMs: number | null | undefined,
  nowMs: number,
): string | null {
  if (!resumeAtMs || resumeAtMs <= nowMs) return null;
  const totalSeconds = Math.ceil((resumeAtMs - nowMs) / 1000);
  const minutes = Math.floor(totalSeconds / 60);
  const seconds = totalSeconds % 60;
  return `${minutes}:${String(seconds).padStart(2, "0")}`;
}

/** Normalize one per-process bypass entry: basename only, no paths. */
export function normalizeProcessName(raw: string): string {
  const trimmed = raw.trim().replace(/^"+|"+$/g, "");
  const base = trimmed.split(/[\\/]/).filter(Boolean).pop() ?? "";
  return base.trim();
}

export function validProcessName(raw: string): boolean {
  const name = normalizeProcessName(raw);
  return (
    name.length > 0 &&
    name.length <= 128 &&
    !/[\s\x00-\x1f\x7f]/.test(name) &&
    name !== "." &&
    name !== ".."
  );
}

/** Dedupe (case-insensitively, Windows-style) keeping the first spelling. */
export function normalizeProcesses(list: readonly string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const item of list) {
    const name = normalizeProcessName(item);
    const key = name.toLowerCase();
    if (!validProcessName(name) || seen.has(key)) continue;
    seen.add(key);
    out.push(name);
  }
  return out;
}

export function addProcess(list: readonly string[], raw: string): string[] {
  return normalizeProcesses([...list, raw]);
}

export function removeProcess(list: readonly string[], raw: string): string[] {
  const key = normalizeProcessName(raw).toLowerCase();
  return normalizeProcesses(list).filter(
    (name) => name.toLowerCase() !== key,
  );
}

/** Copy for the updater, per platform. Windows updates run the Setup.exe installer in place. */
export function updateCopy(platform: Platform): {
  installing: string;
  done: string;
  hint: string;
  action: string;
  finished: string;
} {
  if (platform === "android") {
    return {
      installing: tr("Opening the Android installer"),
      done: tr("Installer opened"),
      hint: tr("Android will ask you to approve the APK."),
      action: tr("Download and install"),
      finished: tr("Follow the Android installer to finish the update."),
    };
  }
  if (platform === "windows") {
    return {
      installing: tr("Installing the update — approve the Windows prompt if it appears"),
      done: tr("Update installed"),
      hint: tr("Windows updates install in place with the Setup installer and keep your settings. The installer is not code-signed yet, so SmartScreen may warn: choose More info, then Run anyway. If Windows asks for administrator approval, approve it to finish."),
      action: tr("Download and install update"),
      finished:
        tr("Duru VPN closes, updates in place and reopens with your settings kept."),
    };
  }
  return {
    installing: tr("Installing with pacman"),
    done: tr("Update installed"),
    hint: tr("In-app install requires Arch Linux, polkit and administrator approval. On other distributions, download the package or archive from the Releases page instead."),
    action: tr("Download and install"),
    finished: tr("Installed. Restart Duru VPN to use the new version."),
  };
}

/** Loss tab explanation when the current exit cannot carry UDP probes. */
export function lossUnavailableMessage(exitEngine: string | undefined): string {
  if (!exitEngine || exitEngine === "auto") {
    return tr("UDP loss testing needs an Aether or Proton exit. Auto is not on one right now — connect, or choose Aether or Proton VPN in Connection Mode.");
  }
  const label =
    exitEngine === "proton"
      ? "Proton VPN"
      : exitEngine.charAt(0).toUpperCase() + exitEngine.slice(1);
  return tr("UDP loss testing needs an Aether or Proton exit; {label} does not carry the UDP probes. Choose Aether or Proton VPN in Connection Mode to run it.", { label });
}
