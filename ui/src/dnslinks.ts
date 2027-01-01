/**
 * Share-link parsing and export for DNS tunnel providers.
 *
 * Supported formats (documented by WhiteDNS, net2share dnst-url-spec and
 * SlipNet, plus Hiddify/Ghajar URL forms):
 *   soar://<base64url WhiteDNS profile>       (schema whitedns.profile)
 *   soar://<domain>?pk=...&resolvers=...#name
 *   soar://<public key>@<domain>?...
 *   masterdns:// / stormdns:// / cottendns:// <base64url WhiteDNS profile>
 *   dnst://<domain>/<transport>/<backend>?... and dnst://<base64url JSON>
 *   slipnet://<base64 pipe fields> (unlocked DNSTT/VayDNS/NoizDNS/Soar profiles)
 *   dnstt:// / vaydns:// / noizdns:// URL forms with pubkey/resolver
 */
import type { Settings } from "./types";

export interface DnsLinkResult {
  provider: Settings["dns_provider"];
  name?: string;
  domain: string;
  pubkey?: string;
  resolvers?: string;
  encryption?: Settings["dns_encryption"];
  key?: string;
  transport?: Settings["dns_transport"];
  discovery?: boolean;
  country?: string | null;
  warnings: string[];
}

type Encryption = Settings["dns_encryption"];
const ENC_BY_ID: Record<number, Encryption> = {
  0: "none",
  1: "xor",
  2: "chacha20",
  3: "aes-128-gcm",
  4: "aes-192-gcm",
  5: "aes-256-gcm",
};
const ENC_TO_ID: Record<Encryption, number> = {
  none: 0,
  xor: 1,
  chacha20: 2,
  "aes-128-gcm": 3,
  "aes-192-gcm": 4,
  "aes-256-gcm": 5,
};
const ENC_NAMES: Record<string, Encryption> = {
  none: "none",
  xor: "xor",
  chacha20: "chacha20",
  "aes-128-gcm": "aes-128-gcm",
  "aes-192-gcm": "aes-192-gcm",
  "aes-256-gcm": "aes-256-gcm",
  aes128gcm: "aes-128-gcm",
  aes192gcm: "aes-192-gcm",
  aes256gcm: "aes-256-gcm",
};

function decodeBase64(value: string): string {
  const cleaned = value.replace(/\s+/g, "").replace(/-/g, "+").replace(/_/g, "/");
  const padded = cleaned + "=".repeat((4 - (cleaned.length % 4)) % 4);
  let binary: string;
  try {
    binary = atob(padded);
  } catch {
    throw new Error("Profile link payload is not valid base64");
  }
  const bytes = Uint8Array.from(binary, (ch) => ch.charCodeAt(0));
  return new TextDecoder("utf-8").decode(bytes);
}

