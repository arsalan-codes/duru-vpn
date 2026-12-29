import type { Snapshot, UiState } from "./types";

/**
 * System Tunnel failure surfacing + connect-phase detail.
 *
 * Engine contract (all optional, absent on older engines):
 * - `snapshot.tun_error`: exact TUN failure string from the engine.
 * - `snapshot.connect_phase`: free-form stage detail (e.g. the
 *   candidate currently being tried), when it is not just a phase token.
 * - `snapshot.connect_detail` / `snapshot.candidate`: same detail,
 *   more explicit spellings.
 * - `snapshot.stage_timings` / `snapshot.phase_timings`: per-stage
 *   durations, either `{stage: ms}` or `[{stage|name, ms|duration_ms}]`.
 *
 * Without `tun_error`, a failure is only inferred from explicit
 * failure markers in the current error / recent logs. A mere mention
 * of sing-box/wintun/administrator in a normal log line is NOT a
 * failure: healthy TUN startup logs those words routinely, and the
 * old regex warned "run as administrator" while the tunnel was still
 * bootstrapping (and already elevated).
 */

const KNOWN_PHASES = new Set([
  "starting",
  "installing_tun",
  "bootstrapping",
  "socks_ready",
  "installing_routes",
  "verifying",
  "connected",
  "waiting_network",
  "retrying",
]);

/** Phases where TUN may legitimately not be up yet. */
const IN_PROGRESS_PHASES = new Set([
  "starting",
  "installing_tun",
  "bootstrapping",
  "installing_routes",
  "verifying",
  "waiting_network",
  "retrying",
]);

const TUN_SUBJECT = String.raw`(?:system tunnel|tun|wintun|sing-box)`;
const FAILURE_WORD = String.raw`(?:fail(?:ed|ure)?|error|did not start|could not|unable|exited|denied|permission|requires? (?:administrator|elevation|admin)|not permitted|operation not permitted)`;

const FAILURE_PATTERNS: RegExp[] = [
  /CAP_NET_ADMIN/,
  new RegExp(String.raw`\b${TUN_SUBJECT}\b[^\n]{0,80}\b${FAILURE_WORD}\b`, "i"),
  new RegExp(String.raw`\b${FAILURE_WORD}\b[^\n]{0,80}\b${TUN_SUBJECT}\b`, "i"),
  /\brequires? (?:administrator|elevation|admin(?:istrator)? (?:rights|approval|privileges?))\b/i,
  /\baccess is denied\b[^\n]{0,80}\b(?:wintun|tun|adapter|interface)\b/i,
];

function clean(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const text = value.trim();
  return text ? text.slice(0, 400) : null;
}

/** First line carrying an explicit TUN failure marker, if any. */
export function tunFailureLine(lines: readonly string[]): string | null {
  for (let i = lines.length - 1; i >= 0; i -= 1) {
    const line = lines[i];
    if (FAILURE_PATTERNS.some((pattern) => pattern.test(line))) {
      return clean(line.replace(/^\[[^\]]*\]\s*/, ""));
    }
  }
  return null;
}

/**
 * Exact TUN failure to show, or null when there is no evidence TUN
 * failed. `tun_error` from the engine always wins; log inference is
 * suppressed while a connect is still in progress (a marker from a
 * previous attempt must not warn mid-bootstrap) and whenever TUN is
 * actually active.
 */
export function tunErrorFrom(data: Pick<UiState, "snapshot" | "error" | "logs" | "engine">): string | null {
  const snapshot = data.snapshot;
  if (snapshot?.tun?.active) return null;
  const exact = clean(snapshot?.tun_error) ?? clean(snapshot?.tun?.error);
  if (exact) return exact;
  if (data.error) {
    const fromError = tunFailureLine([data.error]);
    if (fromError) return fromError;
  }
  const phase = snapshot?.phase ?? null;
  const inProgress =
    data.engine === "starting" ||
    (phase != null && IN_PROGRESS_PHASES.has(phase)) ||
    snapshot?.state === "bootstrapping" ||
    snapshot?.state === "starting";
  if (inProgress && data.engine !== "error") return null;
  return tunFailureLine(data.logs.slice(-60));
}

