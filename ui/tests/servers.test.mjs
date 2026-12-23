import { test } from "node:test";
import assert from "node:assert/strict";
import { serverRows } from "../src/servers.ts";
const feeds = [
  { names: ["West", "East"] },
  { names: ["West", "North", "Idle"] },
];
const results = new Map([
  ["0,0", { ping: 8, latency: null }],
  ["1,0", { ping: 50, latency: 90, score: 75 }],
  ["0,1", { ping: 20, latency: 150, score: 110 }],
]);
const ids = (sort, query = "") =>
  serverRows(feeds, results, query, sort).map((r) => r.key);
test("rank across all feeds, unknown before failed, preserve source indexes", () => {
  assert.deepEqual(ids("best"), ["1,0", "0,1", "1,1", "1,2", "0,0"]);
  assert.deepEqual(ids("latency", "WEst"), ["1,0", "0,0"]);
  assert.deepEqual(ids("ping").slice(0, 2), ["0,1", "1,0"]);
  assert.deepEqual(ids("original", "west"), ["0,0", "1,0"]);
  assert.deepEqual(ids("name", "foo"), []);
});
test("mixed subscription filters keep the original catalog positions", () => {
  const sources = [
    { names: ["West"], cores: ["xray"] },
    { names: ["West", "East"], cores: ["sing-box", "xray"] },
  ];
  const rows = serverRows(sources, results, "XRAY", "best", 1);
  assert.deepEqual(rows.map(({ key, core }) => [key, core]), [["1,1", "xray"]]);
});
