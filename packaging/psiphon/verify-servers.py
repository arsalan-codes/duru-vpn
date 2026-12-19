"""Verify the bundled Psiphon authenticated data package before packaging."""
import base64
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import zlib

root = Path(__file__).resolve().parents[2]
key = json.loads((root / "src/engine/psiphon-default.json").read_text())["RemoteServerListSignaturePublicKey"]
bundle = json.loads(zlib.decompress(Path(__file__).with_name("servers.zlib").read_bytes()))
if base64.b64decode(bundle["signingPublicKeyDigest"], validate=True) != hashlib.sha256(key.encode()).digest():
    raise SystemExit("Unexpected signing key")
payload = bundle["data"].encode()
with tempfile.TemporaryDirectory() as work:
    pem = Path(work) / "key.pem"
    sig = Path(work) / "signature"
    pem.write_text("-----BEGIN PUBLIC KEY-----\n" + key + "\n-----END PUBLIC KEY-----\n")
    sig.write_bytes(base64.b64decode(bundle["signature"], validate=True))
    subprocess.run(["openssl", "dgst", "-sha256", "-verify", str(pem), "-signature", str(sig)],
                   input=payload, check=True)
entries = sum(bool(line.strip()) for line in payload.splitlines())
if entries < 50 or len(payload) > 2000000:
    raise SystemExit("Unexpected Psiphon list size")
print(f"Verified {entries} Psiphon entries")
