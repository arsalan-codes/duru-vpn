export type Sample = {
  id: [number, number];
  ping: number | null;
  latency: number | null;
  score: number;
  time: number;
};
export type ServerStatus =
  | "unknown"
  | "checking"
  | "healthy"
  | "slow"
  | "unstable"
  | "suspended";
export type Health = {
  id: [number, number];
  status: ServerStatus;
  reason: string | null;
  last_ok: number;
  last_fail: number;
  next_test_at: number;
  time: number;
  ping: number | null;
  latency: number | null;
  score: number;
};
export type Usage = { upload: number; download: number; total: number; expire: number };
export type Feed = {
  cores?: string[];
  protocols?: string[];
  names: string[];
  skipped: number;
  remote: boolean;
  title?: string | null;
  updated_at?: number;
  update_interval_h?: number | null;
  support_url?: string | null;
  web_page_url?: string | null;
  usage?: Usage | null;
};

/** Used/remaining/percent for a subscription usage header. */
export function usageSummary(usage?: Usage | null) {
  if (!usage) return null;
  const used = usage.upload + usage.download;
  const unlimited = usage.total <= 0;
  return {
    used,
    total: usage.total,
    remaining: unlimited ? null : Math.max(0, usage.total - used),
    percent: unlimited ? null : Math.min(100, Math.round((used / usage.total) * 100)),
    expire: usage.expire,
  };
}

/** "expired" | "soon" (<= 3 days) | "ok" | "none" for an expiry stamp. */
export function expiryState(expire: number, now = Date.now() / 1000) {
  if (!expire) return "none" as const;
  if (expire <= now) return "expired" as const;
  if (expire - now <= 3 * 86_400) return "soon" as const;
  return "ok" as const;
}

export function daysLeft(expire: number, now = Date.now() / 1000) {
  return Math.max(0, Math.ceil((expire - now) / 86_400));
}

export type InputKind = "subscription" | "http" | "links" | "base64" | "json" | "unknown";
/** Mirror of the backend clipboard classification, for instant feedback.
 *  The backend re-checks everything; this never sees stored secrets. */
export function classifyInput(text: string): InputKind {
  const s = text.trim().replace(/^\uFEFF/, "").trim();
  if (!s) return "unknown";
  if (!/\s/.test(s)) {
    if (s.startsWith("https://")) return "subscription";
    if (s.startsWith("http://")) return "http";
  }
  if (s.startsWith("{") || s.startsWith("[")) return "json";
  if (s.includes("://")) return "links";
  if (s.length >= 16 && /^[A-Za-z0-9+/=_-]+$/.test(s.replace(/\s+/g, ""))) return "base64";
  return "unknown";
}
export const inputKindLabel = (kind: string, count: number) =>
  kind === "subscription"
    ? "Subscription link"
    : kind === "json"
      ? "Server JSON"
      : kind === "base64"
        ? "Encoded subscription"
        : count === 1
          ? "Single server config"
          : "Server configs";

export const statusLabel = (status: ServerStatus) =>
  ({
    unknown: "Not tested yet",
    checking: "Checking…",
    healthy: "Healthy",
    slow: "Slow",
    unstable: "Unstable",
    suspended: "Sleeping",
  })[status];
export const reasonLabel = (reason: string | null) =>
  reason
    ? ({
        dns: "name lookup failed",
        tcp: "server unreachable",
        tls: "TLS failed",
        handshake: "handshake failed",
        http: "no HTTP response",
        timeout: "timed out",
      }[reason] ?? reason)
    : "";
export function agoLabel(unixSeconds: number, now = Date.now() / 1000) {
  if (!unixSeconds) return "never";
  const diff = Math.max(0, Math.floor(now - unixSeconds));
  if (diff < 60) return "just now";
  if (diff < 3600) return Math.floor(diff / 60) + " min ago";
  if (diff < 86400) return Math.floor(diff / 3600) + " h ago";
  return Math.floor(diff / 86400) + " d ago";
}

const statusRank = (status?: ServerStatus) =>
  status === "healthy" || status === "slow"
    ? 0
    : status === "unstable"
      ? 2
      : status === "suspended"
        ? 3
        : 1;

export function serverRows(
  feeds: Feed[],
  results: Map<string, Sample>,
  query: string,
  sort: string,
  list = -1,
  health?: Map<string, Health>,
) {
  const needle = query.trim().toLowerCase();
  const rows = feeds
    .flatMap((f, i) =>
      f.names.map((name, j) => {
        const key = [i, j].join(",");
        const sample = results.get(key);
        const state = health?.get(key);
        const latency = sample?.latency ?? state?.latency ?? null;
        const value =
          latency == null
            ? Infinity
            : sort === "ping"
              ? (sample?.ping ?? state?.ping ?? Infinity)
              : sort === "latency"
                ? latency
                : (sample?.score ?? state?.score ?? Infinity);
        return { i, j, key, name, core: f.cores?.[j], protocol: f.protocols?.[j], sample, health: state, value };
      }),
    )
    .filter((row) => (list < 0 || row.i === list) &&
      (row.name.toLowerCase().includes(needle) || row.core?.toLowerCase().includes(needle) || row.protocol?.toLowerCase().includes(needle)));
  if (sort === "name") rows.sort((a, b) => a.name.localeCompare(b.name));
  else if (sort !== "original")
    rows.sort(
      (a, b) =>
        // Sleeping servers never outrank live ones in "best" order.
        (sort === "best"
          ? statusRank(a.health?.status) - statusRank(b.health?.status)
          : 0) ||
        a.value - b.value ||
        Number(!!a.sample) - Number(!!b.sample),
    );
  return rows;
}

/** Split rows into the main list and the folded sleeping group. */
export function splitSleeping<T extends { health?: Health }>(rows: T[]) {
  const awake: T[] = [],
    sleeping: T[] = [];
  for (const row of rows)
    (row.health?.status === "suspended" ? sleeping : awake).push(row);
  return { awake, sleeping };
}
