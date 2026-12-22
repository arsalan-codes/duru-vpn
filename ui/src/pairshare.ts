const PAIR_CODE_ALPHABET = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/** Format a raw pairing secret into four groups of four characters. */
export function formatPairCode(raw: string): string {
  const clean = raw.toUpperCase().replace(/[^A-Z0-9]/g, "").slice(0, 16);
  return clean.replace(/(.{4})(?=.)/g, "$1-");
}

/** Generate a 16-character (80-bit) pairing code from Web Crypto randomness. */
export function createPairCode(
  randomBytes: (length: number) => Uint8Array = (length) =>
    crypto.getRandomValues(new Uint8Array(length)),
): string {
  const bytes = randomBytes(16);
  const chars = Array.from(
    bytes,
    (byte) => PAIR_CODE_ALPHABET[byte % PAIR_CODE_ALPHABET.length],
  ).join("");
  return formatPairCode(chars);
}

export function validPairCode(value: string): boolean {
  return /^[\x21-\x7e]{12,128}$/.test(value.trim());
}

export function validSharePort(value: number): boolean {
  return Number.isInteger(value) && value >= 1024 && value <= 65535;
}

function hostForUrl(host: string): string {
  return host.includes(":") && !host.startsWith("[") ? `[${host}]` : host;
}

/** Build a URI that clients or browsers can import as a proxy link. */
export function proxyLink(
  protocol: "http" | "socks5",
  host: string,
  port: number,
  username: string,
  password: string,
): string {
  const scheme = protocol === "socks5" ? "socks5h" : "http";
  return `${scheme}://${encodeURIComponent(username)}:${encodeURIComponent(password)}@${hostForUrl(host)}:${port}`;
}

export function sameSettingsExceptShare<T extends Record<string, unknown>>(
  previous: T,
  next: T,
): boolean {
  const keys = new Set([...Object.keys(previous), ...Object.keys(next)]);
  for (const key of keys) {
    if (key.startsWith("share_")) continue;
    if (JSON.stringify(previous[key]) !== JSON.stringify(next[key])) return false;
  }
  return true;
}
