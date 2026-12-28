import test from "node:test";
import assert from "node:assert/strict";
import {
  connectDetail,
  tunDiagnostics,
  tunErrorFrom,
  tunErrorNeedsElevation,
  tunFailureLine,
} from "../src/tunstatus.ts";

const base = {
  engine: "running",
  error: null,
  logs: [],
  snapshot: null,
};

test("normal sing-box/wintun/administrator log mentions are not failures", () => {
  const logs = [
    "sing-box: starting inbound tun[system-tunnel]",
    "wintun: adapter DuruVPN created",
    "administrator approval granted for this session",
    "tun: routes installed via sing-box",
  ];
  assert.equal(tunFailureLine(logs), null);
  assert.equal(tunErrorFrom({ ...base, logs }), null);
});

test("explicit failure markers surface the exact line", () => {
  assert.match(
    tunFailureLine(["wintun: failed to create adapter: access is denied"]),
    /access is denied/,
  );
  assert.match(
    tunFailureLine(["system tunnel did not start: sing-box exited with code 1"]),
    /did not start/,
  );
  assert.match(tunFailureLine(["tun: CAP_NET_ADMIN missing"]), /CAP_NET_ADMIN/);
});

test("engine tun_error wins and active TUN suppresses stale errors", () => {
  const snapshot = { tun_error: "wintun CreateAdapter: 0x5", tun: { active: false } };
  assert.equal(tunErrorFrom({ ...base, snapshot }), "wintun CreateAdapter: 0x5");
  assert.equal(
    tunErrorFrom({ ...base, snapshot: { ...snapshot, tun: { active: true } } }),
    null,
  );
  assert.equal(
    tunErrorFrom({ ...base, snapshot: { tun: { active: false, error: "route add failed" } } }),
    "route add failed",
  );
});

test("log inference is suppressed mid-bootstrap, shown after failure", () => {
  const logs = ["tun failed on previous attempt: permission denied"];
  assert.equal(
    tunErrorFrom({
      ...base,
      logs,
      snapshot: { phase: "bootstrapping", state: "bootstrapping", tun: { active: false } },
    }),
    null,
  );
  assert.match(
    tunErrorFrom({
      ...base,
      engine: "error",
      logs,
      snapshot: { phase: "bootstrapping", state: "bootstrapping", tun: { active: false } },
    }),
    /permission denied/,
  );
});

test("elevation hint only for elevation-shaped errors", () => {
  assert.equal(tunErrorNeedsElevation("access is denied"), true);
  assert.equal(tunErrorNeedsElevation("sing-box exited: dns listen conflict"), false);
  assert.equal(tunErrorNeedsElevation(null), false);
});

test("connect detail follows candidate, then auto_route, with percent", () => {
  assert.equal(
    connectDetail({ candidate: "lantern · nl", phase: "bootstrapping", bootstrap_fraction: 0.42 }),
    "lantern · nl · 42%",
  );
  assert.equal(
    connectDetail({ connect_phase: "trying psiphon (2/5)", phase: "bootstrapping", bootstrap_fraction: 0 }),
    "trying psiphon (2/5)",
  );
  // A bare phase token in connect_phase is not detail; auto_route is.
  assert.equal(
    connectDetail({ connect_phase: "bootstrapping", auto_route: "tor, lantern", phase: "bootstrapping", bootstrap_fraction: 1 }),
    "tor, lantern",
  );
  assert.equal(connectDetail({ backend: "auto", phase: "starting" }), null);
  assert.equal(connectDetail(null), null);
});

test("diagnostics carry version/platform/elevated/tun/error/timings, no secrets", () => {
  const text = tunDiagnostics(
    {
      version: "0.9.15",
      platform: "windows",
      elevated: true,
      engine: "running",
      error: null,
      config_path: "C:\\Users\\x\\duru.toml",
      settings: { tun_enabled: true, backend: "auto", share_password: "hunter2" },
      snapshot: {
        state: "ready",
        phase: "connected",
        backend: "lantern",
        auto_route: "lantern",
        bootstrap_fraction: 1,
        tun: { active: false, name: "DuruVPN" },
        tun_error: "wintun CreateAdapter: 0x5",
        stage_timings: { bootstrap: 32000, tun_install: 1200 },
      },
    },
    "wintun CreateAdapter: 0x5",
  );
  for (const needle of [
    "version: 0.9.15",
    "platform: windows",
    "elevated: true",
    "tun_active: false",
    "tun_error: wintun CreateAdapter: 0x5",
    "bootstrap: 32000ms",
    "tun_install: 1200ms",
  ]) {
    assert.ok(text.includes(needle), needle);
  }
  assert.ok(!text.includes("hunter2"));
});