/** True only when the failure itself points at missing elevation. */
export function tunErrorNeedsElevation(error: string | null): boolean {
  return (
    error != null &&
    /CAP_NET_ADMIN|administrator|elevation|access is denied|permission|not permitted/i.test(error)
  );
}

/** Startup phases that warrant their own progress label. Generic engine
 * startup ("starting"/"bootstrapping") keeps the familiar "Connecting",
 * route name or "Testing routes" copy instead, so an ordinary connect never
 * looks stuck on "Bootstrapping connection". */
export function isDetailedPhase(phase: string | null | undefined): boolean {
  return (
    phase === "installing_tun" ||
    phase === "socks_ready" ||
    phase === "installing_routes" ||
    phase === "verifying" ||
    phase === "waiting_network" ||
    phase === "retrying"
  );
}

/**
 * Per-candidate / per-stage detail for the connecting label, so a
 * long TUN/verify stage shows what is being tried instead of one static
 * "Installing system tunnel · 32s". Falls back to `auto_route`
 * (which the engine updates with the candidates still trying) and
 * then to the backend name; appends bootstrap percent when known.
 */
export function connectDetail(snapshot: Snapshot | null | undefined): string | null {
  if (!snapshot) return null;
  const connectPhase = clean(snapshot.connect_phase);
  const detail =
    clean(snapshot.connect_detail) ??
    clean(snapshot.candidate) ??
    (connectPhase && !KNOWN_PHASES.has(connectPhase) ? connectPhase : null) ??
    clean(snapshot.auto_route) ??
    (snapshot.backend && snapshot.backend !== "auto" ? snapshot.backend : null);
  const fraction = snapshot.bootstrap_fraction;
  const percent =
    snapshot.phase === "bootstrapping" &&
    typeof fraction === "number" &&
    fraction > 0 &&
    fraction < 1
      ? `${Math.round(fraction * 100)}%`
      : null;
  const parts = [detail, percent].filter(Boolean);
  return parts.length ? parts.join(" · ") : null;
}

function stageTimingLines(snapshot: Snapshot | null | undefined): string[] {
  const raw = snapshot?.stage_timings ?? snapshot?.phase_timings;
  if (!raw) return [];
  const entries: Array<[string, number]> = [];
  if (Array.isArray(raw)) {
    for (const item of raw) {
      const name = clean(item?.stage ?? item?.name);
      const ms = item?.ms ?? item?.duration_ms;
      if (name && typeof ms === "number" && Number.isFinite(ms)) entries.push([name, ms]);
    }
  } else if (typeof raw === "object") {
    for (const [name, ms] of Object.entries(raw)) {
      if (typeof ms === "number" && Number.isFinite(ms)) entries.push([name, ms]);
    }
  }
  return entries.map(([name, ms]) => `  ${name}: ${Math.round(ms)}ms`);
}

/** One-tap diagnostics block for bug reports; no settings/secrets. */
export function tunDiagnostics(data: UiState, tunError: string | null): string {
  const snapshot = data.snapshot;
  const lines = [
    "Duru VPN diagnostics",
    `version: ${data.version}`,
    `platform: ${data.platform}`,
    `elevated: ${data.elevated == null ? "unknown" : String(data.elevated)}`,
    `engine: ${data.engine}`,
    `state: ${snapshot?.state ?? "none"}`,
    `phase: ${snapshot?.phase ?? "none"}`,
    `connect_detail: ${connectDetail(snapshot) ?? "none"}`,
    `backend: ${snapshot?.backend ?? data.settings.backend}`,
    `auto_route: ${snapshot?.auto_route ?? "none"}`,
    `bootstrap_fraction: ${snapshot?.bootstrap_fraction ?? "none"}`,
    `tun_enabled: ${String(data.settings.tun_enabled)}`,
    `tun_active: ${snapshot?.tun ? String(snapshot.tun.active) : "unknown"}`,
    `tun_name: ${snapshot?.tun?.name || "none"}`,
    `tun_error: ${tunError ?? clean(snapshot?.tun_error) ?? "none"}`,
    `last_error: ${data.error ?? "none"}`,
    `config_path: ${data.config_path}`,
  ];
  const timings = stageTimingLines(snapshot);
  if (timings.length) lines.push("stage_timings:", ...timings);
  return lines.join("\n");
}
