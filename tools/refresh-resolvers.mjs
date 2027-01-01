#!/usr/bin/env node
// Discover and test public DNS resolvers for Duru VPN's verified list.
//
// Scheduled every 2 hours by .github/workflows/refresh-resolvers.yml and also
// runnable locally:
//
//   node tools/refresh-resolvers.mjs --out resolvers/verified.json
//
// The output is published to the `resolvers` branch and bundled as a fallback
// in the app. Resolvers are tested over UDP/53 with two independent A queries.

import dgram from "node:dgram";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";

const args = process.argv.slice(2);
function arg(name, fallback) {
  const i = args.indexOf(name);
  return i >= 0 && args[i + 1] ? args[i + 1] : fallback;
}
const OUT = resolve(arg("--out", "resolvers/verified.json"));
const PUBLISHED_URL =
  "https://raw.githubusercontent.com/arsalan-codes/duru-vpn/resolvers/verified.json";
const CONCURRENCY = Math.max(1, Number(arg("--concurrency", "160")) || 160);
const TIMEOUT = Math.max(250, Number(arg("--timeout", "1400")) || 1400);
const MAX_CANDIDATES = Math.max(20, Number(arg("--max-candidates", "3600")) || 3600);
const MAX_VERIFIED = Math.max(20, Number(arg("--max-verified", "350")) || 350);
const SOURCES = {
  public_dns:
    "https://public-dns.info/nameservers.csv",
  ir_throne:
    "https://raw.githubusercontent.com/throneproj/Throne/dev/res/scanner/iran-resolvers.txt",
  ir_dnstt:
    "https://raw.githubusercontent.com/dnstt-xyz/dnstt_xyz_app/main/assets/dns/ir.json",
};

const CURATED = [
  ["1.1.1.1", "AU"], ["1.0.0.1", "AU"],
  ["1.1.1.2", "AU"], ["1.0.0.2", "AU"],
  ["8.8.8.8", "US"], ["8.8.4.4", "US"],
  ["9.9.9.9", "CH"], ["149.112.112.112", "CH"],
  ["9.9.9.10", "CH"], ["149.112.112.10", "CH"],
  ["208.67.222.222", "US"], ["208.67.220.220", "US"],
  ["94.140.14.14", "CY"], ["94.140.15.15", "CY"],
  ["185.222.222.222", "NL"], ["45.11.45.11", "NL"],
  ["76.76.2.0", "CA"], ["76.76.10.0", "CA"],
  ["194.242.2.2", "NL"], ["185.228.168.9", "US"],
  ["156.154.70.1", "US"], ["156.154.71.1", "US"],
];

function isPublicIPv4(value) {
  if (!/^(?:\d{1,3}\.){3}\d{1,3}$/.test(value)) return false;
  const octets = value.split(".").map(Number);
  if (octets.some((n) => n < 0 || n > 255)) return false;
  const [a, b] = octets;
  if (a === 0 || a === 10 || a === 127 || a >= 224) return false;
  if (a === 100 && b >= 64 && b <= 127) return false;
  if (a === 169 && b === 254) return false;
  if (a === 172 && b >= 16 && b <= 31) return false;
  if (a === 192 && b === 168) return false;
  if (a === 192 && b === 0 && octets[2] === 2) return false;
  if (a === 198 && b === 51 && octets[2] === 100) return false;
  if (a === 203 && b === 0 && octets[2] === 113) return false;
  return true;
}

function clampReliability(value) {
  const n = Number(value);
  if (!Number.isFinite(n)) return 0.85;
  return Math.max(0, Math.min(1, n > 1 ? n / 100 : n));
}

function addCandidate(map, ip, source, options = {}) {
  if (!isPublicIPv4(ip)) return;
  let entry = map.get(ip);
  if (!entry) {
    entry = { ip, country: null, reliability: 0, sources: new Set() };
    map.set(ip, entry);
  }
  entry.sources.add(source);
  if (options.country) {
    const code = String(options.country).trim().toUpperCase();
    if (/^[A-Z]{2}$/.test(code)) entry.country = code;
  }
  if (options.reliability !== undefined) {
    entry.reliability = Math.max(entry.reliability, clampReliability(options.reliability));
  }
}

async function fetchText(url, timeoutMs = 25000) {
  const response = await fetch(url, {
    headers: { "User-Agent": "DuruVPN-Resolvers/1.0", Accept: "*/*" },
    signal: AbortSignal.timeout(timeoutMs),
    redirect: "follow",
  });
  if (!response.ok) throw new Error(`HTTP ${response.status} for ${url}`);
  return await response.text();
}

function encodeName(name) {
  const parts = [];
  for (const label of name.replace(/\.$/, "").split(".")) {
    const bytes = Buffer.from(label, "ascii");
    parts.push(Buffer.from([bytes.length]), bytes);
  }
  parts.push(Buffer.from([0]));
  return Buffer.concat(parts);
}

