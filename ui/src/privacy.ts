import type { Settings } from "./types";

export const resolvers = [
  { name: "Auto", ip: "", detail: "Virtual DNS · Resolve names through the current route" },
  { name: "Quad9", ip: "9.9.9.9", detail: "Blocks known malicious domains" },
  { name: "Cloudflare", ip: "1.1.1.1", detail: "Standard unfiltered DNS" },
  { name: "OpenDNS", ip: "208.67.222.222", detail: "OpenDNS Home" },
  { name: "AdGuard", ip: "94.140.14.14", detail: "Filters ads and trackers" },
];

export function dnsName(settings: Pick<Settings, "tun_dns" | "tun_dns_addr">) {
  if (settings.tun_dns === "direct") return "Direct";
  if (settings.tun_dns !== "over-tcp") return "Auto";
  return resolvers.find(item => item.ip === settings.tun_dns_addr)?.name ?? "Custom";
}

// A literal address avoids resolving the resolver itself on the physical link.
export function validResolver(ip: string) {
  const octets = ip.split(".");
  return octets.length === 4 &&
    octets.every(n => /^(0|[1-9]\d{0,2})$/.test(n) && Number(n) <= 255) &&
    Number(octets[0]) > 0 && Number(octets[0]) < 224 && octets[0] !== "127" &&
    !ip.startsWith("169.254.");
}

export function readPreference(key: string) {
  try { return localStorage.getItem("duru-vpn." + key) === "1"; }
  catch { return false; }
}

export function savePreference(key: string, value: boolean) {
  try { localStorage.setItem("duru-vpn." + key, value ? "1" : "0"); }
  catch { /* The preference still applies for this session. */ }
}

export const rotationMs = 20_000;

export function nextGraph(current: string, counters: boolean, packets: boolean, loss: boolean) {
  if (current === "Bypass") return current;
  const tabs = ["Usage", "Latency", "Loss", "Packets"];
  const active = [counters, true, loss, counters && packets];
  for (let i = 1; i <= tabs.length; i++) {
    const index = (tabs.indexOf(current) + i) % tabs.length;
    if (active[index]) return tabs[index];
  }
  return current;
}
