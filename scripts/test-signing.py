#!/usr/bin/env python3
"""Cria artefatos descartáveis e confere as assinaturas, sem segredos da conta."""
from pathlib import Path
import json
import os
import subprocess
import sys
import tempfile

def run(*args, **kwargs):
    return subprocess.run(args, stdout=subprocess.PIPE, check=True, **kwargs).stdout

with tempfile.TemporaryDirectory() as folder:
    root = Path(folder)
    key = root / "test.pem"
    run("openssl", "genpkey", "-algorithm", "Ed25519", "-out", key)
    pub = run("openssl", "pkey", "-in", key, "-pubout", "-outform", "DER")[-32:].hex()
    pem = root / "pub.pem"
    run("openssl", "pkey", "-in", key, "-pubout", "-out", pem)
    for target in ["windows-x64.exe", "linux-x64.AppImage", "macos-universal.zip"]:
        (root / ("update-" + target)).write_bytes(b"fixture")
    env = dict(os.environ, INFINITYFS_UPDATE_PUBLIC_KEY=pub, INFINITYFS_UPDATE_PRIVATE_KEY=key.read_text())
    script = Path(__file__).with_name("sign-updates.py")
    run(sys.executable, script, folder, "v1.5.0", env=env)
    for manifest in root.glob("*.json"):
        obj = json.loads(manifest.read_text())
        payload = root / "payload"
        payload.write_text(obj["payload"])
        sig = root / "sig"
        sig.write_bytes(bytes.fromhex(obj["signature"]))
        run("openssl", "pkeyutl", "-verify", "-rawin", "-pubin", "-inkey", pem, "-sigfile", sig, "-in", payload)
    assert len(list(root.glob("*.json"))) == 3
    for version, public in [("v1.5.0-beta", pub), ("v1.5.0", "00"*32)]:
        r = subprocess.run([sys.executable, script, folder, version],
                           env=dict(env, INFINITYFS_UPDATE_PUBLIC_KEY=public), stderr=subprocess.PIPE)
        assert r.returncode != 0
    print("OpenSSL: 3 assinaturas verificadas, 2 entradas inválidas recusadas")
    if "--rust" in sys.argv:
        subprocess.run(["cargo", "test", "-p", "infinityfs-gui", "openssl_fixture"],
                       env=dict(os.environ, INFINITYFS_FIXTURE=folder, INFINITYFS_FIXTURE_PUBLIC=pub), check=True)
