import { tr, type Key, type Translate } from "./i18n.ts";
import type { UiState } from "./types";

export function errorText(error: unknown): string {
  const text =
    typeof error === "string"
      ? error
      : error instanceof Error
        ? error.message
        : String(error);
  return text.replace(/^Error:\s*/i, "").trim() || tr("unknown error");
}

export interface UptimeParts {
  h: number;
  m: number;
  s: number;
  total: number;
}

export function uptimeParts(startedAt?: number | null): UptimeParts | null {
  if (!startedAt) return null;
  const total = Math.max(0, Math.floor(Date.now() / 1000) - startedAt);
  return {
    h: Math.floor(total / 3600),
    m: Math.floor(total / 60) % 60,
    s: total % 60,
    total,
  };
}

export function formatUptime(t: Translate, startedAt?: number | null): string {
  const parts = uptimeParts(startedAt);
  if (!parts) return t("uptime.na");
  if (parts.h > 0) return t("uptime.hm", { h: parts.h, m: parts.m });
  if (parts.total >= 60) return t("uptime.ms", { m: parts.m, s: parts.s });
  return t("uptime.s", { s: parts.s });
}

export interface EngineInfo {
  engine: UiState["engine"];
  state: string;
  blocked: boolean;
  active: boolean;
  ready: boolean;
  fraction: number;
}

export function engineInfo(data: UiState): EngineInfo {
  const blocked = Boolean(data.snapshot?.blocked);
  const state =
    (data.engine === "starting" || data.engine === "external") && blocked
      ? "blocked"
      : data.engine;
  return {
    engine: data.engine,
    state,
    blocked,
    active:
      data.engine === "running" ||
      data.engine === "starting" ||
      data.engine === "external",
    ready: data.engine === "running" || (data.engine === "external" && data.snapshot?.state === "ready"),
    fraction:
      data.engine === "running"
        ? 1
        : Math.min(1, Math.max(0, data.snapshot?.bootstrap_fraction ?? 0)),
  };
}

export function stateLabel(t: Translate, state: string): string {
  return t(`state.${state}.short` as Key);
}

export function parseListen(value: string): {
  ok: boolean;
  loopback: boolean;
  host: string;
} {
  const trimmed = value.trim();
  const v6 = /^\[([0-9a-fA-F:.]+)\]:(\d{1,5})$/.exec(trimmed);
  const v4 = /^([0-9a-zA-Z.-]+):(\d{1,5})$/.exec(trimmed);
  const match = v6 ?? v4;
  if (!match) return { ok: false, loopback: false, host: "" };
  const port = Number(match[2]);
  if (!Number.isFinite(port) || port < 1 || port > 65535) {
    return { ok: false, loopback: false, host: match[1] };
  }

  const host = match[1].toLowerCase();
  const ipv4 =
    /^(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)$/.test(
      host,
    );
  const okHost = v6 ? host.includes(":") : ipv4 || host === "localhost";
  if (!okHost) {
    return { ok: false, loopback: false, host };
  }

  const loopback =
    host === "localhost" || host === "::1" || host.startsWith("127.");
  return { ok: true, host, loopback };
}

export interface LogParts {
  time: string | null;
  level: string | null;
  message: string;
  raw: string;
}

export function parseLogLine(line: string): LogParts {
  const match =
    /^(\d{4}-\d{2}-\d{2}T[\d:.]+Z?)\s+(TRACE|DEBUG|INFO|WARN|ERROR)\s+(.*)$/.exec(
      line,
    );
  if (!match) return { time: null, level: null, message: line, raw: line };
  return {
    time: match[1].slice(11, 19),
    level: match[2],
    message: match[3],
    raw: line,
  };
}

export async function copyText(value: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(value);
    return true;
  } catch {
    // Fall back to the legacy path for webviews without clipboard access.
  }
  try {
    const area = document.createElement("textarea");
    area.value = value;
    area.setAttribute("readonly", "");
    area.style.position = "fixed";
    area.style.opacity = "0";
    document.body.appendChild(area);
    area.select();
    const ok = document.execCommand("copy");
    area.remove();
    return ok;
  } catch {
    return false;
  }
}
