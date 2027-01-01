import test from "node:test";
import assert from "node:assert/strict";
import { exportDnsLink, parseDnsLink } from "../src/dnslinks.ts";

const HEX_KEY = "0123456789abcdef".repeat(4);
const SOAR_KEY = Buffer.from(Array.from({ length: 32 }, (_, i) => i * 7 % 256)).toString("base64");

function b64url(value) {
  return Buffer.from(JSON.stringify(value), "utf8").toString("base64url");
}

function whiteDns(profile, extra = {}) {
  return { schema: "whitedns.profile", version: 1, profile, ...extra };
}

function soarProfile(overrides = {}) {
  const profile = {
    name: "WhiteDNS Public",
    resolvers: ["1.1.1.1", "8.8.8.8"],
    server: {
      domain: "itbhjizfguh2zhbij3fi5i.soar.whitedns.download",
      public_key: SOAR_KEY,
    },
    soarSettings: {
      transport: "auto",
      discovery: true,
      country: "IR",
    },
  };
  return whiteDns({ ...profile, ...overrides.profile });
}

function baseSettings(overrides = {}) {
  return {
    dns_provider: "soar",
    dns_domain: "t.example.com",
    dns_pubkey: SOAR_KEY,
    dns_resolvers: "1.1.1.1\n8.8.8.8",
    dns_encryption: "chacha20",
    dns_key: "",
    dns_transport: "auto",
    dns_discovery: true,
    dns_country: "IR",
    ...overrides,
  };
}

function slipLink(overrides = {}) {
  const fields = Array(84).fill("");
  fields[0] = "30";
  fields[1] = "dnstt";
  fields[2] = "Slip profile";
  fields[3] = "s.example.com";
  fields[4] = "1.1.1.1:53:0,8.8.8.8:53:0";
  fields[11] = HEX_KEY;
  fields[22] = "udp";
  for (const [index, value] of Object.entries(overrides)) {
    fields[Number(index)] = value;
  }
  return `slipnet://${Buffer.from(fields.join("|"), "utf8").toString("base64")}`;
}

test("soar:// WhiteDNS profile decodes server, resolvers and settings", () => {
  const result = parseDnsLink(`soar://${b64url(soarProfile())}`);
  assert.equal(result.provider, "soar");
  assert.equal(result.name, "WhiteDNS Public");
  assert.equal(result.domain, "itbhjizfguh2zhbij3fi5i.soar.whitedns.download");
  assert.equal(result.pubkey, SOAR_KEY);
  assert.equal(result.resolvers, "1.1.1.1\n8.8.8.8");
  assert.equal(result.transport, "auto");
  assert.equal(result.discovery, true);
  assert.equal(result.country, "IR");
  assert.deepEqual(result.warnings, []);
});

test("soar:// profile accepts hex public keys and defaults discovery to IR", () => {
  const result = parseDnsLink(
    `soar://${b64url(
      whiteDns({
        name: "Hex",
        resolvers: [],
        server: { domain: "hex.example.com", public_key: HEX_KEY },
      }),
    )}`,
  );
  assert.equal(result.pubkey, Buffer.from(HEX_KEY, "hex").toString("base64"));
  assert.equal(result.discovery, true);
  assert.equal(result.country, "IR");
  assert.equal(result.resolvers, "");
});

test("soar:// profile without discovery and resolvers adds a fallback warning", () => {
  const result = parseDnsLink(
    `soar://${b64url(
      soarProfile({
        profile: {
          name: "No resolvers",
          resolvers: [],
          server: { domain: "n.example.com", public_key: SOAR_KEY },
          soarSettings: { discovery: false, country: "DE", transport: "only" },
        },
      }),
    )}`,
  );
  assert.equal(result.discovery, false);
  assert.equal(result.country, "DE");
  assert.equal(result.transport, "only");
  assert.equal(result.resolvers, "1.1.1.1");
  assert.equal(result.warnings.length, 1);
});

