import type { Counters } from "./types";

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
    next.at <= prev.at ||
    next.rx < prev.rx ||
    next.tx < prev.tx ||
    next.packets < prev.packets
  )
    return null;
  const seconds = (next.at - prev.at) / 1000;
  const rx = next.rx - prev.rx;
  const tx = next.tx - prev.tx;
  return {
    rx,
    tx,
    packets: next.packets - prev.packets,
    perSecond: Math.round((next.packets - prev.packets) / seconds),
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
    previous?.name === next.name &&
    next.at - previous.at < 350 &&
    next.at >= previous.at
  )
    return { baseline: previous, point: null, reset: false };
  const point =
    previous && next.at - previous.at <= 15000 ? delta(previous, next) : null;
  return { baseline: next, point, reset: !point };
}
