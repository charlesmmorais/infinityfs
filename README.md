# InfinityFS

Sistema de arquivos virtual, **criptografado** e **independente de provedor**, escrito em Rust.
O Telegram é um dos backends de armazenamento — não o único.

> **Status: v0.1 (Storage Engine).** Já funciona pela linha de comando: envio, download,
> deduplicação, criptografia, verificação de integridade e coleta de lixo.
> A unidade virtual no Windows (WinFsp) é a próxima etapa (v0.2).

## Por que não usar só um "HD ilimitado no Telegram"?

- **Seus dados são cifrados antes de sair do computador** (AES-256-GCM, chave derivada da sua senha com scrypt).
  Nem o provedor nem quem invadir a conta consegue ler o conteúdo, e os nomes dos blocos são HMACs,
  então também não dá para descobrir se você guarda um arquivo conhecido.
- **Integridade verificada**: cada bloco é autenticado e conferido por SHA-256; trocar ou corromper um bloco é detectado.
- **Provedor plugável**: o motor só conhece o trait `StorageBackend`. Se o Telegram mudar as regras, troca-se o backend.
- **Código aberto**: nada de executável de terceiros com acesso à sua conta.

## Como funciona

```
arquivo ──► blocos de N MiB ──► SHA-256 (deduplicação) ──► zstd ──► AES-256-GCM ──► backend
                                     │                                                (Telegram, disco local, …)
                                     └──► índice SQLite local (arquivos → blocos)
```

Formato de cada bloco no backend: `"IFS1" | flags | nonce(12) | ciphertext+tag`. O AAD do GCM é o
identificador remoto do bloco.

## Organização

| Crate | Conteúdo |
| --- | --- |
| `infinityfs-core` | Motor: codec (zstd + AES-GCM), chaves (scrypt), índice SQLite, deduplicação, verificação, GC |
| `infinityfs-backends` | `LocalBackend` (pasta/HD externo/NAS) e `TelegramBackend` (MTProto via [grammers]) |
| `infinityfs-cli` | Binário `infinityfs` |

## Compilando

```powershell
cargo build --release
```

O binário fica em `target\release\infinityfs.exe`. Para compilar sem o Telegram:
`cargo build --release --no-default-features -p infinityfs-cli`.

## Uso

### Backend local (para testar ou fazer backup em HD externo)

```powershell
infinityfs init --backend local --path D:\InfinityBlocks
infinityfs put C:\Users\eu\Documentos --dest /backup
infinityfs ls /backup
infinityfs get /backup/Documentos C:\Restaurado
infinityfs verify
infinityfs info
```

### Backend Telegram

1. Crie um `api_id` e `api_hash` em <https://my.telegram.org> → *API development tools*.
2. Inicialize e faça login (uma vez):

```powershell
$env:TG_API_ID = "123456"
$env:TG_API_HASH = "abcdef..."
infinityfs init --backend telegram --target me      # ou --target @meu_canal_privado
infinityfs login --phone +5561999999999
infinityfs put .\Projetos --dest /projetos
```

`--target me` usa as *Mensagens Salvas*; um canal privado mantém os blocos fora do seu chat pessoal.

### Comandos

| Comando | O que faz |
| --- | --- |
| `init` | Cria o repositório (backend, senha, tamanho de bloco, compressão) |
| `login` | Autentica no Telegram e salva a sessão |
| `put <origens…> --dest /pasta` | Envia arquivos/pastas (blocos repetidos não são reenviados) |
| `get <caminho> [destino]` | Baixa arquivo ou pasta, conferindo o hash |
| `ls [prefixo] [-l]` | Lista arquivos |
| `mv <origem> <destino>` | Renomeia/move (só metadados) |
| `rm <caminhos…>` | Remove do índice |
| `gc` | Apaga do backend os blocos que nenhum arquivo usa mais |
| `verify [prefixo]` | Baixa e confere todos os blocos |
| `info` | Estatísticas e economia por deduplicação/compressão |

Variáveis de ambiente: `INFINITYFS_REPO` (pasta do repositório, padrão `%APPDATA%\InfinityFS\default`),
`INFINITYFS_PASSPHRASE` (evita o prompt de senha — cuidado em máquinas compartilhadas),
`TG_API_ID`, `TG_API_HASH`.

## ⚠️ Cuidados

- **Sem a senha não há recuperação.** Não existe "esqueci minha senha".
- **O índice (`index.db`) é local na v0.1.** Se você perdê-lo, os blocos no backend ficam inacessíveis.
  Faça backup da pasta do repositório. (Backup cifrado do índice no próprio backend está planejado para a v0.3.)
- **`telegram.session` dá acesso total à sua conta do Telegram.** Proteja essa pasta.
- O índice local guarda nomes e tamanhos de arquivos **em texto claro**; só os blocos no backend são cifrados.
- O Telegram não oferece SLA nem garantia de durabilidade, e contas podem sofrer limites ou bloqueios.
  **Não use como cópia única de nada importante.**
- O uso deve respeitar os [Termos de Serviço](https://telegram.org/tos) e os termos da API do Telegram.

## Roadmap

| Versão | Entrega | Status |
| --- | --- | --- |
| v0.1 | Storage Engine — blocos, criptografia, deduplicação, SQLite, CLI, backends local e Telegram | ✅ |
| v0.2 | Unidade virtual no Windows (WinFsp) e FUSE no Linux | ⏳ |
| v0.3 | Backup cifrado do índice no backend e reconstrução a partir dele | |
| v0.4 | Cache LRU local, leitura parcial (streaming) | |
| v0.5 | Interface gráfica (Tauri + React) e monitor de transferências | |
| v1.0 | Múltiplos backends (S3, WebDAV), sincronização e versionamento | |

## Testes

```powershell
cargo test --workspace
```

## Licença

MIT.

[grammers]: https://codeberg.org/Lonami/grammers