test("soar:// URL forms parse query parameters and public key username", () => {
  const link =
    `soar://t.example.com?pk=${encodeURIComponent(SOAR_KEY)}` +
    `&resolvers=${encodeURIComponent("1.1.1.1,8.8.8.8:53")}` +
    "&country=ir&tcp=only&discovery=false#My%20Profile";
  const result = parseDnsLink(link);
  assert.equal(result.provider, "soar");
  assert.equal(result.domain, "t.example.com");
  assert.equal(result.pubkey, SOAR_KEY);
  assert.equal(result.resolvers, "1.1.1.1\n8.8.8.8");
  assert.equal(result.discovery, false);
  assert.equal(result.country, "IR");
  assert.equal(result.transport, "only");
  assert.equal(result.name, "My Profile");

  const usernameForm = parseDnsLink(
    `soar://${encodeURIComponent(SOAR_KEY)}@u.example.com?resolvers=auto#User`,
  );
  assert.equal(usernameForm.domain, "u.example.com");
  assert.equal(usernameForm.pubkey, SOAR_KEY);
  assert.equal(usernameForm.discovery, true);
  assert.equal(usernameForm.resolvers, "");
  assert.equal(usernameForm.name, "User");
});

test("masterdns://, stormdns:// and cottendns:// share the WhiteDNS profile shape", () => {
  const profile = whiteDns({
    name: "Master",
    resolvers: ["9.9.9.9"],
    server: {
      domain: "m.example.com",
      encryption_key: "shared-secret",
      encryption_method: 5,
    },
  });
  const master = parseDnsLink(`masterdns://${b64url(profile)}`);
  assert.equal(master.provider, "masterdns");
  assert.equal(master.domain, "m.example.com");
  assert.equal(master.encryption, "aes-256-gcm");
  assert.equal(master.key, "shared-secret");
  assert.equal(master.resolvers, "9.9.9.9");

  const storm = parseDnsLink(`stormdns://${b64url(profile)}`);
  assert.equal(storm.provider, "stormdns");

  const cotton = parseDnsLink(`cottendns://${b64url(profile)}`);
  assert.equal(cotton.provider, "masterdns");
  assert.ok(cotton.warnings.some((line) => line.includes("CottenDNS")));
});

test("masterdns URL form parses key, encryption and resolvers", () => {
  const result = parseDnsLink(
    "masterdns://t.example.com?key=secret&encryption=xor&resolver=1.1.1.1&resolver=8.8.8.8#M",
  );
  assert.equal(result.provider, "masterdns");
  assert.equal(result.encryption, "xor");
  assert.equal(result.key, "secret");
  assert.equal(result.resolvers, "1.1.1.1\n8.8.8.8");
  assert.equal(result.name, "M");
});

test("dnst:// readable URL carries transport, backend and resolver parameters", () => {
  const dnstt = parseDnsLink(
    `dnst://t.example.com/dnstt/socks?pubkey=${HEX_KEY}&resolver=1.1.1.1#Tag`,
  );
  assert.equal(dnstt.provider, "dnstt");
  assert.equal(dnstt.domain, "t.example.com");
  assert.equal(dnstt.pubkey, HEX_KEY);
  assert.equal(dnstt.resolvers, "udp://1.1.1.1:53");
  assert.equal(dnstt.name, "Tag");

  const vay = parseDnsLink(
    `dnst://t.example.com/vaydns/socks?pubkey=${HEX_KEY}&resolver=${encodeURIComponent(
      "udp://1.1.1.1:53,dot://dns.google",
    )}`,
  );
  assert.equal(vay.provider, "vaydns");
  assert.equal(vay.resolvers, "udp://1.1.1.1:53\ndot://dns.google:853");

  const compat = parseDnsLink(
    `dnst://t.example.com/vaydns/socks?pubkey=${HEX_KEY}&resolver=1.1.1.1&dnstt-compat=1`,
  );
  assert.equal(compat.provider, "dnstt");
});