function encodeBase64Url(text: string): string {
  const bytes = new TextEncoder().encode(text);
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function normalizeEncryption(value: unknown, fallback: Encryption = "chacha20"): Encryption {
  if (typeof value === "number" && Number.isInteger(value)) return ENC_BY_ID[value] ?? fallback;
  if (typeof value === "string") {
    const text = value.trim().toLowerCase();
    if (/^\d+$/.test(text)) return ENC_BY_ID[Number(text)] ?? fallback;
    return ENC_NAMES[text.replace(/[^a-z0-9]/g, "")] ?? fallback;
  }
  return fallback;
}

function normalizeTransport(value: unknown): Settings["dns_transport"] {
  const text = String(value ?? "").trim().toLowerCase();
  if (text === "on" || text === "only" || text === "off") return text;
  return "auto";
}

function normalizeCountry(value: unknown): string | null {
  const text = String(value ?? "").trim().toUpperCase();
  return /^[A-Z]{2}$/.test(text) ? text : null;
}

function normalizeHexKey(value: unknown, label: string): string {
  const text = String(value ?? "").trim().toLowerCase();
  if (!/^[0-9a-f]{64}$/.test(text)) {
    throw new Error(`${label} must be a 64-character hex public key`);
  }
  return text;
}

function normalizeSoarKey(value: unknown): string {
  let text = String(value ?? "").trim();
  if (/^[0-9a-fA-F]{64}$/.test(text)) {
    const bytes = new Uint8Array(32);
    for (let i = 0; i < 32; i++) bytes[i] = parseInt(text.slice(i * 2, i * 2 + 2), 16);
    let binary = "";
    for (const byte of bytes) binary += String.fromCharCode(byte);
    return btoa(binary);
  }
  text = text.replace(/\s+/g, "").replace(/-/g, "+").replace(/_/g, "/");
  text += "=".repeat((4 - (text.length % 4)) % 4);
  let binary: string;
  try {
    binary = atob(text);
  } catch {
    throw new Error("Soar server public key is not valid base64");
  }
  if (binary.length !== 32) throw new Error("Soar server public key must decode to 32 bytes");
  return btoa(binary);
}

function boolValue(value: unknown, fallback = false): boolean {
  if (typeof value === "boolean") return value;
  if (typeof value === "number") return value !== 0;
  if (typeof value === "string") {
    const text = value.trim().toLowerCase();
    if (["1", "true", "yes", "on"].includes(text)) return true;
    if (["0", "false", "no", "off"].includes(text)) return false;
  }
  return fallback;
}

function splitResolverText(value: string | string[] | undefined | null): string[] {
  if (!value) return [];
  const list = Array.isArray(value) ? value : [value];
  return list
    .flatMap((entry) => String(entry).split(/[\n,]/))
    .map((entry) => entry.trim())
    .filter(Boolean);
}

/** host:port | host | [v6] / [v6]:port -> host:port */
function hostPort(host: string, port: string | number | undefined, defaultPort: number): string {
  const rawHost = host.trim();
  const numeric = Number(port);
  const chosen = Number.isFinite(numeric) && numeric > 0 ? numeric : defaultPort;
  if (rawHost.startsWith("[")) {
    const hasPort = /^\[[^\]]+\]:\d+$/.test(rawHost);
    return hasPort ? rawHost : `${rawHost}:${chosen}`;
  }
  const colon = rawHost.split(":").length - 1;
  if (colon > 1) return `[${rawHost}]:${chosen}`;
  if (colon === 1 && /^\d+$/.test(rawHost.split(":")[1] ?? "")) return rawHost;
  return `${rawHost}:${chosen}`;
}

function normalizeBareAddress(raw: string, defaultPort = 53): string {
  const text = raw.trim();
  if (!text) return "";
  if (text.startsWith("[")) return hostPort(text, undefined, defaultPort);
  const colons = text.split(":").length - 1;
  if (colons > 1) return `[${text}]:${defaultPort}`;
  if (colons === 1 && !/:\d+$/.test(text)) return `${text}:${defaultPort}`;
  return colons === 0 ? `${text}:${defaultPort}` : text;
}

