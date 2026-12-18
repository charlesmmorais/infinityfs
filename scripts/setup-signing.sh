#!/usr/bin/env bash
# Execute em máquina de confiança com gh autenticado, OpenSSL 3 e Python 3.
set -euo pipefail
set +x
umask 077
repo=charlesmmorais/infinityfs
key=${1:?Informe um caminho privado fora do repositório para guardar a nova chave}
[[ ! -e "$key" && ! -L "$key" ]] || { echo 'Escolha um arquivo novo.' >&2; exit 1; }
root=$(git rev-parse --show-toplevel)
python3 - "$root" "$key" <<'PY'
from pathlib import Path
import sys
if Path(sys.argv[1]).resolve() in Path(sys.argv[2]).resolve().parents:
    raise SystemExit("Guarde a chave fora do checkout")
PY
vars=$(gh variable list --repo "$repo" --json name --jq '.[].name')
secrets=$(gh secret list --repo "$repo" --env signing --json name --jq '.[].name')
if grep -qx INFINITYFS_UPDATE_PUBLIC_KEY <<< "$vars" || grep -qx INFINITYFS_UPDATE_PRIVATE_KEY <<< "$secrets"; then
  echo 'Configuração existente. Rotação automática recusada.' >&2
  exit 1
fi
set -C
openssl genpkey -algorithm Ed25519 > "$key"
public=$(openssl pkey -in "$key" -pubout -outform DER | python3 -c 'import sys;print(sys.stdin.buffer.read()[-32:].hex())')
gh secret set INFINITYFS_UPDATE_PRIVATE_KEY --repo "$repo" --env signing < "$key"
gh variable set INFINITYFS_UPDATE_PUBLIC_KEY --repo "$repo" --body "$public"
echo "Chave pública configurada: $public"
echo "Guarde uma cópia protegida da chave privada fora do repositório."
