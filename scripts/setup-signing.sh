#!/usr/bin/env bash
# Somente a chave operacional, nunca a raiz.
set -euo pipefail
set +x
umask 077
key=${1:?Informe o caminho privado de operator.pem}
repo=charlesmmorais/infinityfs
python3 scripts/update_keys.py check updates "$key"
secrets=$(gh secret list --repo "$repo" --env signing --json name --jq '.[].name')
if grep -qx INFINITYFS_MLDSA_OPERATOR_PEM <<< "$secrets" && [[ "${2:-}" != '--rotate' ]]; then
  echo 'Já existe uma chave. Para substituí-la use --rotate após validar a nova autorização.' >&2
  exit 1
fi
gh secret set INFINITYFS_MLDSA_OPERATOR_PEM --repo "$repo" --env signing < "$key"
