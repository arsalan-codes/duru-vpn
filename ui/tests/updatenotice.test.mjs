import test from "node:test";
import assert from "node:assert/strict";
import {
  CHECK_INTERVAL_MS,
  SNOOZE_MS,
  compareReleaseTags,
  defaultNoticeState,
  dismissNotice,
  isNewerRelease,
  isOfficialReleaseUrl,
  loadNoticeState,
  parseReleaseTag,
  recordCheckResult,
  saveNoticeState,
  shouldCheck,
  shouldShowNotice,
  snoozeNotice,
  summarizeNotes,
} from "../src/updatenotice.ts";

const info = (tag, available = true) => ({
  tag,
  available,
  current: "v0.9.11-1",
  file: "duru-vpn-0.9.12-arm64-v8a.apk",
  url: `https://github.com/arsalan-codes/duru-vpn/releases/tag/${tag}`,
  notes: "## Highlights\n- **Faster** reconnect\n- Update notice in app\n",
});

test("release tags parse and compare by version then revision", () => {
  assert.deepEqual(parseReleaseTag("v0.9.11-1"), { parts: [0, 9, 11], rev: 1 });
  assert.deepEqual(parseReleaseTag("0.9.11"), { parts: [0, 9, 11], rev: 1 });
  assert.equal(parseReleaseTag("v0.9.11-beta"), null);
  assert.equal(parseReleaseTag("latest"), null);
  assert.equal(parseReleaseTag(""), null);
  assert.ok(compareReleaseTags("v0.9.12-1", "v0.9.11-9") > 0);
  assert.ok(compareReleaseTags("v0.9.11-2", "v0.9.11-1") > 0);
  assert.ok(compareReleaseTags("v1.0.0-1", "v0.99.99-1") > 0);
  assert.equal(compareReleaseTags("v0.9.11-1", "0.9.11"), 0);
  assert.ok(isNewerRelease("v0.9.12-1", "0.9.11"));
  assert.ok(!isNewerRelease("v0.9.11-1", "0.9.11"));
  assert.ok(!isNewerRelease("v0.9.10-1", "0.9.11"));
  assert.ok(!isNewerRelease("garbage", "0.9.11"));
});

test("only official repository links are accepted", () => {
  assert.ok(isOfficialReleaseUrl("https://github.com/arsalan-codes/duru-vpn/releases/tag/v0.9.12-1"));
  assert.ok(isOfficialReleaseUrl("https://github.com/arsalan-codes/duru-vpn"));
  assert.ok(!isOfficialReleaseUrl("https://github.com/other/duru-vpn/releases/tag/v9"));
  assert.ok(!isOfficialReleaseUrl("https://github.com.evil.example/arsalan-codes/duru-vpn"));
  assert.ok(!isOfficialReleaseUrl("http://github.com/arsalan-codes/duru-vpn"));
  assert.ok(!isOfficialReleaseUrl("https://arsalan-codes.github.io/duru-vpn/"));
  assert.ok(!isOfficialReleaseUrl(undefined));
});

test("automatic checks respect the toggle and the interval", () => {
  const now = 1_000_000_000;
  assert.ok(shouldCheck({ ...defaultNoticeState }, now));
  assert.ok(!shouldCheck({ ...defaultNoticeState, lastCheckAt: now - 1000 }, now));
  assert.ok(shouldCheck({ ...defaultNoticeState, lastCheckAt: now - CHECK_INTERVAL_MS }, now));
  assert.ok(!shouldCheck({ ...defaultNoticeState, autoCheck: false }, now));
});

test("notice shows for a newer release and hides after dismiss or snooze", () => {
  const now = 1_000_000_000;
  let state = recordCheckResult({ ...defaultNoticeState }, info("v0.9.12-1"), now);
  assert.ok(shouldShowNotice(state, "0.9.11", now));

  const snoozed = snoozeNotice(state, "v0.9.12-1", now);
  assert.ok(!shouldShowNotice(snoozed, "0.9.11", now + 1000));
  assert.ok(shouldShowNotice(snoozed, "0.9.11", now + SNOOZE_MS + 1));

  const dismissed = dismissNotice(state, "v0.9.12-1");
  assert.ok(!shouldShowNotice(dismissed, "0.9.11", now + 30 * SNOOZE_MS));

  // The next release shows again even after dismissing the previous one.
  state = recordCheckResult(dismissed, info("v0.9.13-1"), now);
  assert.ok(shouldShowNotice(state, "0.9.11", now));

  // Already installed (or older) releases never show.
  state = recordCheckResult({ ...defaultNoticeState }, info("v0.9.12-1"), now);
  assert.ok(!shouldShowNotice(state, "0.9.12", now));
  state = recordCheckResult(state, info("v0.9.12-1", false), now);
  assert.equal(state.pending, null);
  assert.ok(!shouldShowNotice(state, "0.9.11", now));
});

test("notice state persists and tolerates corrupt storage", () => {
  const store = new Map();
  const storage = {
    getItem: (key) => store.get(key) ?? null,
    setItem: (key, value) => store.set(key, value),
  };
  const state = dismissNotice(
    recordCheckResult({ ...defaultNoticeState, autoCheck: false }, info("v0.9.12-1"), 42),
    "v0.9.12-1",
  );
  saveNoticeState(state, storage);
  assert.deepEqual(loadNoticeState(storage), JSON.parse(JSON.stringify(state)));

  store.set("duru-vpn.update-notice", "{broken json");
  assert.deepEqual(loadNoticeState(storage), defaultNoticeState);
  assert.deepEqual(loadNoticeState(null), defaultNoticeState);
});

test("release notes summarize to short plain highlights", () => {
  const lines = summarizeNotes(
    "## Highlights\n- **Update notice** in the app\n- See [the page](https://example.com) for `details`\n- Third item\n",
  );
  assert.deepEqual(lines, ["Update notice in the app", "See the page for details"]);
  assert.deepEqual(summarizeNotes(""), []);
  assert.deepEqual(summarizeNotes(undefined), []);
  assert.equal(summarizeNotes(`- ${"x".repeat(200)}`)[0].length, 108);
});
