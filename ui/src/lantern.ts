import type { LanternLocation } from "./types";

/**
 * Options for the Lantern location picker. Smart Location (empty
 * value) is always first and the default. Countries come from the
 * cache Lantern filled on the last connection; a saved choice that
 * Lantern no longer offers stays visible, marked unavailable, so the
 * user sees why the connection falls back to Smart instead of the
 * choice silently vanishing.
 */
export interface LanternOption {
  /** "" for Smart Location, otherwise an ISO country code. */
  value: string;
  cities: string[];
  unavailable: boolean;
}

export function lanternOptions(
  locations: LanternLocation[],
  selected: string | null,
): LanternOption[] {
  const seen = new Set<string>();
  const options: LanternOption[] = [{ value: "", cities: [], unavailable: false }];
  const entries = [...locations]
    .filter((entry) => /^[A-Z]{2}$/.test(entry.country_code))
    .sort((a, b) => a.country_code.localeCompare(b.country_code));
  for (const entry of entries) {
    if (seen.has(entry.country_code)) continue;
    seen.add(entry.country_code);
    options.push({
      value: entry.country_code,
      cities: entry.cities ?? [],
      unavailable: false,
    });
  }
  if (selected && !seen.has(selected)) {
    options.push({ value: selected, cities: [], unavailable: true });
  }
  return options;
}

/** True when a saved country is not in Lantern's current offer. */
export function lanternChoiceUnavailable(
  locations: LanternLocation[],
  selected: string | null,
): boolean {
  return Boolean(
    selected &&
      locations.length > 0 &&
      !locations.some((entry) => entry.country_code === selected),
  );
}
