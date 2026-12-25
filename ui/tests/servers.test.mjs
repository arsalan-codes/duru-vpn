import { test } from "node:test";
import assert from "node:assert/strict";
import {
  serverRows,
  classifyInput,
  splitSleeping,
  agoLabel,
} from "../src/servers.ts";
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
test("classify clipboard input without echoing it", () => {
  assert.equal(classifyInput("  https://example.com/sub?token=x \n"), "subscription");
  assert.equal(classifyInput("http://example.com/sub"), "http");
  assert.equal(classifyInput("vless://id@node.example:443#West"), "links");
  assert.equal(
    classifyInput("vless://a@h:443\ntrojan://b@h:443"),
    "links",
  );
  assert.equal(classifyInput('{"outbounds":[]}'), "json");
  assert.equal(classifyInput("[{\"type\":\"socks\"}]"), "json");
  assert.equal(
    classifyInput("dmxlc3M6Ly9pZEBub2RlLmV4YW1wbGU6NDQzI1dlc3Q="),
    "base64",
  );
  assert.equal(classifyInput("hello there, no servers here"), "unknown");
  assert.equal(classifyInput(""), "unknown");
});
test("sleeping servers rank last and split into their own group", () => {
  const health = new Map([
    ["1,0", { status: "suspended", latency: 90, ping: 50, score: 1 }],
    ["0,1", { status: "healthy", latency: 150, ping: 20, score: 110 }],
    ["1,1", { status: "unstable", latency: null, ping: null, score: 60000 }],
  ]);
  const rows = serverRows(feeds, results, "", "best", -1, health);
  assert.equal(rows[0].key, "0,1", "healthy beats sleeping despite score");
  assert.equal(rows.at(-1).key, "1,0");
  const { awake, sleeping } = splitSleeping(rows);
  assert.deepEqual(sleeping.map((r) => r.key), ["1,0"]);
  assert.ok(awake.every((r) => r.health?.status !== "suspended"));
});
test("ago labels", () => {
  const now = 1_000_000;
  assert.equal(agoLabel(0, now), "never");
  assert.equal(agoLabel(now - 30, now), "just now");
  assert.equal(agoLabel(now - 600, now), "10 min ago");
  assert.equal(agoLabel(now - 7200, now), "2 h ago");
  assert.equal(agoLabel(now - 172800, now), "2 d ago");
});
