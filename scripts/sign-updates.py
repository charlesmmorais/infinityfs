#!/usr/bin/env python3
"""Assina os manifestos da GUI. Execute no job protegido após a compilação."""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

TARGETS = ("windows-x64.exe", "linux-x64.AppImage", "macos-universal.zip")


def openssl(*args):
    return subprocess.run(["openssl", *args], check=True, stdout=subprocess.PIPE).stdout


def sign(folder, tag):
    if not re.fullmatch(r"v(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}", tag):
        raise ValueError("tag estável inválida")
    with tempfile.TemporaryDirectory() as tmp:
        key = Path(tmp) / "signing.pem"
        key.write_text(os.environ.pop("INFINITYFS_UPDATE_PRIVATE_KEY"))
        der = openssl("pkey", "-in", key, "-pubout", "-outform", "DER")
        if der != bytes.fromhex("302a300506032b6570032100" + os.environ["INFINITYFS_UPDATE_PUBLIC_KEY"]) or len(der) != 44:
            raise ValueError("a chave Ed25519 não corresponde à chave pública da compilação")
        message = Path(tmp) / "manifest"
        for target in TARGETS:
            path = folder / ("update-" + target)
            size = path.stat().st_size
            if not 0 < size <= 256 * 1024 * 1024:
                raise ValueError("tamanho inválido")
            with path.open("rb") as stream:
                digest = hashlib.file_digest(stream, "sha256").hexdigest()
            payload = json.dumps(dict(product="io.github.charlesmmorais.infinityfs/gui/1",
                                      version=tag[1:], target=target, bytes=size, sha256=digest),
                                 separators=(",", ":"), sort_keys=True)
            message.write_bytes(payload.encode())
            signature = openssl("pkeyutl", "-sign", "-rawin", "-inkey", key, "-in", message)
            Path(str(path) + ".json").write_text(json.dumps(dict(payload=payload, signature=signature.hex())))


if __name__ == "__main__":
    sign(Path(sys.argv[1]), sys.argv[2])
