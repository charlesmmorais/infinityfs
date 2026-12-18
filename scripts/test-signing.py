#!/usr/bin/env python3
"""Teste isolado com chaves descartáveis. Não acessa o GitHub."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from update_keys import authorize, openssl, policy, public, require, verify

script = Path(__file__).resolve().with_name("sign-updates.py")
targets = ["windows-x64.exe", "linux-x64.AppImage", "macos-universal.zip"]


def run(key, tag="v1.5.0", valid=True):
    r = subprocess.run([sys.executable, script, dist, tag], cwd=folder,
                       env=dict(os.environ, INFINITYFS_MLDSA_OPERATOR_PEM=key.read_text()),
                       stderr=subprocess.PIPE)
    if valid:
        r.check_returncode()
    else:
        require(r.returncode != 0, "assinatura indevida")


with tempfile.TemporaryDirectory() as tmp:
    folder = Path(tmp)
    dist = folder / "dist"
    dist.mkdir()
    for target in targets:
        (dist / ("update-" + target)).write_bytes(b"fixture")
    root, a, b, c = (folder / f"{n}.pem" for n in ["root", "a", "b", "c"])
    for key in (root, a, b, c):
        openssl("genpkey", "-algorithm", "ML-DSA-65", "-out", key)
        key.with_suffix(".hex").write_text(public(key))
    current = folder / "updates"
    authorize(root, a.with_suffix(".hex"), current, "1.4.0", "1.9.9", 30)
    run(a)
    run(a, "v1.5.0-beta", False)
    run(a, "v2.0.0", False)
    run(b, valid=False)
    run(root, valid=False)
    for target in targets:
        data = verify((dist / ("update-" + target + ".json")).read_bytes(), public(a))
        require(data["epoch"] == 1 and data["target"] == target, "manifesto inválido")
    old = folder / "old"
    current.rename(old)
    authorize(root, b.with_suffix(".hex"), current, "1.5.0", "1.9.9", 30, old)
    run(a, valid=False)
    run(b)
    require(policy(current)["retire_before"] == 1, "rotação inválida")
    previous = folder / "previous"
    current.rename(previous)
    authorize(root, c.with_suffix(".hex"), current, "1.5.0", "1.9.9", 30, previous, True)
    run(b, valid=False)
    run(c)
    require(policy(current)["retire_before"] == 3, "revogação inválida")
    for filename in ["root.hex", "delegation.json"]:
        (dist / filename).write_bytes((current / filename).read_bytes())
    tampered = json.loads((current / "delegation.json").read_text())
    tampered["payload"] = tampered["payload"].replace("1.9.9", "9.9.9")
    (current / "delegation.json").write_text(json.dumps(tampered))
    run(c, valid=False)
    print("ML-DSA-65: três plataformas, rotação, revogação, chave e política inválidas verificadas")
    if "--rust" in sys.argv:
        subprocess.run(["cargo", "test", "--locked", "-p", "infinityfs-gui", "openssl_fixture"],
                       env=dict(os.environ, INFINITYFS_FIXTURE=str(dist)), check=True)
