import test from "node:test";
import assert from "node:assert/strict";
import {
  addProcess,
  isDesktop,
  lossUnavailableMessage,
  normalizePlatform,
  normalizeProcesses,
  removeProcess,
  trafficPausedFrom,
  updateCopy,
  validProcessName,
} from "../src/platform.ts";

test("platform comes from the backend, with mobile fallback for old backends", () => {
  assert.equal(normalizePlatform("windows", false), "windows");
  assert.equal(normalizePlatform("linux", false), "linux");
  assert.equal(normalizePlatform("android", true), "android");
  assert.equal(normalizePlatform(undefined, true), "android");
  assert.equal(normalizePlatform(undefined, false), "linux");
  assert.equal(normalizePlatform("plan9", false), "linux");
  assert.equal(isDesktop("windows"), true);
  assert.equal(isDesktop("linux"), true);
  assert.equal(isDesktop("android"), false);
});

test("paused state prefers the engine snapshot and tolerates its absence", () => {
  assert.equal(trafficPausedFrom({ paused: true }, false), true);
  assert.equal(trafficPausedFrom({ paused: false }, true), false);
  assert.equal(trafficPausedFrom({ paused: null }, true), true);
  assert.equal(trafficPausedFrom({}, true), true);
  assert.equal(trafficPausedFrom(null, undefined), false);
  assert.equal(trafficPausedFrom(undefined, false), false);
});

test("process bypass names are basenames, deduped case-insensitively", () => {
  assert.deepEqual(
    normalizeProcesses(["firefox.exe", "C:\\Apps\\Telegram.exe", "FIREFOX.EXE", "  ", "/usr/bin/code"]),
    ["firefox.exe", "Telegram.exe", "code"],
  );
  assert.deepEqual(addProcess(["firefox.exe"], "chrome.exe"), ["firefox.exe", "chrome.exe"]);
  assert.deepEqual(addProcess(["firefox.exe"], "Firefox.exe"), ["firefox.exe"]);
  assert.deepEqual(removeProcess(["firefox.exe", "chrome.exe"], "FIREFOX.EXE"), ["chrome.exe"]);
  assert.equal(validProcessName("firefox.exe"), true);
  assert.equal(validProcessName("my app.exe"), false);
  assert.equal(validProcessName(""), false);
});

test("update copy is platform-specific and never mentions pacman on Windows", () => {
  const windows = updateCopy("windows");
  assert.match(windows.hint, /Setup installer/);
  assert.match(windows.hint, /SmartScreen/);
  assert.doesNotMatch(JSON.stringify(windows), /pacman|Arch/);
  assert.match(updateCopy("linux").hint, /Arch Linux/);
  assert.match(updateCopy("linux").hint, /other distributions/i);
  assert.match(updateCopy("android").hint, /APK/);
});

test("loss message explains the Aether/Proton requirement", () => {
  assert.match(lossUnavailableMessage("tor"), /Aether or Proton/);
  assert.match(lossUnavailableMessage("tor"), /Tor/);
  assert.match(lossUnavailableMessage("auto"), /Auto/);
  assert.match(lossUnavailableMessage(undefined), /Aether or Proton/);
});
