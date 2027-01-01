import { readFileSync } from "node:fs";
import test from "node:test";
import assert from "node:assert/strict";
import {
  chainHopOptions,
  connectedSeconds,
  formatConnectedTime,
  killSwitchLabel,
  pauseKind,
  dnsProviderLabel,
  routeHealthNote,
  validChain,
} from "../src/uiux.ts";

test("pause is direct on every platform, blocked only under lockdown", () => {
  assert.equal(pauseKind({ mobile: false }), "direct");
  assert.equal(pauseKind({ mobile: true, lockdown: false }), "direct");
  assert.equal(pauseKind({ mobile: true, lockdown: null }), "direct");
  assert.equal(pauseKind({ mobile: true, lockdown: true }), "blocked");
  // The native service report wins over inference.
  assert.equal(
    pauseKind({ mobile: true, lockdown: true, direct: true }),
    "direct",
  );
  assert.equal(
    pauseKind({ mobile: true, lockdown: false, direct: false }),
    "blocked",
  );
});

test("kill switch never reads plain On in local proxy mode", () => {
  assert.equal(
    killSwitchLabel({ mobile: false, tunEnabled: false, killSwitch: true }),
    "Inactive · needs System Tunnel",
  );
  assert.equal(
    killSwitchLabel({ mobile: false, tunEnabled: false, killSwitch: false }),
    "Off · needs System Tunnel",
  );
  assert.equal(
    killSwitchLabel({ mobile: false, tunEnabled: true, killSwitch: true }),
    "On",
  );
  assert.equal(
    killSwitchLabel({
      mobile: true,
      tunEnabled: true,
      killSwitch: false,
      lockdown: true,
    }),
    "On",
  );
  assert.equal(
    killSwitchLabel({
      mobile: true,
      tunEnabled: true,
      killSwitch: false,
      lockdown: null,
    }),
    "Check Android",
  );
});

const desktop = { platform: "windows", tunEnabled: true, bridgesEnabled: false };

test("chain builder disables impossible hops with reasons", () => {
  const second = chainHopOptions({
    ...desktop,
    position: 1,
    chosen: ["lantern"],
  });
  const proton = second.find((option) => option.name === "proton");
  assert.equal(proton.disabled, true);
  assert.match(proton.note, /cannot follow Lantern/);
  const lanternAgain = chainHopOptions({
    ...desktop,
    position: 1,
    chosen: ["tor"],
  }).find((option) => option.name === "tor");
  assert.equal(lanternAgain.disabled, true);

  const afterAether = chainHopOptions({
    ...desktop,
    position: 1,
    chosen: ["aether"],
  }).find((option) => option.name === "proton");
  assert.equal(afterAether.disabled, false);

  const bridges = chainHopOptions({
    ...desktop,
    bridgesEnabled: true,
    position: 1,
    chosen: ["aether"],
  }).find((option) => option.name === "tor");
  assert.equal(bridges.disabled, true);
  assert.match(bridges.note, /first hop/);
});

test("linux system tunnel chain is only aether to proton", () => {
  const linux = { platform: "linux", tunEnabled: true, bridgesEnabled: false };
  const first = chainHopOptions({ ...linux, position: 0, chosen: [] });
  assert.deepEqual(
    first.filter((option) => !option.disabled).map((option) => option.name),
    ["aether"],
  );
  const second = chainHopOptions({
    ...linux,
    position: 1,
    chosen: ["aether"],
  });
  assert.deepEqual(
    second.filter((option) => !option.disabled).map((option) => option.name),
    ["proton"],
  );
  assert.equal(validChain({ ...linux, chain: ["aether", "proton"] }), true);
  assert.equal(validChain({ ...linux, chain: ["tor", "aether"] }), false);
  assert.equal(
    validChain({ ...desktop, chain: ["lantern", "proton"] }),
    false,
  );
  assert.equal(
    validChain({ ...desktop, chain: ["aether", "proton", "tor"] }),
    true,
  );
  assert.equal(validChain({ ...desktop, chain: ["tor"] }), false);
});

test("uptime excludes paused time", () => {
  const startedAt = 1_700_000_000;
  const nowMs = (startedAt + 600) * 1000;
  assert.equal(
    connectedSeconds({ startedAt, pausedMs: 300_000, nowMs }),
    300,
  );
  assert.equal(connectedSeconds({ startedAt: null, pausedMs: 0, nowMs }), null);
  const labels = { na: "—", hm: "{h}h {m}m", ms: "{m}m {s}s", s: "{s}s" };
  assert.equal(formatConnectedTime(300, labels), "5m 0s");
  assert.equal(formatConnectedTime(9, labels), "9s");
  assert.equal(formatConnectedTime(null, labels), "—");
});

test("dns tunnel providers keep their Latin names", () => {
  assert.equal(dnsProviderLabel("masterdns"), "MasterDNS");
  assert.equal(dnsProviderLabel("stormdns"), "StormDNS");
  assert.equal(dnsProviderLabel("dnstt"), "DNSTT");
  assert.equal(dnsProviderLabel("vaydns"), "VayDNS");
  assert.equal(dnsProviderLabel("soar"), "Soar");
  assert.equal(dnsProviderLabel("unknown"), "DNS Tunnel");
});

test("route health note only marks degraded and switching routes", () => {
  const labels = { degraded: "Slow route", switching: "Switching route" };
  assert.equal(routeHealthNote("healthy", labels), "");
  assert.equal(routeHealthNote("down", labels), "");
  assert.equal(routeHealthNote(null, labels), "");
  assert.equal(routeHealthNote("degraded", labels), "Slow route");
  assert.equal(routeHealthNote("switching", labels), "Switching route");
});

test("language switch keeps one fixed layout direction and Estedad font", () => {
  const i18n = readFileSync(new URL("../src/i18n.ts", import.meta.url), "utf8");
  assert.ok(i18n.includes('document.documentElement.dir = "ltr"'));
  assert.ok(!i18n.includes('"rtl"'));
  const css = readFileSync(new URL("../src/styles.css", import.meta.url), "utf8");
  assert.ok(css.includes('"Estedad"'));
  assert.ok(css.includes("estedad-arabic-wght.woff2"));
  const connection = readFileSync(new URL("../src/connection.css", import.meta.url), "utf8");
  assert.ok(!connection.includes('[dir="rtl"]'));
});
