#!/usr/bin/env bash
# Teste de fumaça da montagem FUSE no Linux (usado pela CI).
# Uso: scripts/fuse-smoke.sh [caminho/do/infinityfs]
set -euo pipefail

BIN=$(realpath "${1:-target/debug/infinityfs}")
WORK=$(mktemp -d)
MNT="$WORK/mnt"
export INFINITYFS_REPO="$WORK/repo"
export INFINITYFS_PASSPHRASE="senha de teste da CI, longa o bastante"
mkdir -p "$MNT"

PID=""
cleanup() {
    [[ -n "$PID" ]] && kill -TERM "$PID" 2>/dev/null || true
    fusermount3 -u "$MNT" 2>/dev/null || fusermount -u "$MNT" 2>/dev/null || true
    rm -rf "$WORK"
}
trap cleanup EXIT

mount_fs() {
    "$BIN" mount "$MNT" --disk-cache-mib 64 "$@" &
    PID=$!
    for _ in $(seq 100); do
        mountpoint -q "$MNT" && return 0
        sleep 0.1
    done
    echo "a montagem não apareceu"; exit 1
}

unmount_fs() {
    kill -TERM "$PID"
    wait "$PID"
    PID=""
    fails mountpoint -q "$MNT"
}

step() { echo; echo "==> $*"; }
# `! cmd` não dispara o `set -e`; use isto para afirmar que algo falha.
fails() { if "$@"; then echo "deveria ter falhado: $*"; exit 1; fi; }

"$BIN" init --backend local --path "$WORK/blocks" --chunk-mib 1

step "montando e gravando"
mount_fs
head -c $((5 * 1024 * 1024 + 123)) /dev/urandom > "$WORK/big.bin"
cp "$WORK/big.bin" "$MNT/big.bin"
mkdir -p "$MNT/Docs/sub"
echo "primeira linha" > "$MNT/Docs/a.txt"
echo "segunda linha" >> "$MNT/Docs/a.txt"
printf 'xyz' > "$MNT/Docs/sub/b.txt"
mv "$MNT/Docs/sub/b.txt" "$MNT/Docs/b.txt"
echo "temporário" > "$MNT/apagar.txt"
rm "$MNT/apagar.txt"
rmdir "$MNT/Docs/sub"
cmp "$WORK/big.bin" "$MNT/big.bin"
test "$(cat "$MNT/Docs/a.txt")" = "$(printf 'primeira linha\nsegunda linha')"
ls -la "$MNT" "$MNT/Docs"
test "$(stat -c %s "$MNT/big.bin")" = "$(stat -c %s "$WORK/big.bin")"
unmount_fs

step "conferindo pelo índice"
"$BIN" ls
"$BIN" get /big.bin "$WORK/big.out"
cmp "$WORK/big.bin" "$WORK/big.out"
test "$("$BIN" get /Docs/b.txt "$WORK/b.out" >/dev/null && cat "$WORK/b.out")" = "xyz"
fails grep -q apagar <("$BIN" ls)
"$BIN" verify

step "remontando e lendo do backend (pré-busca + cache em disco)"
mount_fs
cmp "$WORK/big.bin" "$MNT/big.bin"
# Truncar e reescrever um arquivo remoto.
printf 'novo' > "$MNT/Docs/a.txt"
test "$(cat "$MNT/Docs/a.txt")" = "novo"
unmount_fs
"$BIN" cache | tee "$WORK/cache.txt"
fails grep -q "^Cache em disco: 0 bloco" "$WORK/cache.txt"

step "segunda leitura vem do cache em disco, mesmo sem o backend"
mv "$WORK/blocks" "$WORK/blocks.off"
mount_fs --no-backup
cmp "$WORK/big.bin" "$MNT/big.bin"
unmount_fs
rm -rf "$WORK/blocks"
mv "$WORK/blocks.off" "$WORK/blocks"
"$BIN" verify

echo; echo "OK: teste FUSE concluído."
