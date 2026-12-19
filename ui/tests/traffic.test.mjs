import test from "node:test";
import assert from "node:assert/strict";
import { delta, period, initial, updateStreams } from "../src/traffic.ts";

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