function buildQuery(id, name) {
  const header = Buffer.alloc(12);
  header.writeUInt16BE(id, 0);
  header.writeUInt16BE(0x0100, 2); // recursion desired
  header.writeUInt16BE(1, 4);
  return Buffer.concat([
    header,
    encodeName(name),
    Buffer.from([0, 1, 0, 1]), // A, IN
  ]);
}

function skipName(message, offset) {
  let jumps = 0;
  while (offset < message.length && jumps++ < 128) {
    const length = message[offset];
    if ((length & 0xc0) === 0xc0) return offset + 2;
    if (length === 0) return offset + 1;
    offset += 1 + length;
  }
  return -1;
}

function validAnswer(message, id) {
  if (!Buffer.isBuffer(message) || message.length < 12) return false;
  if (message.readUInt16BE(0) !== id) return false;
  const flags = message.readUInt16BE(2);
  if ((flags & 0x8000) === 0 || (flags & 0x000f) !== 0) return false;
  const qd = message.readUInt16BE(4);
  const an = message.readUInt16BE(6);
  if (qd < 1 || an < 1) return false;
  let offset = 12;
  for (let i = 0; i < qd; i++) {
    offset = skipName(message, offset);
    if (offset < 0 || offset + 4 > message.length) return false;
    offset += 4;
  }
  for (let i = 0; i < an; i++) {
    offset = skipName(message, offset);
    if (offset < 0 || offset + 10 > message.length) return false;
    const type = message.readUInt16BE(offset);
    const cls = message.readUInt16BE(offset + 2);
    const rdlength = message.readUInt16BE(offset + 8);
    offset += 10;
    if (offset + rdlength > message.length) return false;
    if (type === 1 && cls === 1 && rdlength === 4) return true;
    offset += rdlength;
  }
  return false;
}

function queryA(ip, name, timeoutMs) {
  return new Promise((done) => {
    const socket = dgram.createSocket("udp4");
    const id = Math.floor(Math.random() * 0xffff);
    const started = performance.now();
    let finished = false;
    const finish = (value) => {
      if (finished) return;
      finished = true;
      clearTimeout(timer);
      try { socket.close(); } catch { /* already closed */ }
      done(value);
    };
    const timer = setTimeout(() => finish(null), timeoutMs);
    socket.once("error", () => finish(null));
    socket.once("message", (message) => {
      finish(validAnswer(message, id) ? performance.now() - started : null);
    });
    socket.send(buildQuery(id, name), 53, ip, (err) => {
      if (err) finish(null);
    });
  });
}

async function probe(ip) {
  const first = await queryA(ip, "example.com", TIMEOUT);
  if (first === null) return null;
  const second = await queryA(ip, "cloudflare.com", TIMEOUT);
  if (second === null) return null;
  return Math.max(1, Math.round((first + second) / 2));
}

