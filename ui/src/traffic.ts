import type { Counters, LinkInfo, TunSnapshot, UiState } from "./types";

export function hasStats(link: LinkInfo): link is LinkInfo & Counters {
  return link.available !== false && link.rx != null && link.tx != null && link.packets != null;
}

// Linux counts packets from the kernel's perspective: TX on a TUN is
// outbound from apps, RX is inbound from the userspace forwarder.
export function desktopCounters(
  network: UiState["network"], tun: TunSnapshot | null | undefined, sampledAt: number,
): UiState["network"] {
  if (!network) return network;
  const interfaces = network.interfaces?.map(link => ({
    ...link, sampledAt, tunnel: !!tun?.active && link.name === tun.name,
  }));
  if (!tun?.active || !tun.name) return { ...network, sampledAt, interfaces };
  const tunnel = interfaces?.find(link => link.tunnel);
  return tunnel && hasStats(tunnel)
    ? { ...tunnel, interfaces }
    : { name: tun.name, tunnel: true, available: false, rx: 0, tx: 0, packets: 0, interfaces };
}

export type Reading = Counters & { at: number };
export type Totals = {
  rx: number;
  tx: number;
  packets: number;
  dropped: number;
};
export type History = Record<string, Totals>;
export const empty: Totals = { rx: 0, tx: 0, packets: 0, dropped: 0 };

export function delta(prev: Reading | null, next: Reading) {
  if (
    !prev ||
    prev.name !== next.name ||
    prev.counterId !== next.counterId ||
    next.at <= prev.at ||
    next.rx < prev.rx ||
    next.tx < prev.tx ||
    next.packets < prev.packets ||
    next.packetStats !== prev.packetStats
  )
    return null;
  const seconds = (next.at - prev.at) / 1000;
  const rx = next.rx - prev.rx;
  const tx = next.tx - prev.tx;
  return {
    rx,
    tx,
    packets: next.packets - prev.packets,
    perSecond: (next.packets - prev.packets) / seconds,
    seconds,
    dropped: Math.max(0, (next.dropped ?? 0) - (prev.dropped ?? 0)),
    at: next.at,
    down: rx / seconds,
    up: tx / seconds,
  };
}

export function sum(a: Totals, b: Totals): Totals {
  return {
    rx: a.rx + b.rx,
    tx: a.tx + b.tx,
    packets: a.packets + b.packets,
    dropped: a.dropped + b.dropped,
  };
}

export function day(date: Date) {
  return [
    date.getFullYear(),
    String(date.getMonth() + 1).padStart(2, "0"),
    String(date.getDate()).padStart(2, "0"),
  ].join("-");
}

export function period(history: History, range: string, now: Date) {
  const first = new Date(now);
  if (range === "Week")
    first.setDate(first.getDate() - ((first.getDay() + 6) % 7));
  if (range === "Month") first.setDate(1);
  const from = range === "All time" ? "" : day(first);
  const until = day(now);
  return Object.entries(history)
    .filter(([date]) => date >= from && date <= until)
    .reduce((total, [, value]) => sum(total, value), empty);
}

export function size(value: number) {
  const scale = Math.min(
    4,
    Math.floor(Math.log(Math.max(1, value)) / Math.log(1024)),
  );
  return (
    (value / 1024 ** scale).toFixed(scale ? 1 : 0) +
    " " +
    ["B", "KB", "MB", "GB", "TB"][scale]
  );
}

export type Stream = { id: string; start: number; end?: number };
export type StreamLog = {
  active: Stream[];
  completed: Stream[];
  count: number;
};
export const initial: StreamLog = { active: [], completed: [], count: 0 };
export function updateStreams(
  log: StreamLog,
  ids: string[],
  at: number,
): StreamLog {
  const active = new Map(log.active.map((item) => [item.id, item]));
  const live = new Set(ids);
  const ended = log.active
    .filter((item) => !live.has(item.id))
    .map((item) => ({ ...item, end: at }));
  return {
    active: [...live].map((id) => active.get(id) ?? { id, start: at }),
    completed: [...ended, ...log.completed].slice(0, 32),
    count: log.count + ended.length,
  };
}

