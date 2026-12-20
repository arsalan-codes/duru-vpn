import { test } from "node:test";
import assert from "node:assert/strict";
import {
  MAX_BYPASS_APPS,
  filterInstalledApps,
  normalizePackages,
  sortInstalledApps,
  validPackageName,
} from "../src/apps.ts";

test("Android package validation matches Play-style IDs", () => {
  for (const ok of [
    "com.example.app",
    "org.mozilla.firefox",
    "com.example.my_app2",
    "io.github.a.b",
  ]) {
    assert.equal(validPackageName(ok), true, ok);
  }
  for (const bad of [
    "",
    "single",
    "com..example",
    ".com.example",
    "com.example.",
    "1com.example",
    "com.1app",
    "com.ex-ample",
    "com.example!",
    `com.${"a".repeat(252)}`,
  ]) {
    assert.equal(validPackageName(bad), false, bad);
  }
  assert.equal(typeof MAX_BYPASS_APPS, "number");
});

test("normalizePackages trims, drops empties and preserves order", () => {
  assert.deepEqual(
    normalizePackages([
      " com.example.b ",
      "",
      "com.example.a",
      "com.example.b",
      "   ",
    ]),
    ["com.example.b", "com.example.a"],
  );
});

const apps = [
  { package: "org.mozilla.firefox", label: "Firefox", system: false, icon: "" },
  { package: "com.android.settings", label: "Settings", system: true, icon: "" },
  { package: "com.example.bank", label: "Bank", system: false, icon: "" },
];

test("sortInstalledApps sorts by label case-insensitively", () => {
  assert.deepEqual(
    sortInstalledApps(apps).map((app) => app.label),
    ["Bank", "Firefox", "Settings"],
  );
});

test("filterInstalledApps handles search, system apps and selected-only", () => {
  const sorted = sortInstalledApps(apps);
  assert.deepEqual(
    filterInstalledApps(sorted, "", false, null).map((a) => a.package),
    ["com.example.bank", "org.mozilla.firefox"],
  );
  assert.deepEqual(
    filterInstalledApps(sorted, "", true, null).map((a) => a.package),
    ["com.example.bank", "org.mozilla.firefox", "com.android.settings"],
  );
  assert.deepEqual(
    filterInstalledApps(sorted, "mozilla", true, null).map((a) => a.package),
    ["org.mozilla.firefox"],
  );
  assert.deepEqual(
    filterInstalledApps(sorted, "com.android", true, null).map((a) => a.package),
    ["com.android.settings"],
  );
  assert.deepEqual(
    filterInstalledApps(
      sorted,
      "",
      false,
      new Set(["com.android.settings"]),
    ).map((a) => a.package),
    ["com.android.settings"],
  );
});
