import test from "node:test";
import assert from "node:assert/strict";
import { validResolver, resolvers, dnsName, nextGraph, rotationMs } from "../src/privacy.ts";
import { appGroups } from "../src/apps.ts";

test("DNS choice survives reload and custom address validation requires a literal unicast IP", () => {
  for (const {name, ip} of resolvers) {
    if (ip) assert.ok(validResolver(ip));
    assert.equal(dnsName({tun_dns: ip ? "over-tcp" : "virtual", tun_dns_addr: ip}), name);
  }
  assert.equal(dnsName({tun_dns: "over-tcp", tun_dns_addr: "8.8.4.4"}), "Custom");
  assert.equal(dnsName({tun_dns: "virtual", tun_dns_addr: "9.9.9.9"}), "Auto");
  for (const ip of ["", "8.8.8.8:53", "1.1.1.01", "localhost", "127.1.2.3", "0.0.0.0", "224.1.0.3", "169.254.1.1", "255.255.255.255", "8.8.8.256"])
    assert.equal(validResolver(ip), false, ip);
});

test("rotation skips empty tests and unsupported metrics and never navigates away from Bypass", () => {
  assert.equal(rotationMs, 20000);
  assert.equal(nextGraph("Usage", true, true, true), "Latency");
  assert.equal(nextGraph("Latency", true, true, true), "Loss");
  assert.equal(nextGraph("Latency", true, true, false), "Packets");
  assert.equal(nextGraph("Loss", true, false, false), "Usage");
  assert.equal(nextGraph("Packets", true, true, true), "Usage");
  assert.equal(nextGraph("Packets", false, false, false), "Latency");
  assert.equal(nextGraph("Bypass", true, true, true), "Bypass");
});

test("local suggestions never select an app or expose filtered and unavailable packages", () => {
  const apps = ["a","b","c","d","e","f","g"].map(id => ({package:id}));
  const chosen = new Set(["b"]);
  const groups = appGroups(apps, chosen, ["x","g","b","a","g","d","c","e","f"]);
  assert.deepEqual(groups.chosen, [apps[1]]);
  assert.deepEqual(groups.suggested.map(a => a.package), ["g","a","d","c","e"]);
  assert.deepEqual(groups.others,[apps[5]]);
  assert.deepEqual([...chosen], ["b"]);
  assert.deepEqual(appGroups(apps, chosen, []).suggested, []);
});
