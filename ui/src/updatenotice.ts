import type { UpdateInfo } from "./types";

/**
 * In-app update notice logic.
 *
 * On startup (and when the app comes back to the foreground) the latest
 * official GitHub release is checked at most once every CHECK_INTERVAL_MS.
 * If it is newer than the installed build, a compact, dismissible card is
 * shown. Closing the card silences that exact version forever; "Later"
 * snoozes it for SNOOZE_MS. A newer release always shows again. The check
 * sends no user data: it is a plain read of the public release metadata
 * performed by the backend, and only official repository links are used.
 */

export const UPDATE_NOTICE_KEY = "duru-vpn.update-notice";
export const CHECK_INTERVAL_MS = 6 * 60 * 60 * 1000;
export const SNOOZE_MS = 24 * 60 * 60 * 1000;

/** The official download page; it picks the right file per platform/arch. */
export const UPDATE_DOWNLOAD_URL = "https://arsalan-codes.github.io/duru-vpn/";

export interface PendingUpdate {
  tag: string;
  name?: string;
  notes?: string;
  published_at?: string;
  size?: number;
  file?: string;
  url?: string;
}

export interface UpdateNoticeState {
  autoCheck: boolean;
  lastCheckAt: number;
  dismissedTag: string | null;
  snoozeTag: string | null;
  snoozeUntil: number;
  pending: PendingUpdate | null;
}

export const defaultNoticeState: UpdateNoticeState = {
  autoCheck: true,
  lastCheckAt: 0,
  dismissedTag: null,
  snoozeTag: null,
  snoozeUntil: 0,
  pending: null,
};

type StorageLike = Pick<Storage, "getItem" | "setItem">;

function browserStorage(): StorageLike | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

export function loadNoticeState(
  storage: StorageLike | null = browserStorage(),
): UpdateNoticeState {
  try {
    const raw = storage?.getItem(UPDATE_NOTICE_KEY);
    if (!raw) return { ...defaultNoticeState };
    const parsed = JSON.parse(raw) as Partial<UpdateNoticeState>;
    return {
      autoCheck: parsed.autoCheck !== false,
      lastCheckAt: Number(parsed.lastCheckAt) || 0,
      dismissedTag:
        typeof parsed.dismissedTag === "string" ? parsed.dismissedTag : null,
      snoozeTag:
        typeof parsed.snoozeTag === "string" ? parsed.snoozeTag : null,
      snoozeUntil: Number(parsed.snoozeUntil) || 0,
      pending:
        parsed.pending && typeof parsed.pending.tag === "string"
          ? parsed.pending
          : null,
    };
  } catch {
    return { ...defaultNoticeState };
  }
}

export function saveNoticeState(
  state: UpdateNoticeState,
  storage: StorageLike | null = browserStorage(),
): void {
  try {
    storage?.setItem(UPDATE_NOTICE_KEY, JSON.stringify(state));
  } catch {
    // Storage may be unavailable; the notice simply re-checks next launch.
  }
}

/** Parse a stable release tag like "v0.9.11-1" (a bare "0.9.11" is rev 1). */
export function parseReleaseTag(
  tag: string | null | undefined,
): { parts: [number, number, number]; rev: number } | null {
  if (!tag) return null;
  const match = /^v?(\d+)\.(\d+)\.(\d+)(?:-(\d+))?$/.exec(tag.trim());
  if (!match) return null;
  const rev = match[4] === undefined ? 1 : Number(match[4]);
  if (!Number.isSafeInteger(rev) || rev <= 0) return null;
  return {
    parts: [Number(match[1]), Number(match[2]), Number(match[3])],
    rev,
  };
}

