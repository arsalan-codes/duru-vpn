export type ExitLocation = { country: string; ip: string; latency_ms: number };

export function flag(code: string) {
  return /^[A-Z]{2}$/.test(code) && code !== "XX" && code !== "ZZ"
    ? String.fromCodePoint(...[...code].map((c) => 127397 + c.charCodeAt(0)))
    : "🌐";
}
const names =
  typeof Intl.DisplayNames === "function"
    ? new Intl.DisplayNames(["en"], { type: "region" })
    : null;
export function country(code: string) {
  return (
    flag(code) +
    " " +
    (/^[A-Z]{2}$/.test(code) ? (names?.of(code) ?? code) : "Auto")
  );
}
// Countries represented in the signed bootstrap plus additional provider regions.
export const regions =
  "US CA DE GB FR JP IT NZ BR AE BG CZ DK AU AT BE CH ES FI IE IN LT NL NO PL RO RS SE SG".split(
    " ",
  );
