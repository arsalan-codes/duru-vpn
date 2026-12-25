import { test } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import {
  SHARE_APP_URL,
  assetArch,
  detectApkArch,
  formatBytes,
} from "../src/shareapp.ts";

// The download page ships the same logic as plain JS; parity is asserted
// below so the app and the page can never disagree about a phone.
const require = createRequire(import.meta.url);
const page = require("../../site/arch.js");

const ANDROID_UA =
  "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Mobile Safari/537.36";

const cases = [
  // Client Hints win when present.
  [ANDROID_UA, { architecture: "arm", bitness: "64" }, "arm64-v8a", "high"],
  [ANDROID_UA, { architecture: "arm", bitness: "32" }, "armeabi-v7a", "high"],
  [ANDROID_UA, { architecture: "x86", bitness: "64" }, "x86_64", "high"],
  [ANDROID_UA, { architecture: "x86", bitness: "32" }, "universal", "medium"],
  // User-Agent tokens.
  ["Mozilla/5.0 (Linux; Android 13; arm64) Chrome/120", {}, "arm64-v8a", "high"],
  ["Mozilla/5.0 (Linux; Android 9; armv7l) Chrome/90", {}, "armeabi-v7a", "high"],
  ["Mozilla/5.0 (X11; CrOS x86_64 14541.0.0) Chrome/120", {}, "x86_64", "high"],
  ["Mozilla/5.0 (Linux; Android 11; i686) Chrome/100", {}, "universal", "medium"],
  // No architecture signal: mainstream Android defaults to arm64 with low
  // confidence (universal stays visible), anything else to universal.
  [ANDROID_UA, {}, "arm64-v8a", "low"],
  ["Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)", {}, "universal", "low"],
  ["", {}, "universal", "low"],
];

test("architecture detection picks the right APK", () => {
  for (const [ua, hints, arch, confidence] of cases) {
    const guess = detectApkArch(ua, hints);
    assert.equal(guess.arch, arch, `${ua} ${JSON.stringify(hints)}`);
    assert.equal(guess.confidence, confidence, `${ua} ${JSON.stringify(hints)}`);
    assert.ok(guess.reason.length > 0);
  }
});

test("download page logic matches the app logic", () => {
  for (const [ua, hints] of cases) {
    assert.deepEqual(page.detectApkArch(ua, hints), detectApkArch(ua, hints));
  }
  assert.deepEqual(page.APK_ARCHES, ["arm64-v8a", "armeabi-v7a", "x86_64", "universal"]);
});

test("release asset names map to architectures", () => {
  assert.equal(assetArch("duru-vpn-0.9.9-arm64-v8a.apk"), "arm64-v8a");
  assert.equal(assetArch("duru-vpn-0.9.9-armeabi-v7a.apk"), "armeabi-v7a");
  assert.equal(assetArch("duru-vpn-0.9.9-x86_64.apk"), "x86_64");
  assert.equal(assetArch("duru-vpn-0.9.9-universal.apk"), "universal");
  assert.equal(assetArch("duru-vpn-0.9.9-1-windows-x64.zip"), null);
  assert.equal(assetArch("SHA256SUMS"), null);
  for (const name of [
    "duru-vpn-0.9.9-arm64-v8a.apk",
    "duru-vpn-0.9.9-universal.apk",
    "duru-vpn_0.9.9-1_amd64.deb",
  ]) {
    assert.equal(page.assetArch(name), assetArch(name), name);
  }
});

test("share URL is the fixed public page and carries no user data", () => {
  assert.equal(SHARE_APP_URL, "https://arsalan-codes.github.io/duru-vpn/");
  const url = new URL(SHARE_APP_URL);
  assert.equal(url.protocol, "https:");
  assert.equal(url.search, "");
  assert.equal(url.hash, "");
});

test("sizes render readably", () => {
  assert.equal(formatBytes(512), "512 B");
  assert.equal(formatBytes(114293011), "109 MB");
  assert.equal(formatBytes(338701832), "323 MB");
  assert.equal(formatBytes(Number.NaN), "—");
  assert.equal(page.formatBytes(114293011), formatBytes(114293011));
});