test("dnst:// base64 JSON form supports arrays and masterdns keys", () => {
  const master = parseDnsLink(
    `dnst://${b64url({
      tag: "JSON",
      transport: {
        type: "masterdns",
        domain: "j.example.com",
        mkey: "secret",
        encryption: "aes-256-gcm",
        resolvers: ["1.1.1.1", "8.8.8.8"],
      },
      backend: { type: "socks" },
    })}`,
  );
  assert.equal(master.provider, "masterdns");
  assert.equal(master.name, "JSON");
  assert.equal(master.domain, "j.example.com");
  assert.equal(master.key, "secret");
  assert.equal(master.encryption, "aes-256-gcm");
  assert.equal(master.resolvers, "1.1.1.1\n8.8.8.8");

  assert.throws(
    () =>
      parseDnsLink(
        `dnst://${b64url({
          transport: { type: "dnstt", domain: "x.example.com", pubkey: HEX_KEY },
          backend: { type: "ssh" },
        })}`,
      ),
    /backend/,
  );
  assert.throws(
    () => parseDnsLink(`dnst://t.example.com/slipstream/socks?pubkey=${HEX_KEY}`),
    /Slipstream/,
  );
});

test("dnstt://, vaydns:// and noizdns:// URL forms map to the right engine", () => {
  const hiddifyDnstt = parseDnsLink(`dnstt://${HEX_KEY}@v.example.com?resolver=1.1.1.1`);
  assert.equal(hiddifyDnstt.provider, "vaydns");
  assert.equal(hiddifyDnstt.resolvers, "udp://1.1.1.1:53");

  const compat = parseDnsLink(
    `dnstt://${HEX_KEY}@v.example.com?resolver=1.1.1.1&dnstt-compat=1#C`,
  );
  assert.equal(compat.provider, "dnstt");
  assert.equal(compat.name, "C");

  const vay = parseDnsLink(
    `vaydns://${HEX_KEY}@v.example.com?resolver=1.1.1.1&transport=dot`,
  );
  assert.equal(vay.provider, "vaydns");
  assert.equal(vay.resolvers, "dot://1.1.1.1:853");

  const noiz = parseDnsLink(`noizdns://${HEX_KEY}@n.example.com?resolver=1.1.1.1`);
  assert.equal(noiz.provider, "dnstt");

  const doh = parseDnsLink(
    `vaydns://${HEX_KEY}@d.example.com?transport=doh&doh=${encodeURIComponent(
      "https://dns.google/dns-query",
    )}`,
  );
  assert.equal(doh.resolvers, "doh://https://dns.google/dns-query");
});

test("slipnet:// DNSTT, VayDNS and NoizDNS profiles decode pipe fields", () => {
  const dnstt = parseDnsLink(slipLink());
  assert.equal(dnstt.provider, "dnstt");
  assert.equal(dnstt.name, "Slip profile");
  assert.equal(dnstt.domain, "s.example.com");
  assert.equal(dnstt.pubkey, HEX_KEY);
  assert.equal(dnstt.resolvers, "udp://1.1.1.1:53");
  assert.ok(dnstt.warnings.some((line) => line.includes("one resolver")));

  const vay = parseDnsLink(slipLink({ 1: "vaydns", 22: "tls" }));
  assert.equal(vay.provider, "vaydns");
  assert.equal(vay.resolvers, "dot://1.1.1.1:853\ndot://8.8.8.8:853");

  const compat = parseDnsLink(slipLink({ 1: "vaydns", 41: "1" }));
  assert.equal(compat.provider, "dnstt");

  const noiz = parseDnsLink(slipLink({ 1: "sayedns" }));
  assert.equal(noiz.provider, "dnstt");
});

test("slipnet:// Soar profiles map discovery, country and TCP mode", () => {
  const result = parseDnsLink(
    slipLink({
      1: "soar",
      3: "soar.example.com",
      4: "",
      11: SOAR_KEY,
      79: "1",
      80: "ir",
      81: "only",
    }),
  );
  assert.equal(result.provider, "soar");
  assert.equal(result.domain, "soar.example.com");
  assert.equal(result.pubkey, SOAR_KEY);
  assert.equal(result.discovery, true);
  assert.equal(result.country, "IR");
  assert.equal(result.transport, "only");
  assert.equal(result.resolvers, "");
});

test("slipnet:// rejects locked, encrypted, SSH and unsupported profiles", () => {
  assert.throws(
    () => parseDnsLink(`slipnet://${Buffer.from("x").toString("base64")}`),
    /not supported/,
  );
  assert.throws(
    () => parseDnsLink(`slipnet-enc://${Buffer.from("x").toString("base64")}`),
    /Encrypted/,
  );
  assert.throws(() => parseDnsLink(slipLink({ 31: "1" })), /Locked/);
  assert.throws(() => parseDnsLink(slipLink({ 1: "soar_ssh" })), /SSH/);
  assert.throws(() => parseDnsLink(slipLink({ 1: "vless" })), /not supported/);
});

