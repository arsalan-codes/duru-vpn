import test from "node:test";
import assert from "node:assert/strict";
import { lanternChoiceUnavailable, lanternOptions } from "../src/lantern.ts";

const cached = [
  { country_code: "US", cities: ["New York"] },
  { country_code: "DE", cities: ["Berlin", "Frankfurt"] },
  { country_code: "DE", cities: ["Munich"] },
  { country_code: "bad" },
];

test("Smart is the first, default option and countries are sorted once", () => {
  const options = lanternOptions(cached, null);
  assert.deepEqual(
    options.map((option) => option.value),
    ["", "DE", "US"],
  );
  assert.deepEqual(options[1].cities, ["Berlin", "Frankfurt"]);
  assert.equal(options[0].unavailable, false);
});

test("a saved country Lantern no longer offers stays visible as unavailable", () => {
  const options = lanternOptions(cached, "JP");
  const jp = options.find((option) => option.value === "JP");
  assert.equal(jp.unavailable, true);
  assert.equal(lanternChoiceUnavailable(cached, "JP"), true);
  assert.equal(lanternChoiceUnavailable(cached, "DE"), false);
  // No cache yet (never connected) is not proof of unavailability.
  assert.equal(lanternChoiceUnavailable([], "JP"), false);
  assert.deepEqual(
    lanternOptions([], null).map((option) => option.value),
    [""],
  );
});