// Tauri can publish two reads back-to-back or skip one while the VPN attaches.
// Keep the original baseline for bursts, rebase after sleep or a counter reset.
export function sampleCounters(previous: Reading | null, next: Reading | null) {
  if (
    !next ||
    ![next.at, next.rx, next.tx, next.packets, next.dropped ?? 0].every(
      (v) => Number.isFinite(v) && v >= 0,
    )
  )
    return { baseline: previous, point: null, reset: false };
  if (
    previous?.name === next.name && previous.counterId === next.counterId &&
    next.at - previous.at < 350
  )
    return { baseline: previous, point: null, reset: false };
  // Android identifies each TUN instance. After a sleep, keep its measured
  // byte delta for totals only. Unidentified interfaces may have been reused.
  const continuous = previous && (next.counterId != null || next.at - previous.at <= 15000);
  const point = continuous ? delta(previous, next) : null;
  return { baseline: next, point, reset: !point };
}

// Retain byte totals through background throttling but never draw the average
// over a suspended interval as if it were the current transfer rate.
export type TrafficPoint = NonNullable<ReturnType<typeof delta>>;
export type PlotPoint = { at: number; value: number; second?: number };
export const MAX_SAMPLE_MS = 4000;

export function timeWindow(samples: PlotPoint[], now: number, maxGap = MAX_SAMPLE_MS) {
  const values = samples.filter(p =>
    p.at >= now - 60_000 && p.at <= now && Number.isFinite(p.value) && p.value >= 0 &&
    (p.second == null || (Number.isFinite(p.second) && p.second >= 0))
  );
  const span = now - (values[0]?.at ?? now);
  const duration = span <= 15_000 ? 15_000 : span <= 30_000 ? 30_000 : 60_000;
  const max = values.reduce((n, p) => Math.max(n, p.value, p.second ?? 0), 1);
  // Rounded scale steps keep labels readable without cropping bursts.
  const unit = 10 ** Math.floor(Math.log10(max));
  const ceiling = ([1, 1.5, 2, 3, 5, 7.5, 10].find(n => n * unit >= max) ?? 10) * unit;
  const points = values.map(p => ({ ...p, x: 1 - (now - p.at) / duration }));
  const segments: (typeof points)[] = [];
  points.forEach((point, i) => {
    if (!i || point.at - points[i - 1].at > maxGap) segments.push([]);
    segments[segments.length - 1].push(point);
  });
  return { duration, ceiling, points, segments };
}

export function lossSummary(results: boolean[]) {
  const missed = results.filter(ok => !ok).length;
  return { missed, percent: results.length ? Math.round(100 * missed / results.length) : null };
}

/** Peak and mean of a plotted series (Speedify-style statistics row). */
export function seriesStats(values: number[]) {
  const clean = values.filter(v => Number.isFinite(v) && v >= 0);
  if (!clean.length) return { peak: 0, average: 0, peakIndex: -1 };
  let peak = 0, peakIndex = 0, sum = 0;
  clean.forEach((v, i) => { sum += v; if (v > peak) { peak = v; peakIndex = i; } });
  return { peak, average: sum / clean.length, peakIndex };
}

/** Smooth SVG path through points (Catmull-Rom → cubic Bézier), the
 *  flowing filled-area look of Speedify's traffic graph. */
export function smoothPath(points: { x: number; y: number }[]): string {
  if (!points.length) return "";
  if (points.length === 1) return `M${points[0].x},${points[0].y} h0.1`;
  let d = `M${points[0].x},${points[0].y}`;
  for (let i = 0; i < points.length - 1; i += 1) {
    const p0 = points[Math.max(0, i - 1)];
    const p1 = points[i];
    const p2 = points[i + 1];
    const p3 = points[Math.min(points.length - 1, i + 2)];
    const c1x = p1.x + (p2.x - p0.x) / 6;
    const c1y = p1.y + (p2.y - p0.y) / 6;
    const c2x = p2.x - (p3.x - p1.x) / 6;
    const c2y = p2.y - (p3.y - p1.y) / 6;
    d += ` C${c1x.toFixed(1)},${c1y.toFixed(1)} ${c2x.toFixed(1)},${c2y.toFixed(1)} ${p2.x},${p2.y}`;
  }
  return d;
}
