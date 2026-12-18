#!/usr/bin/env python3
"""A CI recebe apenas a chave operacional autorizada."""
import hashlib
import os
from pathlib import Path
import sys
import tempfile
from update_keys import PRODUCT, envelope, policy, public, require, verify, version

TARGETS = ("windows-x64.exe", "linux-x64.AppImage", "macos-universal.zip")


def sign(folder, tag, trust):
    secret = os.environ.pop("INFINITYFS_MLDSA_OPERATOR_PEM")
    require(tag.startswith("v"), "tag inválida")
    v = version(tag[1:])
    p = policy(trust)
    require(version(p["first"]) <= v <= version(p["last"]), "versão não autorizada")
    with tempfile.TemporaryDirectory() as tmp:
        key = Path(tmp) / "operator.pem"
        key.write_text(secret)
        require(public(key) == p["operator"], "chave operacional incorreta")
        for target in TARGETS:
            path = folder / ("update-" + target)
            size = path.stat().st_size
            require(0 < size <= 256 * 1024 * 1024, "tamanho inválido")
            with path.open("rb") as stream:
                digest = hashlib.file_digest(stream, "sha256").hexdigest()
            payload = dict(product=PRODUCT, epoch=p["epoch"], version=tag[1:], target=target,
                           bytes=size, sha256=digest)
            signed = envelope(key, payload)
            require(verify(signed, p["operator"]) == payload, "assinatura inválida")
            Path(str(path) + ".json").write_text(signed)


if __name__ == "__main__":
    os.umask(0o077)
    sign(Path(sys.argv[1]), sys.argv[2], Path("updates"))
