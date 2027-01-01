import { language } from "./i18n.ts";

export type ExitLocation = {
  country: string;
  ip: string;
  latency_ms: number;
  city?: string | null;
  country_name?: string | null;
  region?: string | null;
};

export function flag(code: string) {
  return /^[A-Z]{2}$/.test(code) && code !== "XX" && code !== "ZZ"
    ? String.fromCodePoint(...[...code].map((c) => 127397 + c.charCodeAt(0)))
    : "🌐";
}
/** Bundled flag image (works on Windows, where flag emoji do not render). */
export function flagImage(code: string) {
  return /^[A-Z]{2}$/.test(code) && code !== "XX" && code !== "ZZ"
    ? `/flags/${code.toLowerCase()}.png`
    : null;
}

const namesCache = new Map<string, Intl.DisplayNames | null>();
function names() {
  const locale = language() === "fa" ? "fa" : "en";
  if (!namesCache.has(locale)) {
    namesCache.set(
      locale,
      typeof Intl.DisplayNames === "function"
        ? new Intl.DisplayNames([locale], { type: "region" })
        : null,
    );
  }
  return namesCache.get(locale) ?? null;
}
export function country(code: string) {
  return (
    flag(code) +
    " " +
    (/^[A-Z]{2}$/.test(code) ? (names()?.of(code) ?? code) : "Auto")
  );
}

/** Country plus the city reported for the exit IP when available. */
export function place(value: { country: string; city?: string | null }) {
  return value.city ? `${country(value.country)} · ${value.city}` : country(value.country);
}
// Countries represented in the signed bootstrap plus additional provider regions.
export const regions =
  "US CA DE GB FR JP IT NZ BR AE BG CZ DK AU AT BE CH ES FI IE IN LT NL NO PL RO RS SE SG".split(
    " ",
  );
