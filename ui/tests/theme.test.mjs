import { test } from "node:test";
import assert from "node:assert/strict";
import {
  THEME_STORAGE_KEY,
  applyTheme,
  resolveTheme,
  saveTheme,
  storedTheme,
  themeLabel,
  watchSystemTheme,
} from "../src/theme.ts";

function mockEnv({ stored = null, dark = false } = {}) {
  const store = new Map();
  if (stored !== null) store.set(THEME_STORAGE_KEY, stored);
  const listeners = new Set();
  const media = {
    matches: dark,
    addEventListener(type, fn) {
      if (type === "change") listeners.add(fn);
    },
    removeEventListener(type, fn) {
      if (type === "change") listeners.delete(fn);
    },
  };
  const meta = { content: "" };
  const root = { dataset: {}, style: {} };
  globalThis.window = {
    localStorage: {
      getItem: (key) => (store.has(key) ? store.get(key) : null),
      setItem: (key, value) => store.set(key, String(value)),
    },
    matchMedia: () => media,
  };
  globalThis.document = {
    documentElement: root,
    querySelector: (selector) =>
      selector.includes("theme-color") ? meta : null,
  };
  return {
    media,
    root,
    meta,
    store,
    listeners,
    setDark(value) {
      media.matches = value;
      for (const listener of [...listeners]) listener();
    },
  };
}

test("stored theme defaults to system and ignores invalid values", () => {
  mockEnv();
  assert.equal(storedTheme(), "system");
  mockEnv({ stored: "dark" });
  assert.equal(storedTheme(), "dark");
  mockEnv({ stored: "neon" });
  assert.equal(storedTheme(), "system");
});

test("system theme resolves from prefers-color-scheme", () => {
  mockEnv({ dark: true });
  assert.equal(resolveTheme("system"), "dark");
  mockEnv({ dark: false });
  assert.equal(resolveTheme("system"), "light");
  assert.equal(resolveTheme("dark"), "dark");
  assert.equal(resolveTheme("light"), "light");
});

test("applyTheme updates root attributes, color scheme and theme-color meta", () => {
  const env = mockEnv();
  assert.equal(applyTheme("dark"), "dark");
  assert.equal(env.root.dataset.theme, "dark");
  assert.equal(env.root.dataset.themeMode, "dark");
  assert.equal(env.root.style.colorScheme, "dark");
  assert.equal(env.meta.content, "#06162a");

  assert.equal(applyTheme("light"), "light");
  assert.equal(env.root.dataset.theme, "light");
  assert.equal(env.root.style.colorScheme, "light");
  assert.equal(env.meta.content, "#edf4fc");
});

test("saveTheme persists the selected mode", () => {
  const env = mockEnv();
  saveTheme("light");
  assert.equal(env.store.get(THEME_STORAGE_KEY), "light");
  assert.equal(storedTheme(), "light");
});

test("watchSystemTheme notifies on live preference changes and cleans up", () => {
  const env = mockEnv({ dark: false });
  const seen = [];
  const stop = watchSystemTheme((resolved) => seen.push(resolved));
  env.setDark(true);
  env.setDark(false);
  assert.deepEqual(seen, ["dark", "light"]);
  stop();
  env.setDark(true);
  assert.deepEqual(seen, ["dark", "light"]);
  assert.equal(env.listeners.size, 0);
});

test("theme labels are user facing", () => {
  assert.equal(themeLabel("light"), "Light");
  assert.equal(themeLabel("dark"), "Dark");
  assert.equal(themeLabel("system"), "System");
});