test("soar export round-trips through parseDnsLink", () => {
  const link = exportDnsLink(baseSettings());
  assert.ok(link.startsWith("soar://"));
  const parsed = parseDnsLink(link);
  assert.equal(parsed.provider, "soar");
  assert.equal(parsed.domain, "t.example.com");
  assert.equal(parsed.pubkey, SOAR_KEY);
  assert.equal(parsed.resolvers, "1.1.1.1\n8.8.8.8");
  assert.equal(parsed.transport, "auto");
  assert.equal(parsed.discovery, true);
  assert.equal(parsed.country, "IR");
});

test("masterdns, stormdns, dnstt and vaydns export round-trip through dnst://", () => {
  const masterSettings = baseSettings({
    dns_provider: "masterdns",
    dns_domain: "m.example.com",
    dns_pubkey: "",
    dns_key: "secret",
    dns_encryption: "aes-256-gcm",
  });
  const masterLink = exportDnsLink(masterSettings);
  assert.ok(masterLink.startsWith("masterdns://"));
  const master = parseDnsLink(masterLink);
  assert.equal(master.provider, "masterdns");
  assert.equal(master.domain, "m.example.com");
  assert.equal(master.key, "secret");
  assert.equal(master.encryption, "aes-256-gcm");
  assert.equal(master.resolvers, "1.1.1.1\n8.8.8.8");

  const storm = parseDnsLink(
    exportDnsLink({ ...masterSettings, dns_provider: "stormdns" }),
  );
  assert.equal(storm.provider, "stormdns");

  const dnstt = parseDnsLink(
    exportDnsLink(
      baseSettings({
        dns_provider: "dnstt",
        dns_domain: "d.example.com",
        dns_pubkey: HEX_KEY,
        dns_resolvers: "udp://1.1.1.1:53",
        dns_discovery: false,
        dns_country: null,
      }),
    ),
  );
  assert.equal(dnstt.provider, "dnstt");
  assert.equal(dnstt.domain, "d.example.com");
  assert.equal(dnstt.pubkey, HEX_KEY);
  assert.equal(dnstt.resolvers, "udp://1.1.1.1:53");

  const vay = parseDnsLink(
    exportDnsLink(
      baseSettings({
        dns_provider: "vaydns",
        dns_domain: "v.example.com",
        dns_pubkey: HEX_KEY,
        dns_resolvers: "udp://1.1.1.1:53\ndot://dns.google:853",
        dns_discovery: false,
        dns_country: null,
      }),
    ),
  );
  assert.equal(vay.provider, "vaydns");
  assert.equal(vay.resolvers, "udp://1.1.1.1:53\ndot://dns.google:853");
});

test("parseDnsLink trims pasted text and export validates required fields", () => {
  const result = parseDnsLink(
    `  ${slipLink({ 80: "de" })}.  `,
  );
  assert.equal(result.domain, "s.example.com");

  assert.throws(() => exportDnsLink(baseSettings({ dns_domain: " " })), /domain/);
  assert.throws(
    () => exportDnsLink(baseSettings({ dns_pubkey: "not-a-key" })),
    /base64/,
  );
  assert.throws(
    () =>
      exportDnsLink(
        baseSettings({
          dns_provider: "masterdns",
          dns_pubkey: "",
          dns_key: "",
          dns_encryption: "chacha20",
        }),
      ),
    /encryption key/,
  );
  assert.throws(
    () =>
      exportDnsLink(
        baseSettings({
          dns_provider: "dnstt",
          dns_pubkey: "zz",
          dns_resolvers: "udp://1.1.1.1:53",
        }),
      ),
    /public key/,
  );
  assert.throws(
    () =>
      exportDnsLink(
        baseSettings({
          dns_provider: "vaydns",
          dns_pubkey: HEX_KEY,
          dns_resolvers: "",
        }),
      ),
    /resolver/,
  );
});