/** -1, 0 or 1; unparseable tags sort below every real release. */
export function compareReleaseTags(
  a: string | null | undefined,
  b: string | null | undefined,
): number {
  const left = parseReleaseTag(a);
  const right = parseReleaseTag(b);
  if (!left && !right) return 0;
  if (!left) return -1;
  if (!right) return 1;
  for (let i = 0; i < 3; i += 1) {
    if (left.parts[i] !== right.parts[i]) {
      return left.parts[i] < right.parts[i] ? -1 : 1;
    }
  }
  if (left.rev === right.rev) return 0;
  return left.rev < right.rev ? -1 : 1;
}

export function isNewerRelease(
  tag: string | null | undefined,
  current: string | null | undefined,
): boolean {
  return compareReleaseTags(tag, current) > 0;
}

/** Only links inside the official repository may ever be opened. */
export function isOfficialReleaseUrl(url: string | null | undefined): boolean {
  if (!url) return false;
  try {
    const parsed = new URL(url);
    return (
      parsed.protocol === "https:" &&
      parsed.hostname === "github.com" &&
      (parsed.pathname === "/arsalan-codes/duru-vpn" ||
        parsed.pathname.startsWith("/arsalan-codes/duru-vpn/"))
    );
  } catch {
    return false;
  }
}

/** Whether an automatic check is due right now. */
export function shouldCheck(state: UpdateNoticeState, now: number): boolean {
  if (!state.autoCheck) return false;
  return now - state.lastCheckAt >= CHECK_INTERVAL_MS;
}

/**
 * Whether the pending update card should be visible: it must be newer than
 * the installed build, not dismissed for this exact version, and not inside
 * a "Later" snooze for this exact version.
 */
export function shouldShowNotice(
  state: UpdateNoticeState,
  installedVersion: string,
  now: number,
): boolean {
  const pending = state.pending;
  if (!pending) return false;
  if (!isNewerRelease(pending.tag, installedVersion)) return false;
  if (pending.url && !isOfficialReleaseUrl(pending.url)) return false;
  if (state.dismissedTag === pending.tag) return false;
  if (state.snoozeTag === pending.tag && now < state.snoozeUntil) return false;
  return true;
}

/** Fold a backend check result into the persisted notice state. */
export function recordCheckResult(
  state: UpdateNoticeState,
  info: UpdateInfo,
  now: number,
): UpdateNoticeState {
  return {
    ...state,
    lastCheckAt: now,
    pending: info.available
      ? {
          tag: info.tag,
          name: info.name,
          notes: info.notes,
          published_at: info.published_at,
          size: info.size,
          file: info.file,
          url: info.url,
        }
      : null,
  };
}

/** Close button: never nag about this version again. */
export function dismissNotice(
  state: UpdateNoticeState,
  tag: string,
): UpdateNoticeState {
  return { ...state, dismissedTag: tag, snoozeTag: null, snoozeUntil: 0 };
}

/** "Later" button (and after tapping Download): remind again tomorrow. */
export function snoozeNotice(
  state: UpdateNoticeState,
  tag: string,
  now: number,
): UpdateNoticeState {
  return { ...state, snoozeTag: tag, snoozeUntil: now + SNOOZE_MS };
}

/** Short plain-text highlights from markdown release notes. */
export function summarizeNotes(
  notes: string | null | undefined,
  maxItems = 2,
): string[] {
  if (!notes) return [];
  const items: string[] = [];
  for (const raw of notes.replace(/\r\n?/g, "\n").split("\n")) {
    if (items.length >= maxItems) break;
    let line = raw.trim();
    if (!line || line.startsWith("```") || line.startsWith("|")) continue;
    if (/^#{1,6}\s/.test(line)) continue;
    line = line.replace(/^[-*+]\s+/, "").replace(/^\d+[.)]\s+/, "");
    line = line
      .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
      .replace(/\*\*([^*]+)\*\*/g, "$1")
      .replace(/`([^`]+)`/g, "$1")
      .replace(/\s+/g, " ")
      .trim();
    if (line.length < 4) continue;
    items.push(line.length > 110 ? `${line.slice(0, 107).trimEnd()}…` : line);
  }
  return items;
}
