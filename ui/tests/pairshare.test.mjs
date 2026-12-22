import { test } from "node:test";
import assert from "node:assert/strict";
import {
  createPairCode,
  formatPairCode,
  proxyLink,
  sameSettingsExceptShare,
  validPairCode,
  validSharePort,
} from "../src/pairshare.ts";

test("pairing codes are 4x4 groups from the unambiguous alphabet", () => {
  const fixed = createPairCode(() => new Uint8Array(16).fill(255));
  assert.equal(fixed, "9999-9999-9999-9999");
  assert.equal(validPairCode(fixed), true);
  assert.equal(formatPairCode(" abcd efgh jklm npqr "), "ABCD-EFGH-JKLM-NPQR");
  assert.equal(formatPairCode("ABCD-EFGH-JKLM-NPQR"), "ABCD-EFGH-JKLM-NPQR");
  assert.equal(validPairCode("short"), false);
  assert.equal(validPairCode("ABCD-EFGH-JKLM-NPQR"), true);
  // Generated codes are always accepted and never contain ambiguous I/O.
  for (let index = 0; index < 100; index += 1) {
    const code = createPairCode();
    assert.equal(validPairCode(code), true, code);
    assert.equal(/^[A-HJ-NP-Z2-9]{4}(-[A-HJ-NP-Z2-9]{4}){3}$/.test(code), true, code);
  }
});

test("share ports accept only unprivileged TCP ports", () => {
  assert.equal(validSharePort(1024), true);
  assert.equal(validSharePort(19051), true);
  assert.equal(validSharePort(65535), true);
  assert.equal(validSharePort(1023), false);
  assert.equal(validSharePort(65536), false);
  assert.equal(validSharePort(19051.5), false);
});

test("proxy links encode credentials and bracket IPv6 hosts", () => {
  assert.equal(
    proxyLink("http", "192.168.1.101", 19051, "duru", "ABCD-EFGH"),
    "http://duru:ABCD-EFGH@192.168.1.101:19051",
  );
  assert.equal(
    proxyLink("socks5", "fd00::1", 19051, "duru", "a:b"),
    "socks5h://duru:a%3Ab@[fd00::1]:19051",
  );
});

test("share-only edits can be detected without restarting the tunnel", () => {
  const previous = {
    backend: "chain",
    share_enabled: false,
    share_port: 19051,
    share_password: "",
  };
  assert.equal(
    sameSettingsExceptShare(previous, {
      ...previous,
      share_enabled: true,
      share_password: "ABCD-EFGH-JKLM-NPQR",
    }),
    true,
  );
  assert.equal(
    sameSettingsExceptShare(previous, { ...previous, backend: "aether" }),
    false,
  );
});