/** Format one resolver entry for DNSTT/VayDNS CLI flags. */
function resolverSpec(
  raw: string,
  defaultTransport: string = "udp",
  dohUrl?: string,
): string {
  const text = raw.trim();
  if (!text) return "";
  if (/^https:\/\//i.test(text)) return `doh://${text}`;
  if (/^http:\/\//i.test(text)) {
    throw new Error("DoH resolvers must use https://");
  }
  const scheme = /^(doh|dot|tls|udp|tcp):\/\/(.+)$/i.exec(text);
  if (scheme) {
    const kind = scheme[1].toLowerCase();
    const rest = scheme[2].trim();
    if (kind === "doh") {
      return /^https:\/\//i.test(rest) ? `doh://${rest}` : `doh://https://${rest}`;
    }
    if (kind === "dot" || kind === "tls") return `dot://${normalizeBareAddress(rest, 853)}`;
    if (kind === "tcp") return `tcp://${normalizeBareAddress(rest, 53)}`;
    return `udp://${normalizeBareAddress(rest, 53)}`;
  }
  if (defaultTransport === "doh") {
    if (dohUrl && /^https:\/\//i.test(dohUrl)) return `doh://${dohUrl}`;
    const hp = normalizeBareAddress(text, 53);
    const host = hp.replace(/:\d+$/, "");
    return `doh://https://${host}/dns-query`;
  }
  if (defaultTransport === "dot" || defaultTransport === "tls") {
    return `dot://${normalizeBareAddress(text, 853)}`;
  }
  if (defaultTransport === "tcp") return `tcp://${normalizeBareAddress(text, 53)}`;
  return `udp://${normalizeBareAddress(text, 53)}`;
}

function formatResolvers(
  provider: Settings["dns_provider"],
  entries: string[],
  _transport: string,
  warnings: string[],
): string {
  if (provider === "masterdns" || provider === "stormdns" || provider === "soar") {
    const plain = entries
      .map((entry) => {
        const text = entry.trim().replace(/^udp:\/\//i, "");
        if (!text) return "";
        if (provider === "soar") {
          if (/^tcp:\/\//i.test(text) || /^dot:\/\//i.test(text) || /^doh:\/\//i.test(text)) {
            warnings.push(`Soar link resolver "${entry}" is not a plain IP resolver; skipped.`);
            return "";
          }
          const addr = normalizeBareAddress(text, 53);
          return addr.startsWith("[") ? addr : addr.replace(/:53$/, "");
        }
        if (/^(dot|tls|doh|https):\/\//i.test(entry)) {
          warnings.push(`Resolver "${entry}" is not a plain IP; skipped for ${provider}.`);
          return "";
        }
        return text;
      })
      .filter(Boolean);
    if (plain.length) return plain.join("\n");
    if (provider === "soar") return "";
    warnings.push("The link had no resolvers; added public defaults.");
    return "1.1.1.1\n8.8.8.8";
  }
  const defaultTransport = provider === "dnstt" ? "udp" : "udp";
  let specs = entries
    .map((entry) => resolverSpec(entry, defaultTransport))
    .filter(Boolean);
  if (specs.length === 0) {
    specs = ["udp://1.1.1.1:53"];
    if (provider === "vaydns") specs.push("udp://8.8.8.8:53");
    warnings.push("The link had no resolvers; added public defaults.");
  }
  if (provider === "dnstt" && specs.length > 1) {
    warnings.push("DNSTT uses one resolver; kept the first resolver from the link.");
    specs = specs.slice(0, 1);
  }
  return specs.join("\n");
}

function parseWhiteDnsProfile(scheme: string, payload: string): DnsLinkResult {
  const decoded = decodeBase64(payload.trim());
  let root: Record<string, unknown>;
  try {
    root = JSON.parse(decoded) as Record<string, unknown>;
  } catch {
    throw new Error("WhiteDNS profile payload is not valid JSON");
  }
  if (root.schema !== "whitedns.profile") {
    throw new Error("Unsupported profile schema (expected whitedns.profile)");
  }
  if (root.version !== undefined && Number(root.version) !== 1) {
    throw new Error("Unsupported profile version");
  }
  const profile = root.profile as Record<string, unknown> | undefined;
  const server = profile?.server as Record<string, unknown> | undefined;
  if (!profile || !server) throw new Error("Profile is missing its server section");
  const domains = Array.isArray(server.domains)
    ? server.domains
        .map((entry) => String(entry).trim().replace(/\.$/, ""))
        .filter(Boolean)
    : [];
  const domain = (String(server.domain ?? "").trim().replace(/\.$/, "") || domains[0] || "");
  if (!domain) throw new Error("Tunnel domain is missing");

  let provider: Settings["dns_provider"];
  const declared = String(root.import_type ?? "").trim().toLowerCase();
  if (scheme === "soar") provider = "soar";
  else if (scheme === "masterdns") provider = "masterdns";
  else if (scheme === "stormdns") {
    provider =
      declared === "soar" ? "soar" : declared === "masterdns" ? "masterdns" : "stormdns";
  } else if (scheme === "cottendns") provider = "masterdns";
  else throw new Error(`Unsupported profile scheme "${scheme}"`);

  const warnings: string[] = [];
  if (scheme === "cottendns") {
    warnings.push("CottenDNS profiles are opened with the MasterDNS client; connect only if your server is MasterDNS-compatible.");
  }
  if (domains.length > 1) warnings.push("Only the first tunnel domain from the profile is used.");
  const name = String(profile.name ?? "").trim() || undefined;
  const resolverEntries = Array.isArray(profile.resolvers)
    ? profile.resolvers.map((entry) => String(entry).trim()).filter(Boolean)
    : [];

  if (provider === "soar") {
    const pubkey = normalizeSoarKey(server.public_key ?? server.publicKey);
    const soar = profile.soarSettings as Record<string, unknown> | undefined;
    const hasSettings = !!soar && typeof soar === "object";
    const discovery =
      hasSettings && "discovery" in soar ? boolValue(soar.discovery, true) : true;
    const rawCountry =
      hasSettings && "country" in soar ? String(soar.country ?? "") : "IR";
    const country = normalizeCountry(rawCountry);
    const transport = hasSettings ? normalizeTransport(soar.transport) : "auto";
    let resolvers = formatResolvers(provider, resolverEntries, transport, warnings);
    if (!resolvers && !discovery) {
      resolvers = "1.1.1.1";
      warnings.push("Discovery is off and the profile had no resolvers; added 1.1.1.1.");
    }
    return {
      provider,
      name,
      domain,
      pubkey,
      resolvers,
      transport,
      discovery,
      country,
      warnings,
    };
  }

  const method = normalizeEncryption(
    server.encryption_method ?? server.encryptionMethod ?? 1,
    "xor",
  );
  const key = String(
    server.encryption_key ?? server.encryptionKey ?? server.key ?? "",
  ).trim();
  if (method !== "none" && !key) {
    throw new Error("The MasterDNS/StormDNS encryption key is missing in the profile");
  }
  const resolvers = formatResolvers(provider, resolverEntries, "auto", warnings);
  return {
    provider,
    name,
    domain,
    resolvers,
    encryption: method,
    key,
    warnings,
  };
}

function getFirst(
  params: URLSearchParams | Map<string, string>,
  names: string[],
): string {
  if (params instanceof URLSearchParams) {
    for (const name of names) {
      const value = params.get(name);
      if (value) return value;
    }
    for (const name of names) {
      for (const [key, value] of params.entries()) {
        if (normalizeKey(key) === normalizeKey(name) && value) return value;
      }
    }
    return "";
  }
  for (const name of names) {
    const value = params.get(normalizeKey(name));
    if (value) return value;
  }
  return "";
}

function normalizeKey(value: string): string {
  return value.trim().toLowerCase().replace(/[-_]/g, "");
}

function allResolvers(params: URLSearchParams | Map<string, string>): string[] {
  const values: string[] = [];
  if (params instanceof URLSearchParams) {
    for (const [key, value] of params.entries()) {
      const normalized = normalizeKey(key);
      if (normalized === "resolver" || normalized === "resolvers" || normalized === "dns") {
        values.push(...splitResolverText(value));
      }
    }
  } else {
    const value = params.get("resolver") ?? params.get("resolvers");
    if (value) values.push(...splitResolverText(value));
  }
  return values;
}

function parseSoarUrl(text: string): DnsLinkResult {
  const url = new URL(text);
  const warnings: string[] = [];
  const params = url.searchParams;
  const domain = (getFirst(params, ["domain", "zone"]) || url.hostname)
    .trim()
    .replace(/\.$/, "");
  if (!domain) throw new Error("Soar tunnel domain is missing");
  let pubkey = getFirst(params, ["pk", "pubkey", "public_key", "publickey", "server_key", "key"]);
  if (!pubkey && url.username) pubkey = decodeURIComponent(url.username);
  pubkey = normalizeSoarKey(pubkey.replace(/ /g, "+"));
  const explicitResolvers = allResolvers(params).filter((entry) => entry !== "auto");
  const hasAuto = allResolvers(params).some((entry) => entry === "auto");
  const discoveryParam = getFirst(params, ["discovery"]);
  const discovery =
    discoveryParam !== ""
      ? boolValue(discoveryParam)
      : hasAuto || explicitResolvers.length === 0;
  let resolvers = formatResolvers("soar", explicitResolvers, "auto", warnings);
  if (!resolvers && !discovery) {
    resolvers = "1.1.1.1";
    warnings.push("Discovery is off and the link had no resolvers; added 1.1.1.1.");
  }
  const transport = normalizeTransport(getFirst(params, ["tcp", "transport"]));
  const country = normalizeCountry(getFirst(params, ["country", "cc"]));
  const name = url.hash ? decodeURIComponent(url.hash.slice(1)) : undefined;
  return {
    provider: "soar",
    name: name || undefined,
    domain,
    pubkey,
    resolvers,
    transport,
    discovery,
    country,
    warnings,
  };
}

function parseMasterUrl(scheme: string, text: string): DnsLinkResult {
  const url = new URL(text);
  const warnings: string[] = [];
  const params = url.searchParams;
  const domain = (getFirst(params, ["domain", "zone"]) || url.hostname)
    .trim()
    .replace(/\.$/, "");
  if (!domain) throw new Error("MasterDNS tunnel domain is missing");
  let provider: Settings["dns_provider"] =
    scheme === "stormdns" ? "stormdns" : "masterdns";
  const declared = getFirst(params, ["type", "import_type"]).toLowerCase();
  if (scheme === "stormdns" && declared === "soar") provider = "soar";
  if (provider === "soar") {
    const pubkey = normalizeSoarKey(getFirst(params, ["public_key", "publickey", "pk", "key"]));
    const entries = allResolvers(params);
    const discovery = boolValue(getFirst(params, ["discovery"]), entries.length === 0);
    const resolvers = formatResolvers("soar", entries, "auto", warnings) ||
      (discovery ? "" : "1.1.1.1");
    return {
      provider,
      name: url.hash ? decodeURIComponent(url.hash.slice(1)) : undefined,
      domain,
      pubkey,
      resolvers,
      transport: normalizeTransport(getFirst(params, ["tcp", "transport"])),
      discovery,
      country: normalizeCountry(getFirst(params, ["country", "cc"])),
      warnings,
    };
  }
  const method = normalizeEncryption(getFirst(params, ["encryption", "encryption_method"]), "xor");
  const key = getFirst(params, ["key", "mkey", "encryption_key"]);
  if (method !== "none" && !key) {
    throw new Error("The MasterDNS/StormDNS encryption key is missing in the link");
  }
  const entries = allResolvers(params);
  const resolvers = formatResolvers(provider, entries, "auto", warnings);
  return {
    provider,
    name: url.hash ? decodeURIComponent(url.hash.slice(1)) : undefined,
    domain,
    resolvers,
    encryption: method,
    key,
    warnings,
  };
}

function parseDnstUrl(text: string): DnsLinkResult {
  // Base64 JSON form has no slash after dnst:// (the domain authority does).
  const body = text.slice("dnst://".length).replace(/#.*$/, "").trim();
  let transportType: string;
  let domain: string;
  let params: Map<string, string>;
  let backendType: string;
  let tag = "";

  if (!body.includes("/")) {
    let doc: Record<string, unknown>;
    try {
      doc = JSON.parse(decodeBase64(body)) as Record<string, unknown>;
    } catch {
      throw new Error("dnst:// payload is not valid base64 JSON");
    }
    const transport = (doc.transport ?? {}) as Record<string, unknown>;
    const backend = (doc.backend ?? {}) as Record<string, unknown>;
    transportType = String(transport.type ?? "").toLowerCase();
    domain = String(transport.domain ?? "").trim().replace(/\.$/, "");
    backendType = String(backend.type ?? "").toLowerCase();
    tag = String(doc.tag ?? "");
    params = new Map();
    const putParam = (key: string, value: unknown) => {
      const normalized = normalizeKey(key);
      if (typeof value === "string") params.set(normalized, value);
      else if (Array.isArray(value)) params.set(normalized, value.map((item) => String(item)).join(","));
      else if (value !== null && value !== undefined) params.set(normalized, JSON.stringify(value));
    };
    for (const [key, value] of Object.entries(transport)) {
      if (key === "type" || key === "domain") continue;
      putParam(key, value);
    }
    for (const [key, value] of Object.entries(backend)) {
      if (key === "type") continue;
      putParam(key, value);
    }
  } else {
    const url = new URL(text);
    const parts = url.pathname.split("/").filter(Boolean);
    if (parts.length < 2) throw new Error("dnst:// link path must be /<transport>/<backend>");
    transportType = parts[0].toLowerCase();
    backendType = parts[1].toLowerCase();
    domain = url.hostname.replace(/\.$/, "");
    params = new Map();
    for (const [key, value] of url.searchParams.entries()) params.set(normalizeKey(key), value);
    tag = url.hash ? decodeURIComponent(url.hash.slice(1)) : "";
  }
  if (!domain) throw new Error("dnst:// link is missing the tunnel domain");
  if (!["socks", "custom"].includes(backendType)) {
    throw new Error(
      `dnst:// links with the "${backendType || "unknown"}" backend are not supported; use a SOCKS/custom tunnel link`,
    );
  }
  const warnings: string[] = [];
  const entries = allResolvers(params);
  if (transportType === "masterdns") {
    const method = normalizeEncryption(params.get("encryption"), "xor");
    const key = params.get("mkey") ?? params.get("key") ?? "";
    if (method !== "none" && !key) throw new Error("MasterDNS link is missing mkey");
    return {
      provider: "masterdns",
      name: tag || undefined,
      domain,
      resolvers: formatResolvers("masterdns", entries, "auto", warnings),
      encryption: method,
      key,
      warnings,
    };
  }
  if (transportType === "dnstt" || transportType === "vaydns" || transportType === "noizdns") {
    const pubkey = normalizeHexKey(params.get("pubkey") ?? params.get("publickey"), "Server public key");
    const compat = boolValue(params.get("dnsttcompat") ?? params.get("compat"), false);
    let provider: Settings["dns_provider"];
    if (transportType === "noizdns") provider = "dnstt";
    else if (transportType === "vaydns") provider = compat ? "dnstt" : "vaydns";
    else provider = "dnstt";
    return {
      provider,
      name: tag || undefined,
      domain,
      pubkey,
      resolvers: formatResolvers(provider, entries, "udp", warnings),
      warnings,
    };
  }
  if (transportType === "slipstream") {
    throw new Error("Slipstream tunnel links are not supported by Duru VPN");
  }
  throw new Error(`Unsupported dnst:// transport "${transportType || "unknown"}"`);
}

function parseSlipNet(link: string): DnsLinkResult {
  const lower = link.toLowerCase();
  if (lower.startsWith("slipnet-enc://") || lower.startsWith("slipnet-bundle-enc://")) {
    throw new Error("Encrypted/locked SlipNet profiles are not supported; export a plain slipnet:// link");
  }
  if (!lower.startsWith("slipnet://")) throw new Error("Not a slipnet:// link");
  const body = link.slice("slipnet://".length).replace(/\s+/g, "").replace(/#.*$/, "");
  const fields = decodeBase64(body).split("|");
  const field = (index: number) => (fields[index] ?? "").trim();
  const version = Number(field(0));
  if (!Number.isFinite(version) || version < 16) {
    throw new Error("This SlipNet link version is not supported");
  }
  if (field(31) === "1") throw new Error("Locked SlipNet profiles cannot be imported");
  let type = field(1).toLowerCase();
  if (type.endsWith("_ssh")) {
    throw new Error("SlipNet profiles with SSH chaining are not supported; use the plain tunnel profile");
  }
  const name = field(2) || undefined;
  const domain = field(3).replace(/\.$/, "");
  if (!domain) throw new Error("SlipNet link is missing the tunnel domain");
  const resolverEntries = splitResolverText(field(4)).map((entry) => {
    const match = /^(?:\[([^\]]+)\]|([^:]+))(?::(\d+))?(?::\d+)?$/.exec(entry);
    if (!match) return entry;
    const host = match[1] ?? match[2] ?? "";
    const port = match[3] ? Number(match[3]) : 53;
    return normalizeBareAddress(host, port || 53);
  });
  const warnings: string[] = [];

  if (type === "soar") {
    const pubkey = normalizeSoarKey(field(11));
    const discovery = field(79) === "1" || (field(79) === "" && resolverEntries.length === 0);
    const country = normalizeCountry(field(80));
    const transport = normalizeTransport(field(81));
    let resolvers = formatResolvers("soar", resolverEntries, "auto", warnings);
    if (!resolvers && !discovery) resolvers = "1.1.1.1";
    return { provider: "soar", name, domain, pubkey, resolvers, transport, discovery, country, warnings };
  }
  if (!["dnstt", "sayedns", "vaydns"].includes(type)) {
    throw new Error(`SlipNet tunnel type "${type}" is not supported (use DNSTT, NoizDNS, VayDNS or Soar)`);
  }
  const pubkey = normalizeHexKey(field(11), "Server public key");
  const dnsTransport = field(22).toLowerCase();
  const dohUrl = field(21) || undefined;
  const compat = field(41) === "1";
  const provider: Settings["dns_provider"] =
    type === "vaydns" && !compat ? "vaydns" : "dnstt";
  const entries = resolverEntries.map((entry) => {
    const hp = normalizeBareAddress(entry, dnsTransport === "tls" || dnsTransport === "dot" ? 853 : 53);
    if (dnsTransport === "https" || dnsTransport === "doh") {
      return dohUrl && /^https:\/\//.test(dohUrl) ? `doh://${dohUrl}` : `https://${hp.replace(/:\d+$/, "")}/dns-query`;
    }
    if (dnsTransport === "tls" || dnsTransport === "dot") {
      const port = hp.endsWith(":53") ? `${hp.slice(0, -3)}:853` : hp;
      return `dot://${port}`;
    }
    if (dnsTransport === "tcp") return provider === "vaydns" ? `tcp://${hp}` : `udp://${hp}`;
    return `udp://${hp}`;
  });
  return {
    provider,
    name,
    domain,
    pubkey,
    resolvers: formatResolvers(provider, entries, "udp", warnings),
    warnings,
  };
}

function parseHiddifyUrl(scheme: string, text: string): DnsLinkResult {
  const url = new URL(text);
  const params = url.searchParams;
  const warnings: string[] = [];
  const domain = (getFirst(params, ["domain", "zone"]) || url.hostname).trim().replace(/\.$/, "");
  if (!domain) throw new Error("Tunnel domain is missing in the link");
  let pubkey = getFirst(params, ["pubkey", "publickey", "public_key", "pk", "server_key", "key"]);
  if (!pubkey && url.username) pubkey = decodeURIComponent(url.username);
  pubkey = normalizeHexKey(pubkey, "Server public key");
  const compat = boolValue(getFirst(params, ["dnstt-compat", "dnsttcompat"]), false);
  let provider: Settings["dns_provider"];
  if (scheme === "noizdns") provider = "dnstt";
  else if (scheme === "vaydns") provider = "vaydns";
  else provider = compat ? "dnstt" : "vaydns"; // Hiddify's dnstt:// is VayDNS unless compat
  const dohUrl = getFirst(params, ["doh"]);
  const transportRaw = getFirst(params, ["transport"]).toLowerCase();
  const defaultTransport =
    transportRaw === "doh" || transportRaw === "https"
      ? "doh"
      : transportRaw === "dot" || transportRaw === "tls"
        ? "dot"
        : transportRaw === "tcp"
          ? "tcp"
          : "udp";
  let entries = allResolvers(params);
  if (dohUrl && entries.length === 0) entries = [dohUrl];
  const specs = entries
    .map((entry) => resolverSpec(entry, defaultTransport, dohUrl))
    .filter(Boolean);
  return {
    provider,
    name: url.hash ? decodeURIComponent(url.hash.slice(1)) : undefined,
    domain,
    pubkey,
    resolvers: formatResolvers(provider, specs, "udp", warnings),
    warnings,
  };
}

export function extractDnsLink(input: string): string {
  const trimmed = input.trim();
  const match = /(?:soar|masterdns|stormdns|cottendns|dnstm|dnst|dnstt|vaydns|noizdns|slipnet-(?:bundle-)?enc|slipnet):\/\/[^\s"'<>]+/i.exec(trimmed);
  return (match?.[0] ?? trimmed).replace(/[),.;]+$/, "");
}

export function parseDnsLink(input: string): DnsLinkResult {
  const link = extractDnsLink(input);
  if (!link) throw new Error("Paste a DNS tunnel profile link first");
  const scheme = /^([a-z][a-z0-9+.-]*):\/\//i.exec(link)?.[1]?.toLowerCase();
  if (!scheme) throw new Error("Unsupported link: expected a DNS tunnel profile URL");
  if (scheme === "slipnet-enc" || scheme === "slipnet-bundle-enc") {
    throw new Error("Encrypted/locked SlipNet profiles are not supported; export a plain slipnet:// link");
  }
  const body = link.slice(scheme.length + 3);
  if (scheme === "soar") {
    const head = body.replace(/#.*$/, "").replace(/\?.*$/, "").trim();
    if (head.includes(".") || head.includes("@") || body.includes("?")) return parseSoarUrl(link);
    return parseWhiteDnsProfile("soar", body.replace(/#.*$/, "").replace(/\?.*$/, ""));
  }
  if (scheme === "masterdns" || scheme === "stormdns" || scheme === "cottendns") {
    const raw = body.replace(/#.*$/, "").replace(/\?.*$/, "").trim();
    const looksLikeUrl = body.includes("?") || raw.includes(".") || raw.includes("@");
    if (looksLikeUrl) return parseMasterUrl(scheme, link);
    return parseWhiteDnsProfile(scheme, raw);
  }
  if (scheme === "dnst" || scheme === "dnstm") return parseDnstUrl(link);
  if (scheme === "slipnet") return parseSlipNet(link);
  if (scheme === "dnstt" || scheme === "vaydns" || scheme === "noizdns") {
    return parseHiddifyUrl(scheme, link);
  }
  if (scheme === "slipstream") throw new Error("Slipstream links are not supported by Duru VPN");
  throw new Error(`Unsupported profile link scheme "${scheme}://"`);
}

function resolverLinesForExport(settings: Settings): string[] {
  return settings.dns_resolvers
    .split(/[\n,]/)
    .map((line) => line.trim())
    .filter(Boolean);
}

function dnstResolverValue(entry: string): string {
  if (/^udp:\/\//i.test(entry)) return entry.replace(/^udp:\/\//i, "");
  if (/^tcp:\/\//i.test(entry)) return entry;
  if (/^dot:\/\//i.test(entry)) return entry.replace(/^dot:\/\//i, "tls://");
  if (/^doh:\/\//i.test(entry)) return entry.replace(/^doh:\/\//i, "");
  return entry;
}

export function exportDnsLink(settings: Settings): string {
  const domain = settings.dns_domain.trim().replace(/\.$/, "");
  if (!domain) throw new Error("Enter the tunnel domain before copying a config link");
  const resolverEntries = resolverLinesForExport(settings);
  const provider = settings.dns_provider;
  if (provider === "soar") {
    const pubkey = normalizeSoarKey(settings.dns_pubkey);
    if (!/^[A-Za-z0-9+/_=-]{40,}$/.test(settings.dns_pubkey.trim())) {
      throw new Error("Enter the Soar server public key first");
    }
    const payload = {
      schema: "whitedns.profile",
      version: 1,
      profile: {
        name: domain,
        server: { domain, public_key: pubkey },
        resolvers: resolverEntries.map((entry) => {
          const addr = normalizeBareAddress(entry.replace(/^udp:\/\//i, ""), 53);
          return addr.startsWith("[") ? addr : addr.replace(/:53$/, "");
        }),
        soarSettings: {
          transport: settings.dns_transport,
          discovery: settings.dns_discovery,
          discoveryWant: 2,
          discoveryConcurrency: 2,
          discoveryPaceMs: 1000,
          safeQName: 101,
          maxQName: 253,
          maxAnswer: 1232,
          holdMs: 500,
          maxInflight: 128,
          maxPathWindow: 32,
          maxStreams: 128,
          streamWindowKiB: 256,
          sendBufferKiB: 64,
          sessionIdleSeconds: 90,
          dialTimeoutSeconds: 90,
          country: settings.dns_country ?? "",
        },
      },
    };
    return `soar://${encodeBase64Url(JSON.stringify(payload))}`;
  }
  if (provider === "masterdns" || provider === "stormdns") {
    if (settings.dns_encryption !== "none" && !settings.dns_key.trim()) {
      throw new Error("Enter the encryption key before copying a config link");
    }
    const payload = {
      schema: "whitedns.profile",
      version: 1,
      profile: {
        name: domain,
        server: {
          domain,
          domains: [domain],
          encryption_key: settings.dns_key,
          encryption_method: ENC_TO_ID[settings.dns_encryption] ?? 2,
        },
        resolvers: resolverEntries,
      },
    };
    const scheme = provider === "stormdns" ? "stormdns" : "masterdns";
    return `${scheme}://${encodeBase64Url(JSON.stringify(payload))}`;
  }
  const pubkey = normalizeHexKey(settings.dns_pubkey, "Server public key");
  if (resolverEntries.length === 0) throw new Error("Add at least one resolver before copying a config link");
  const transport = provider === "dnstt" ? "dnstt" : "vaydns";
  const values = resolverEntries
    .map((entry) => dnstResolverValue(entry))
    .filter(Boolean);
  const query = new URLSearchParams();
  query.set("pubkey", pubkey);
  query.set("resolver", values.slice(0, provider === "dnstt" ? 1 : undefined).join(","));
  return `dnst://${domain}/${transport}/socks?${query.toString()}`;
}
