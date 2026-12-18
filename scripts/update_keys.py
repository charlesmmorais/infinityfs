#!/usr/bin/env python3
"""Comandos locais de custódia. O comando authorize deve rodar offline."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

ROLE = "io.github.charlesmmorais.infinityfs/delegation/ml-dsa-65/1"
PRODUCT = "io.github.charlesmmorais.infinityfs/gui/ml-dsa-65/2"
SPKI = bytes.fromhex("308207b2300b0609608648016503040312038207a100")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def openssl(*args):
    return subprocess.run(["openssl", *args], check=True, stdout=subprocess.PIPE).stdout


def version(v):
    require(re.fullmatch(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}", v), "versão estável inválida")
    parts = tuple(map(int, v.split(".")))
    require(max(parts) < 2**64, "versão inválida")
    return parts


def public(key):
    der = openssl("pkey", "-in", key, "-pubout", "-outform", "DER")
    require(der.startswith(SPKI) and len(der) == len(SPKI)+1952, "esperado ML-DSA-65")
    return der[len(SPKI):].hex()


def read_public(path):
    value = path.read_text().strip()
    require(re.fullmatch("[0-9a-f]{3904}", value), "chave pública inválida")
    return value


def envelope(key, body):
    payload = json.dumps(body, separators=(",", ":"), sort_keys=True)
    with tempfile.TemporaryDirectory() as tmp:
        msg = Path(tmp) / "payload"
        msg.write_text(payload)
        signature = openssl("pkeyutl", "-sign", "-rawin", "-inkey", key, "-in", msg)
    require(len(signature) == 3309, "assinatura ML-DSA-65 inválida")
    return json.dumps(dict(payload=payload, signature=signature.hex()), separators=(",", ":"))


def verify(raw, pk):
    require(len(raw) <= 16384, "metadados excedem o limite")
    obj = json.loads(raw)
    require(set(obj) == {"signature", "payload"}, "envelope incompatível")
    with tempfile.TemporaryDirectory() as tmp:
        msg, sig, pub = (Path(tmp) / n for n in ("payload", "sig", "key.der"))
        msg.write_bytes(obj["payload"].encode())
        sig.write_bytes(bytes.fromhex(obj["signature"]))
        pub.write_bytes(SPKI + bytes.fromhex(pk))
        openssl("pkeyutl", "-verify", "-rawin", "-pubin", "-keyform", "DER",
                "-inkey", pub, "-sigfile", sig, "-in", msg)
    return json.loads(obj["payload"])


def policy(folder, fresh=True):
    root = read_public(folder / "root.hex")
    p = verify((folder / "delegation.json").read_bytes(), root)
    require(p["role"] == ROLE and p["operator"] != root, "função ou chave inválida")
    require(re.fullmatch("[0-9a-f]{3904}", p["operator"]), "chave inválida")
    require(1 <= p["retire_before"] <= p["epoch"] < 2**64, "geração inválida")
    require(version(p["first"]) <= version(p["last"]), "intervalo inválido")
    require(not fresh or time.time() < p["expires"], "autorização expirada")
    return p


def authorize(root_key, operator_hex, dest, first, last, days, previous=None, revoke=False):
    root = public(root_key)
    operator = read_public(operator_hex)
    require(operator != root, "não reutilize a raiz")
    require(version(first) <= version(last) and 1 <= days <= 365, "validade inválida")
    epoch = floor = 1
    if previous:
        require(root == read_public(previous / "root.hex"), "a raiz não corresponde")
        old = policy(previous, fresh=False)
        require(old["operator"] != operator, "gere uma nova chave operacional")
        epoch = old["epoch"] + 1
        floor = epoch if revoke else old["retire_before"]
    else:
        require(not revoke, "informe a autorização anterior")
    record = dict(role=ROLE, operator=operator, epoch=epoch, retire_before=floor,
                  first=first, last=last, expires=int(time.time())+days*86400)
    signed = envelope(root_key, record)
    require(verify(signed, root) == record, "assinatura inválida")
    dest.mkdir(mode=0o700)
    (dest / "root.hex").write_text(root + "\n")
    (dest / "delegation.json").write_text(signed + "\n")
    print(f"Autorização {epoch}, gerações aceitas a partir de {floor}")


def generate(folder, root):
    for parent in (folder.resolve(), *folder.resolve().parents):
        require(not (parent / ".git").exists(), "guarde a chave fora do Git")
    folder.mkdir(mode=0o700)
    path = folder / ("root.pem" if root else "operator.pem")
    args = ["-aes-256-cbc"] if root else []
    openssl("genpkey", "-algorithm", "ML-DSA-65", *args, "-out", path)
    path.with_suffix(".hex").write_text(public(path)+"\n")


def main():
    os.umask(0o077)
    parser = argparse.ArgumentParser()
    cmds = parser.add_subparsers(dest="command", required=True)
    for name in ("root", "operator", "inspect"):
        cmds.add_parser(name).add_argument("path", type=Path)
    auth = cmds.add_parser("authorize")
    for name in ("root_key", "operator_hex", "dest"):
        auth.add_argument(name, type=Path)
    auth.add_argument("--first", required=True)
    auth.add_argument("--last", required=True)
    auth.add_argument("--days", type=int, default=90)
    auth.add_argument("--previous", type=Path)
    auth.add_argument("--revoke", action="store_true")
    check = cmds.add_parser("check")
    check.add_argument("folder", type=Path)
    check.add_argument("key", type=Path)
    args = vars(parser.parse_args())
    command = args.pop("command")
    if command == "authorize":
        authorize(**args)
    elif command == "check":
        require(policy(args["folder"])["operator"] == public(args["key"]), "chave não autorizada")
    elif command == "inspect":
        print(hashlib.sha256(bytes.fromhex(read_public(args["path"]))).hexdigest())
    else:
        generate(args["path"], command == "root")


if __name__ == "__main__":
    main()
