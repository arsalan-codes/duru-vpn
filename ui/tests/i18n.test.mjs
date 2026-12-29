import test from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { faSource } from "../src/fa-dict.ts";

const srcDir = fileURLToPath(new URL("../src", import.meta.url));

function isI18n(path) {
  return path.replaceAll("\\", "/").endsWith("/i18n.ts");
}

function sourceFiles(dir) {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) {
      return name === "fa-parts" ? [] : sourceFiles(path);
    }
    return /\.(ts|tsx)$/.test(name) ? [path] : [];
  });
}

/** Every tr("...") source string used in the UI. */
function wrappedStrings() {
  const found = new Map();
  for (const file of sourceFiles(srcDir)) {
    if (isI18n(file)) continue; // defines tr(), examples only
    const text = readFileSync(file, "utf8");
    for (const match of text.matchAll(/\btr\(\s*"((?:[^"\\]|\\.)*)"/g)) {
      const source = JSON.parse(`"${match[1]}"`);
      if (!found.has(source)) found.set(source, []);
      found.get(source).push(file.slice(srcDir.length + 1).replaceAll("\\", "/"));
    }
  }
  return found;
}

test("every wrapped UI string has a Persian translation", () => {
  const missing = [...wrappedStrings()]
    .filter(([source]) => !(source in faSource))
    .map(([source, files]) => `${JSON.stringify(source)} (${files[0]})`);
  assert.deepEqual(missing, [], `untranslated strings:\n${missing.join("\n")}`);
});

test("no stale dictionary entries for strings that no longer exist", () => {
  // Data strings (resolver details, theme labels…) are translated at
  // the display point with tr(value), so an entry also counts as used
  // when its source still exists as a literal anywhere in src.
  const literals = new Set();
  for (const file of sourceFiles(srcDir)) {
    if (isI18n(file)) continue;
    const text = readFileSync(file, "utf8");
    for (const match of text.matchAll(/"((?:[^"\\]|\\.)*)"/g)) {
      try {
        literals.add(JSON.parse(`"${match[1]}"`));
      } catch {
        /* not a plain string literal */
      }
    }
  }
  const stale = Object.keys(faSource).filter((source) => !literals.has(source));
  assert.deepEqual(stale, [], `stale entries:\n${stale.join("\n")}`);
});

test("translations keep the same placeholders as their source", () => {
  const placeholders = (text) =>
    [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
  for (const [source, translated] of Object.entries(faSource)) {
    assert.deepEqual(
      placeholders(translated),
      placeholders(source),
      `placeholder mismatch for ${JSON.stringify(source)}`,
    );
    assert.ok(translated.trim().length > 0, `empty translation for ${source}`);
  }
});