async function main() {
  // A reserved TEST-NET address must never answer DNS. If it does, this
  // network transparently intercepts all UDP/53 traffic and any "verified"
  // result would be fake (common on home ISP captive resolvers).
  const control = await queryA("192.0.2.1", "example.com", 1000);
  if (control !== null) {
    throw new Error(
      "this network intercepts all UDP/53 traffic (reserved TEST-NET 192.0.2.1 answered); run resolver testing on GitHub Actions",
    );
  }
  const candidates = new Map();
  for (const [ip, country] of CURATED) {
    addCandidate(candidates, ip, "curated", { country, reliability: 1 });
  }

  // Re-test the previous verified list so an upstream outage never empties it.
  try {
    const previous = JSON.parse(readFileSync(OUT, "utf8"));
    for (const row of previous.verified || []) {
      if (typeof row?.ip === "string") {
        addCandidate(candidates, row.ip, "previous", {
          country: row.country,
          reliability: row.reliability,
        });
      }
    }
  } catch { /* first run locally */ }
  try {
    const previous = JSON.parse(await fetchText(PUBLISHED_URL, 15000));
    let carried = 0;
    for (const row of previous.verified || []) {
      if (typeof row?.ip === "string") {
        addCandidate(candidates, row.ip, "previous", {
          country: row.country,
          reliability: row.reliability,
        });
        carried++;
      }
    }
    if (carried > 0) console.error(`previous published list: ${carried} resolvers`);
  } catch { /* branch not published yet */ }

  try {
    const csv = await fetchText(SOURCES.public_dns, 40000);
    const rows = csv.trim().split(/\r?\n/).slice(1);
    const parsed = [];
    for (const line of rows) {
      const cols = line.split(",");
      const ip = (cols[0] || "").trim();
      if (!isPublicIPv4(ip)) continue;
      const rel = clampReliability(cols[9]);
      if (rel < 0.75) continue;
      parsed.push({
        ip,
        country: (cols[4] || "").trim(),
        reliability: rel,
        ir: (cols[4] || "").trim().toUpperCase() === "IR",
      });
    }
    parsed.sort((a, b) => b.reliability - a.reliability || a.ip.localeCompare(b.ip));
    let taken = 0;
    for (const row of parsed) {
      if (row.ir && row.reliability >= 0.6) {
        const irCount = [...candidates.values()].filter((c) => c.country === "IR").length;
        if (irCount < 180) {
          addCandidate(candidates, row.ip, "public_dns", row);
        }
      }
      if (taken >= 700) break;
      if (row.reliability < 0.9) continue;
      addCandidate(candidates, row.ip, "public_dns", row);
      taken++;
    }
    console.error(`public-dns.info: ${rows.length} rows, ${taken} high-reliability candidates`);
  } catch (error) {
    console.error(`public-dns.info source failed: ${error.message}`);
  }

  try {
    const list = await fetchText(SOURCES.ir_throne);
    const ips = list
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter((line) => line && !line.startsWith("#") && isPublicIPv4(line));
    for (const ip of ips.slice(0, 600)) {
      addCandidate(candidates, ip, "ir_throne", { country: "IR", reliability: 0.9 });
    }
    console.error(`throneproj Iran list: ${ips.length} addresses`);
  } catch (error) {
    console.error(`throneproj Iran source failed: ${error.message}`);
  }

  try {
    const data = JSON.parse(await fetchText(SOURCES.ir_dnstt));
    const servers = Array.isArray(data?.servers) ? data.servers : [];
    for (const server of servers) {
      if (typeof server?.ip === "string") {
        addCandidate(candidates, server.ip, "ir_dnstt", { country: "IR", reliability: 0.9 });
      }
    }
    console.error(`dnstt.xyz Iran list: ${servers.length} addresses`);
  } catch (error) {
    console.error(`dnstt.xyz Iran source failed: ${error.message}`);
  }

  // Keep curated and previous entries first, then the regional/public lists.
  const all = [...candidates.values()]
    .map((c) => ({ ...c, priority: c.sources.has("curated") ? 0 : c.sources.has("previous") ? 1 : 2 }))
    .sort((a, b) => a.priority - b.priority || b.reliability - a.reliability || a.ip.localeCompare(b.ip))
    .slice(0, MAX_CANDIDATES);

  console.error(`testing ${all.length} resolver candidates (${CONCURRENCY} workers, ${TIMEOUT} ms)...`);
  const started = Date.now();
  let next = 0;
  let tested = 0;
  const passed = [];
  async function worker() {
    while (true) {
      const index = next++;
      if (index >= all.length) return;
      const candidate = all[index];
      const latency = await probe(candidate.ip);
      tested++;
      if (tested % 250 === 0) {
        console.error(`progress: ${tested}/${all.length}, verified ${passed.length}, ${((Date.now() - started) / 1000).toFixed(0)}s`);
      }
      if (latency === null) continue;
      const reliability = candidate.reliability > 0 ? candidate.reliability : 0.85;
      passed.push({
        ip: candidate.ip,
        port: 53,
        latency_ms: latency,
        country: candidate.country || null,
        reliability: Math.round(reliability * 100) / 100,
        sources: [...candidate.sources].filter((source) => source !== "previous"),
        score: Math.round(latency + (1 - reliability) * 250),
      });
    }
  }
  await Promise.all(Array.from({ length: CONCURRENCY }, () => worker()));

  if (passed.length < 5) {
    throw new Error(`only ${passed.length} resolvers passed; refusing to replace the verified list`);
  }
  passed.sort((a, b) => a.score - b.score || a.ip.localeCompare(b.ip));
  const selected = passed.slice(0, MAX_VERIFIED);
  const irSelected = passed.filter((row) => row.country === "IR").slice(0, 80);
  for (const row of irSelected) {
    if (!selected.some((existing) => existing.ip === row.ip)) selected.push(row);
  }
  selected.sort((a, b) => a.score - b.score || a.ip.localeCompare(b.ip));

  const output = {
    schema: "duru.resolvers.v1",
    generated_at: new Date().toISOString(),
    next_refresh_minutes: 120,
    candidate_count: all.length,
    verified_count: passed.length,
    sources: Object.values(SOURCES),
    verified: selected,
  };
  mkdirSync(dirname(OUT), { recursive: true });
  writeFileSync(OUT, `${JSON.stringify(output, null, 2)}\n`);
  console.error(
    `verified ${passed.length}/${all.length} resolvers; published ${selected.length} to ${OUT} in ${((Date.now() - started) / 1000).toFixed(1)}s`,
  );
}

main().catch((error) => {
  console.error(error.stack || error.message);
  process.exitCode = 1;
});
