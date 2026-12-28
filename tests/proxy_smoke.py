"""Start real packaged SOCKS cores twice and verify a local TCP echo through each."""
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import time

HOST = "127.0.0.1"


def receive(sock, size):
    data = b""
    while len(data) < size:
        chunk = sock.recv(size - len(data))
        if not chunk:
            raise ConnectionError("unexpected EOF")
        data += chunk
    return data


def run(binary, port, listener):
    xray = binary.stem == "xray"
    config = {
        "inbounds": [{"listen": HOST, "port": port, "protocol": "socks"}] if xray
        else [{"listen": HOST, "listen_port": port, "type": "socks"}],
        "outbounds": [{"protocol": "freedom"} if xray else {"type": "direct"}],
    }
    args = ["-config", "stdin:"] if xray else ["-c", "stdin"]
    start = time.monotonic()
    proc = subprocess.Popen([binary, "run", *args], stdin=subprocess.PIPE)
    try:
        proc.stdin.write(json.dumps(config).encode())
        proc.stdin.close()
        while True:
            try:
                client = socket.create_connection((HOST, port), timeout=2)
                break
            except OSError:
                if proc.poll() is not None or time.monotonic() - start > 10:
                    raise
                time.sleep(0.02)
        with client:
            client.sendall(bytes.fromhex("050100"))
            assert receive(client, 2) == bytes.fromhex("0500")
            client.sendall(bytes.fromhex("050100017f000001") + listener.getsockname()[1].to_bytes(2, "big"))
            reply = receive(client, 4)
            assert reply[:3] == bytes.fromhex("050000")
            receive(client, {1: 4, 4: 16}[reply[3]] + 2)
            payload = os.urandom(32768)
            client.sendall(payload)
            with listener.accept()[0] as peer:
                peer.settimeout(3)
                peer.sendall(receive(peer, len(payload)))
            assert receive(client, len(payload)) == payload
            print(binary.name, "32 KiB round trip including startup (ms)", round(1000 * (time.monotonic() - start)))
    finally:
        proc.kill()
        proc.wait(timeout=5)


with socket.socket() as listener:
    listener.bind((HOST, 0))
    listener.listen()
    listener.settimeout(3)
    with socket.socket() as reserve:
        reserve.bind((HOST, 0))
        port = reserve.getsockname()[1]
    for name in ("xray", "sing-box") * 2:
        run(Path(sys.argv[1]).resolve() / (name + (".exe" if os.name == "nt" else "")), port, listener)
