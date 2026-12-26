import test from "node:test";
import assert from "node:assert/strict";
import { delta, period, initial, updateStreams, seriesStats, smoothPath } from "../src/traffic.ts";

test("counter resets and interface switches start a fresh sample", () => {
  const base = { name: "wlan0", rx: 10, tx: 22, packets: 5, at: 1 };
  const next = { ...base, rx: 1010, tx: 2022, at: 2001 };
  assert.equal(delta(base, next).down, 500);
  assert.equal(delta(base, next).up, 1000);
  assert.equal(delta(base, { ...next, name: "eth0" }), null);
  assert.equal(delta(base, { ...next, rx: 1 }), null);
  assert.equal(delta(null, next), null);
});
test("local calendar totals handle weeks spanning months", () => {
  const history = Object.fromEntries(
    ["2026-03-29", "2026-03-31", "2026-04-01", "2026-04-02"].map((d) => [
      d,
      { rx: 1, tx: 0, packets: 0, dropped: 0 },
    ]),
  );
  const now = new Date(2026, 3, 2);
  assert.deepEqual(
    ["Today", "Week", "Month", "All time"].map(
      (r) => period(history, r, now).rx,
    ),
    [1, 3, 2, 4],
  );
});
test("a sampled socket closes once and keeps its start time", () => {
  const first = updateStreams(initial, ["a", "b"], 100);
  const end = updateStreams(updateStreams(first, ["b"], 200), ["b"], 300);
  assert.equal(end.count, 1);
  assert.equal(end.active[0].start, 100);
  assert.equal(end.completed[0].end, 200);
});

import { sampleCounters } from "../src/traffic.ts";
import { flag } from "../src/countries.ts";
test("rate samples survive gaps, duplicate reads and reset after sleep", () => {
  const base = { name: "wlan0", at: 500, rx: 0, tx: 0, packets: 0 };
  for (const next of [
    null,
    { ...base, rx: NaN },
    { ...base, at: 550, rx: 100 },
  ]) {
    const result = sampleCounters(base, next);
    assert.equal(result.baseline, base);
    assert.equal(result.reset, false);
  }
  const sample = sampleCounters(base, {
    ...base,
    at: 2500,
    rx: 800,
    packets: 10,
  });
  assert.equal(sample.point.down, 400);
  assert.equal(sample.point.perSecond, 5);
  assert.equal(sampleCounters(base, { ...base, at: 20500 }).reset, true);
  assert.equal(sampleCounters(base, { ...base, name: "wwan0" }).reset, true);
});
test("country indicators only accept known-format region codes", () => {
  assert.equal(flag("CA"), "🇨🇦");
  assert.equal(flag("DE"), "🇩🇪");
  assert.equal(flag("XX"), "🌐");
  assert.equal(flag(""), "🌐");
});

import { desktopCounters, lossSummary, timeWindow } from "../src/traffic.ts";

test("the active TUN wins over the default route without substituting physical traffic", () => {
  const wifi = { name: "wlan0", rx: 12000, tx: 7000, packets: 70, primary: true };
  const tun = { name: "duru0", rx: 1300, tx: 500, packets: 3 };
  const network = { ...wifi, interfaces: [wifi, tun] };
  const active = { active: true, name: "duru0" };
  const selected = desktopCounters(network, active, 2500);
  assert.equal(selected.name, tun.name);
  assert.equal(selected.rx, 1300);
  assert.equal(selected.tx, 500);
  assert.equal(selected.tunnel, true);
  assert.equal(selected.interfaces[0].tunnel, false);
  assert.equal(selected.interfaces[0].sampledAt, 2500);
  assert.equal(desktopCounters(network, null, 2500).name, wifi.name);
  const missing = desktopCounters({ ...wifi, interfaces: [wifi] }, active, 2800);
  assert.equal(missing.available, false);
  assert.equal(missing.name, tun.name);
});

test("rates use fractional seconds and ignore out-of-order native samples", () => {
  const base = { name: "VPN tunnel", at: 1000, rx: 0, tx: 0, packets: 0 };
  assert.equal(sampleCounters(base, { ...base, at: 700, rx: 900 }).baseline, base);
  const next = { ...base, at: 2600, rx: 640, tx: 160, packets: 1 };
  const { point } = sampleCounters(base, next);
  assert.equal(point.down, 400);
  assert.equal(point.up, 100);
  assert.equal(point.perSecond, 0.625);
  assert.equal(sampleCounters(base, { ...next, packetStats: false }).reset, true);
  assert.equal(sampleCounters(base, { ...next, at: 9500 }).point.rx, 640);
});

test("plot respects elapsed time, invalid samples, upload peaks and idle traffic", () => {
  const { points, duration, ceiling, segments } = timeWindow([
    { at: 9999, value: 1000000 },
    { at: 10000, value: 10 },
    { at: 40000, value: 5, second: 840 },
    { at: 43000, value: -1 },
    { at: 44000, value: NaN },
    { at: 45000, value: 7, second: Infinity },
    { at: 67000, value: 3 },
    { at: 70000, value: 0 },
    { at: 70001, value: 5000 },
  ], 70000);
  assert.equal(duration, 60000);
  assert.deepEqual(points.map(p => p.x), [0, 0.5, 0.95, 1]);
  assert.deepEqual(segments.map(s => s.length), [1, 1, 2]);
  assert.equal(ceiling, 1000);
  assert.equal(timeWindow([{ at: 0, value: 0 }], 0).ceiling, 1);
});

test("latency uses its own sampling cadence and plots gaps without interpolation", () => {
  const values = [0, 6000, 12000, 28000].map(at => ({ at, value: 95 }));
  assert.equal(timeWindow(values, 12000).duration, 15000);
  const latency = timeWindow(values, 28000, 15000);
  assert.equal(latency.duration, 30000);
  assert.deepEqual(latency.segments.map(s => s.length), [3, 1]);
  assert.equal(timeWindow(values, 100000).points.length, 0);
});

test("UDP loss is only measured from completed probes", () => {
  assert.deepEqual(lossSummary([]), { missed: 0, percent: null });
  assert.deepEqual(lossSummary([true, false, true]), { missed: 1, percent: 33 });
  assert.deepEqual(lossSummary([false, false]), { missed: 2, percent: 100 });
});

test("sleep preserves byte totals only for the same tunnel instance", () => {
  const base = { name: "VPN tunnel", counterId: 1, at: 1000, rx: 100, tx: 50, packets: 3 };
  const awake = { ...base, at: 91000, rx: 600, tx: 70, packets: 8 };
  const { point } = sampleCounters(base, awake);
  assert.equal(point.rx, 500);
  assert.equal(point.seconds, 90);
  const replacement = { ...awake, at: 2200, counterId: 2 };
  assert.equal(sampleCounters(base, replacement).reset, true);
  assert.equal(sampleCounters(base, replacement).point, null);
});

test("chart statistics report peak and average", () => {
  assert.deepEqual(seriesStats([10, 30, 20]), { peak: 30, average: 20, peakIndex: 1 });
  assert.deepEqual(seriesStats([]), { peak: 0, average: 0, peakIndex: -1 });
});

test("smooth chart path flows through every point", () => {
  const d = smoothPath([{x:0,y:90},{x:100,y:40},{x:200,y:60}]);
  assert.ok(d.startsWith("M0,90"));
  assert.ok(d.includes("200,60"));
  assert.equal(smoothPath([]), "");
});
