# InfinityFS

Sistema de arquivos virtual, **criptografado** e **independente de provedor**, escrito em Rust.
Os blocos podem ficar numa pasta/HD externo, no **Telegram**, em qualquer **S3** (AWS, Backblaze B2,
Cloudflare R2, Wasabi, MinIO…) ou num servidor **WebDAV** (Nextcloud, ownCloud, NAS…), e mudar de
um para outro quando quiser.

> **Status: v1.1.** **Quatro backends** (local, Telegram, S3, WebDAV) com migração entre eles,
> **versionamento** (versões anteriores e lixeira), **sincronização de pastas** nos dois sentidos,
> **interface gráfica** (Tauri + React) com navegador de arquivos e monitor de transferências,
> linha de comando completa para **Windows, Linux e macOS**, montagem como unidade do Windows via
> [WinFsp](https://winfsp.dev) ou como pasta no **Linux via FUSE** (e no **macOS via macFUSE**),
> **pacotes prontos** para os três sistemas nas releases, **backup cifrado do índice no backend** (com o backend e a
> senha você reconstrói tudo) e **cache em disco + pré-busca**. Novo na 1.1: **login no Telegram
> por QR Code**, **canal privado criado automaticamente**, ícone na **bandeja** e **início com o
> sistema** já montando a unidade.

## Por que não usar só um "HD ilimitado no Telegram"?

- **Seus dados são cifrados antes de sair do computador** (AES-256-GCM, chave derivada da sua senha com scrypt).
  Nem o provedor nem quem invadir a conta consegue ler o conteúdo, e os nomes dos blocos são HMACs,
  então também não dá para descobrir se você guarda um arquivo conhecido.
- **Integridade verificada**: cada bloco é autenticado e conferido por SHA-256; trocar ou corromper um bloco é detectado.
- **Provedor plugável**: o motor só conhece o trait `StorageBackend`. Se o Telegram mudar as regras, troca-se o backend:
  `migrate` copia tudo para um bucket S3, uma pasta WebDAV ou um HD, sem decifrar nada.
- **Nada se perde por engano**: arquivos substituídos ou apagados viram versões anteriores, recuperáveis.
- **Código aberto**: nada de executável de terceiros com acesso à sua conta.

## Como funciona

```
arquivo ──► blocos de N MiB ──► SHA-256 (deduplicação) ──► zstd ──► AES-256-GCM ──► backend
                                     │                                                (disco, Telegram, S3, WebDAV)
                                     └──► índice SQLite local (pastas, arquivos → blocos)
```

Formato de cada bloco no backend: `"IFS1" | flags | nonce(12) | ciphertext+tag`. O AAD do GCM é o
identificador remoto do bloco.

### Como a unidade virtual grava arquivos

Blocos no backend são imutáveis e o envio é lento, então a unidade usa *write-back*:

1. Na primeira escrita, o arquivo é copiado para um **arquivo de preparo local** (`<repo>\staging`).
   Leituras e escritas passam a usar essa cópia, com velocidade de disco local.
2. Ao **fechar** o arquivo, a cópia vira um *snapshot* e entra na **fila de envio** (registrada no
   SQLite). Ele já aparece no Explorer com o tamanho certo.
3. Uma tarefa em segundo plano cifra e envia os blocos; só depois o snapshot é apagado.
   Se o programa cair, a fila é **retomada** na próxima montagem.

### Leitura: cache em dois níveis e pré-busca

Leituras de arquivos remotos baixam só os blocos necessários:

```
leitura ──► cache em memória (blocos decifrados, 256 MiB)
              └─► cache em disco (<repo>/cache, blocos ainda cifrados, 4 GiB)
                    └─► backend
```

- O **cache em disco** guarda os blocos exatamente como vieram do backend (**cifrados**), então
  não deixa conteúdo em claro no disco. Sobrevive a reinícios e é limitado por LRU.
  Uma cópia local corrompida é descartada e baixada de novo.
- **Pré-busca**: quando um arquivo é lido em sequência (vídeo, cópia, `cat`), os próximos blocos
  (2, por padrão) começam a ser baixados em paralelo enquanto o atual é consumido. Leituras
  aleatórias (pular no vídeo) não disparam downloads extras.
- Leituras simultâneas do mesmo bloco esperam **um único** download.

### Backup do índice e recuperação de desastre

Sem o índice, os blocos no backend são só ruído cifrado. Por isso o índice também vai para o backend:

- Depois de cada comando que altera o índice (e a cada 5 minutos com a unidade montada), um
  **snapshot cifrado** do SQLite é enviado, dividido em partes como qualquer arquivo. Se nada mudou,
  nada é enviado.
- Um único objeto nomeado, o **manifesto** (`ifsmanifest`), aponta para os **3 snapshots mais
  recentes**. Ele começa com um cabeçalho em texto claro contendo só o necessário para derivar a
  chave (sal do scrypt, verificador da senha, parâmetros); a lista de snapshots é cifrada.
- `infinityfs restore` acha o manifesto, confere a senha, baixa o snapshot mais recente íntegro
  (ou o anterior, se ele estiver corrompido) e recria o `index.db`.

O backend nunca vê nomes de arquivos: o snapshot é cifrado como qualquer outro dado.

## Organização

| Crate | Conteúdo |
| --- | --- |
| `infinityfs-core` | Motor: codec (zstd + AES-GCM), chaves (scrypt), índice SQLite com pastas, deduplicação, cache, verificação, GC, lock do repositório |
| `infinityfs-backends` | `LocalBackend` (pasta/HD externo/NAS), `TelegramBackend` (MTProto via [grammers]), `S3Backend` (assinatura SigV4 própria) e `WebDavBackend` (HTTP via reqwest + rustls) |
| `infinityfs-vfs` | Sistema de arquivos virtual: camada portátil (`Vfs`, testável sem WinFsp/FUSE) + adaptadores WinFsp (Windows) e FUSE (Linux; macOS com macFUSE) |
| `infinityfs-app` | Lógica de aplicação compartilhada pela CLI e pela interface: criar/abrir repositórios, backend, cache, montagem, backup periódico, migração e sincronização |
| `infinityfs-cli` | Binário `infinityfs` |
| `infinityfs-macfuse` | Ponte para o `fuser` com a libfuse do macFUSE (só usada com a feature `macfuse` no macOS) |
| `infinityfs-gui` | Interface gráfica (binário `infinityfs-gui`): backend Tauri em `src-tauri/`, frontend React + TypeScript em `src/` |

## Instalando

As [releases](https://github.com/charlesmmorais/infinityfs/releases) trazem pacotes prontos:

| Sistema | Interface gráfica | Só a linha de comando |
| --- | --- | --- |
| Windows (x64) | `InfinityFS_<versão>_windows_x64-setup.exe` | `infinityfs-cli_<versão>_windows_x64.zip` |
| Linux (x86_64) | `infinityfs_<versão>_amd64.deb` ou `InfinityFS_<versão>_x86_64.AppImage` | `infinityfs-cli_<versão>_linux_x86_64.tar.gz` |
| macOS (Intel e Apple Silicon) | `InfinityFS_<versão>_macos_universal.dmg` | `infinityfs-cli_<versão>_macos_universal.tar.gz` |

Para montar como unidade/pasta, instale também o [WinFsp](https://winfsp.dev/rel/) (Windows), o
pacote `fuse3` (Linux) ou o [macFUSE](https://macfuse.github.io) (macOS). Sem eles todo o resto
funciona; só a montagem fica indisponível. No macOS, veja também
[como abrir o app não assinado](#instalando-no-macos-app-não-assinado).

## Compilando

**Windows**. Requisitos: Rust 1.89+, Visual Studio Build Tools (C++) e **libclang**, usada para
gerar as ligações com o WinFsp. O Build Tools já traz a libclang; basta apontar para ela:

```powershell
$env:LIBCLANG_PATH = "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\Llvm\x64\bin"
cargo build --release      # CLI e bibliotecas (a interface gráfica é compilada à parte, abaixo)
```

O binário fica em `target\release\infinityfs.exe`. Ele abre normalmente sem o WinFsp instalado
(a DLL é carregada sob demanda); só o comando `mount` exige o WinFsp.

**Linux**. Requisitos: Rust 1.89+, um compilador C (`build-essential`) e, para montar, o pacote
`fuse3` (fornece o `fusermount3`; não é preciso a `libfuse-dev`):

```bash
sudo apt install build-essential fuse3
cargo build --release      # binário em target/release/infinityfs
```

**macOS** (11 Big Sur ou mais novo, Intel ou Apple Silicon). Requisitos: Rust 1.89+ e as
ferramentas de linha de comando do Xcode (`xcode-select --install`):

```bash
cargo build --release                       # sem montagem; não precisa do macFUSE
cargo build --release --features macfuse    # com montagem; exige o macFUSE para compilar
```

Sem a feature `macfuse` tudo funciona menos a montagem: CLI, interface gráfica, os quatro
backends, sincronização, versões e lixeira. Veja [Pasta montada no macOS](#pasta-montada-no-macos-macfuse).

Para compilar sem a unidade virtual (dispensa a libclang), sem o Telegram ou sem S3/WebDAV, escolha
as *features* (`telegram`, `http`, `mount`):
`cargo build --release -p infinityfs-cli --no-default-features --features telegram,http`.

### Interface gráfica

Requer também o [Node.js](https://nodejs.org) 20+ e, no Linux, as bibliotecas do WebView
(`sudo apt install libwebkit2gtk-4.1-dev libxdo-dev libssl-dev librsvg2-dev`). No Windows o
WebView2 já vem com o sistema, e no macOS o WebKit também.

```powershell
cd crates\infinityfs-gui
npm install
npm run tauri build        # instalador em target\release\bundle\ (NSIS no Windows; .deb/AppImage no Linux)
npm run tauri build -- --bundles dmg   # no macOS: .app e .dmg
npm run tauri dev          # desenvolvimento, com recarga automática do frontend
```

## Uso

### Interface gráfica

Abra o **InfinityFS** (`infinityfs-gui`). A tela inicial lista os repositórios da pasta padrão
(`%APPDATA%\InfinityFS\…`, `~/.local/share/InfinityFS/…` ou, no macOS,
`~/Library/Application Support/InfinityFS/…`) e os que você adicionar com
**Adicionar existente**. Por ela você:

- **cria repositórios** (pasta local/HD externo, Telegram, S3 ou WebDAV, com ou sem criptografia) e faz o
  **login no Telegram** (por **QR Code** ou telefone e código, com a senha de duas etapas) sem
  usar o terminal. No Telegram, o padrão é guardar os blocos num **canal privado novo** ("InfinityFS"
  ou o nome que você escolher), criado sozinho na sua conta;
- **abre** um repositório com a senha e navega pelos arquivos: enviar arquivos e pastas (botões ou
  **arrastando do Explorer**), baixar, criar pasta, renomear e apagar;
- mostra as **versões** de um arquivo (duplo clique) para baixar ou restaurar uma delas, e recupera
  arquivos apagados na **lixeira**;
- **sincroniza uma pasta** do computador com uma pasta do repositório (pode simular antes);
- **monta** o repositório como unidade (escolhendo a letra) ou como pasta, com um clique;
- acompanha o **monitor de transferências**: velocidade de envio/recebimento em tempo real
  (gráfico dos últimos 90 s), envios e downloads em andamento com progresso e tempo restante, fila
  de envio, deduplicação, acertos de cache e o registro de eventos;
- fica na **bandeja do sistema**: fechar a janela não desmonta a unidade. Em **Manutenção ›
  Inicialização e bandeja** dá para **iniciar com o sistema** e abrir e montar um repositório sozinho
  (a senha fica no Gerenciador de Credenciais do Windows / Keychain do macOS, nunca em arquivo; no
  Linux, no keyring do kernel, até reiniciar);
- em **Manutenção**: verifica a integridade, ajusta a retenção de versões, libera espaço (GC),
  esvazia o cache em disco e envia o backup do índice.

Ao sair (**Sair** no menu da bandeja, ou fechar a janela com a opção de bandeja desligada) com um
repositório aberto, a interface desmonta a unidade, espera os envios
pendentes (ou sai sem esperar: eles são retomados na próxima abertura) e envia o backup do
índice. Um repositório só pode estar aberto em um programa por vez (interface, `mount` ou um
comando que altere o índice).

### Linha de comando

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
infinityfs init --backend telegram --target new     # cria o canal privado "InfinityFS"
infinityfs login                                    # QR Code no terminal; ou --phone +5561999999999
infinityfs put .\Projetos --dest /projetos
```

`login` mostra um **QR Code**: no celular, abra o Telegram › Configurações › Dispositivos ›
Conectar dispositivo e aponte a câmera (o código se renova sozinho). Sem câmera, use
`login --phone +55…` para entrar pelo código enviado ao app. A verificação em duas etapas é pedida
nos dois casos.

`--target new` cria na sua conta um **canal privado** chamado "InfinityFS" (só você como membro,
sem link público), no primeiro uso depois do login; `--target "new:Fotos da família"` escolhe outro
nome. O id do canal criado fica gravado no repositório, então ele é criado uma vez só. Outros destinos:
`--target me` (*Mensagens Salvas*), `--target @canal` ou o id de um canal/grupo que já existe:

```powershell
infinityfs telegram-chats                          # lista seus canais e grupos, com o id de cada um
infinityfs migrate --backend telegram --target=-1001234567890
infinityfs migrate --backend telegram --target new # move para um canal privado novo
```

Canais públicos (`@nome`) também funcionam, mas qualquer pessoa que achar o nome vê e baixa os
blocos (cifrados). Num repositório novo, crie com `--target me`, faça o login e use `migrate` para
o canal (instantâneo com o repositório vazio).

### Backend S3 (AWS, Backblaze B2, Cloudflare R2, Wasabi, MinIO…)

Crie um bucket e uma chave de acesso restrita a ele no painel do provedor:

```powershell
$env:AWS_ACCESS_KEY_ID = "..."
$env:AWS_SECRET_ACCESS_KEY = "..."
infinityfs init --backend s3 --bucket meu-bucket --region sa-east-1                     # AWS
infinityfs init --backend s3 --bucket meu-bucket --endpoint https://s3.us-west-004.backblazeb2.com --region us-west-004
infinityfs init --backend s3 --bucket meu-bucket --endpoint https://<conta>.r2.cloudflarestorage.com --region auto
infinityfs init --backend s3 --bucket meu-bucket --endpoint http://nas.local:9000        # MinIO
```

`--prefix pasta` guarda tudo numa pasta do bucket (vários repositórios no mesmo bucket). Com
`--endpoint`, o bucket vai no caminho da URL (`servidor/bucket`), o que funciona em todos os
compatíveis; `--virtual-hosted` usa `bucket.servidor`. Sem `--secret-key`, a chave é pedida.

### Backend WebDAV (Nextcloud, ownCloud, Synology/QNAP, Koofr…)

```powershell
infinityfs init --backend webdav --url https://nuvem.exemplo.com/remote.php/dav/files/ana/InfinityFS --user ana
```

A senha é pedida (ou `INFINITYFS_WEBDAV_PASSWORD`); no Nextcloud prefira uma **senha de app**
(Configurações → Segurança). A pasta e as subpastas são criadas se não existirem.

No S3 e no WebDAV, `init` (e `migrate`) grava, lê e apaga um objeto de teste antes de continuar,
para falhar logo se a chave, a senha ou as permissões estiverem erradas. As credenciais ficam no
índice local (como a sessão do Telegram) e **não vão para o backup do índice**: num `restore`,
informe-as de novo.

### Versões e lixeira

Quando um arquivo é **substituído** (por `put`, pela unidade montada, pela sincronização…) ou
**apagado**, a versão anterior fica guardada. Como os blocos são endereçados pelo conteúdo, ela
só custa os blocos que mudaram. Por padrão ficam as **10 versões** mais recentes de cada arquivo
(`--keep 0` desliga), opcionalmente só as dos últimos *N* dias. Arquivos vazios e regravações com o
mesmo conteúdo não geram versão. O histórico acompanha pastas renomeadas; o de um arquivo renomeado
sozinho fica no caminho antigo (editores como o Word salvam renomeando o original).

```powershell
infinityfs versions list /docs/contrato.docx        # versões anteriores, com id
infinityfs versions get 42 C:\Temp\                  # baixa a versão 42
infinityfs versions restore 42                       # volta o arquivo para ela (a atual vira versão)
infinityfs versions restore 42 --to "/docs/contrato (antigo).docx"
infinityfs trash                                     # arquivos apagados recuperáveis
infinityfs versions policy --keep 20 --max-days 90   # retenção
infinityfs trash --empty; infinityfs gc              # apaga de vez e libera o espaço
```

### Sincronizando pastas

```powershell
infinityfs sync C:\Users\eu\Documentos /Documentos              # nos dois sentidos
infinityfs sync C:\Users\eu\Documentos /Documentos --dry-run    # só mostra o que faria
infinityfs sync D:\Fotos /Fotos --mode push --delete            # espelho: o computador manda
infinityfs sync C:\Trabalho /Trabalho --every 300               # repete a cada 5 min até Ctrl+C
```

A sincronização compara os dois lados com o estado da última execução (em `<repo>\sync\`):

- **`two-way`** (padrão): mudanças dos dois lados vão para o outro, inclusive exclusões. Se o mesmo
  arquivo mudou dos dois lados, nada se perde: a cópia local vira
  `nome (conflito AAAA-MM-DD HHMM).ext` e as duas versões ficam nos dois lados.
- **`push`** / **`pull`**: um lado manda; com `--delete`, o destino vira espelho da origem.

Arquivos locais só são relidos se o tamanho ou a data mudaram. O que a sincronização substitui ou
apaga no repositório continua recuperável em versões e na lixeira. Em outro computador, o mesmo
comando traz tudo e passa a sincronizar: o repositório funciona como uma pasta na nuvem, cifrada.

### Mudando o destino (migração)

`migrate` move o repositório para outro destino (outro chat do Telegram, outra pasta ou outro
backend), copiando os blocos exatamente como estão (cifrados; não é preciso decifrar nada):

```powershell
infinityfs migrate --backend telegram --target=-1001234567890   # Mensagens Salvas → canal privado
infinityfs migrate --backend local --path E:\InfinityBlocks       # Telegram → HD externo
infinityfs migrate --backend s3 --bucket meu-bucket --endpoint https://s3.us-west-004.backblazeb2.com --region us-west-004
infinityfs migrate --backend telegram --api-id 123456 --target=-100…  # pasta → Telegram (faça antes `login --api-id …`)
```

- Entre chats do Telegram os blocos são **encaminhados** em lotes de 100, sem baixar nem reenviar.
- O índice só passa a usar o novo destino no fim. Se a migração for interrompida, repita o comando:
  ela continua de onde parou, e até lá o repositório segue funcionando no destino antigo.
- No fim, um backup novo do índice é enviado ao novo destino (o `restore` passa a usar ele).
- `--delete-old` apaga do destino antigo os blocos e os backups do índice depois que tudo deu certo.
  Sem ele, os dados antigos ficam onde estavam.

Na interface gráfica: botão **Mudar destino…** no cartão do repositório (com a lista dos seus
canais para escolher).

### Unidade virtual no Windows

1. Instale o WinFsp: <https://winfsp.dev/rel/> (ou `winget install WinFsp.WinFsp`).
2. Monte:

```powershell
infinityfs mount T:
```

A unidade `T:` aparece no Explorer com 1 PB de capacidade anunciada. Copie, abra, edite, renomeie
e apague arquivos normalmente. **Ctrl+C** desmonta e espera os envios pendentes terminarem.

### Pasta montada no Linux (FUSE)

```bash
mkdir -p ~/InfinityFS
infinityfs mount ~/InfinityFS
```

Funciona com qualquer programa (gerenciador de arquivos, `cp`, `rsync`, players de vídeo).
**Ctrl+C** (ou `kill`/SIGTERM, útil com systemd) desmonta e espera os envios. Diferenças em relação
a um sistema de arquivos Linux comum: nomes **não distinguem maiúsculas/minúsculas** (o índice é o
mesmo do Windows), e permissões, dono, links e datas definidas com `touch` não são guardados: tudo
aparece como do usuário que montou (`644`/`755`). Use `--allow-other` para dar acesso a outros
usuários (exige `user_allow_other` em `/etc/fuse.conf`).

### Pasta montada no macOS (macFUSE)

O macOS não tem FUSE nativo. A montagem usa o [macFUSE](https://macfuse.github.io), que é
**opcional**: os pacotes das releases ligam a libfuse de forma fraca, então abrem normalmente sem o
macFUSE e só o **Montar** (ou `infinityfs mount`) pede para instalá-lo.

1. Instale o macFUSE: `brew install --cask macfuse` (ou o instalador do site).
2. Permita a extensão do sistema em **Ajustes do Sistema › Privacidade e Segurança** e reinicie. No
   **Apple Silicon**, antes disso é preciso ligar a **segurança reduzida** no Recovery (desligue o
   Mac, segure o botão de ligar › Opções › Utilitário de Segurança da Inicialização ›
   *Segurança Reduzida* › *Permitir o gerenciamento de extensões de kernel pelo usuário*). Versões
   recentes do macFUSE no macOS 15.4+ também oferecem um modo sem extensão de kernel (FSKit); veja a
   documentação dele.
3. Monte pela interface (**Montar**) ou pela CLI:

```bash
mkdir -p ~/InfinityFS
infinityfs mount ~/InfinityFS
```

Compilando você mesmo, use `--features macfuse` (CLI) ou
`npm run tauri build -- --bundles dmg --features macfuse` (interface). Para o binário também abrir
sem o macFUSE, ligue a libfuse de forma fraca como a release faz:
`RUSTFLAGS="-C link-arg=-Wl,-weak-lfuse"`.

A pasta aparece no Finder como **InfinityFS**, sem os arquivos `._*` do Finder (`noappledouble`).
Valem as mesmas diferenças do Linux (permissões e dono não são guardados; nomes sem distinção de
maiúsculas, como no APFS padrão).

**FUSE-T** ([fuse-t.org](https://www.fuse-t.org)) é uma alternativa sem extensão de kernel (usa um
servidor NFS local) e compatível com a API da libfuse. O `fuser` procura a libfuse pelo `pkg-config`
com o nome `fuse`, e o FUSE-T instala `fuse-t.pc`: seria preciso um `fuse.pc` apontando para a
`libfuse-t` no `PKG_CONFIG_PATH`. **Não testado.**

**Limitação:** na CI, a montagem no macOS só é compilada (com o macFUSE instalado): a extensão não
pode ser aprovada num servidor de CI, então não há uma montagem de verdade como no Linux. A release
confere que os pacotes abrem sem o macFUSE e que a montagem avisa que ele falta.

### Instalando no macOS (app não assinado)

O `.dmg` e a CLI do macOS das [releases](https://github.com/charlesmmorais/infinityfs/releases) **não são assinados nem notarizados pela
Apple** (isso exige uma conta paga de desenvolvedor), então o Gatekeeper bloqueia a primeira
abertura. Para abrir:

- arraste o **InfinityFS** para Aplicativos, clique com o **botão direito › Abrir** e confirme em
  **Abrir**. No macOS 15 ou mais novo, se a opção não aparecer, tente abrir uma vez e depois use
  **Ajustes do Sistema › Privacidade e Segurança › Abrir Mesmo Assim**; ou
- remova a quarentena pelo Terminal:

```bash
xattr -dr com.apple.quarantine /Applications/InfinityFS.app
xattr -d com.apple.quarantine ./infinityfs      # a CLI, depois de extrair o .tar.gz
```

### Opções de cache da montagem

| Opção | Padrão | O que faz |
| --- | --- | --- |
| `--cache-mib` | 256 | Cache de blocos decifrados em memória |
| `--disk-cache-mib` | 4096 | Cache em disco de blocos cifrados (`0` desliga) |
| `--readahead` | 2 | Blocos baixados adiantado em leitura sequencial (`0` desliga) |

`infinityfs cache` mostra o uso do cache em disco; `infinityfs cache --clear` o esvazia.

Enquanto a unidade está montada, o repositório fica travado para os comandos que alteram o índice
(`put`, `rm`, `mv`, `mkdir`, `gc`, `backup`, `restore`); `ls`, `get`, `info` e `verify` continuam funcionando.

### Recuperando em outro computador

Só é preciso o backend e a senha:

```powershell
# Backend local (ex.: HD externo que agora aparece como E:)
infinityfs restore --backend local --path E:\InfinityBlocks

# S3 / WebDAV: as mesmas opções do init
infinityfs restore --backend s3 --bucket meu-bucket --region sa-east-1
infinityfs restore --backend webdav --url https://nuvem.exemplo.com/remote.php/dav/files/ana/InfinityFS --user ana

# Telegram: o primeiro comando salva a configuração; faça login e repita
infinityfs restore --backend telegram --api-id 123456 --target me
infinityfs login
infinityfs restore
```

Alterações feitas depois do último backup não estarão no índice restaurado (os blocos delas ficam
órfãos no backend e o `gc` os remove). Rode `infinityfs verify` depois de restaurar.

### Comandos

| Comando | O que faz |
| --- | --- |
| `init` | Cria o repositório (backend, senha, tamanho de bloco, compressão) |
| `login [--phone +55…]` | Autentica no Telegram (QR Code ou código) e salva a sessão |
| `telegram-chats` | Lista seus canais e grupos (para usar um canal privado como destino) |
| `migrate --backend … [--delete-old]` | Muda o destino dos blocos copiando tudo (retomável) |
| `put <origens…> --dest /pasta` | Envia arquivos/pastas (blocos repetidos não são reenviados) |
| `get <caminho> [destino]` | Baixa arquivo ou pasta, conferindo o hash |
| `ls [prefixo] [-l]` | Lista arquivos |
| `mv <origem> <destino>` | Renomeia/move (só metadados) |
| `mkdir <caminho>` | Cria uma pasta |
| `rm <caminhos…>` | Remove do índice (vai para a lixeira) |
| `sync <pasta> [/pasta] [--mode two-way\|push\|pull] [--delete] [--dry-run] [--every s]` | Sincroniza uma pasta local com uma do repositório |
| `versions list\|get\|restore\|rm\|policy` | Versões anteriores de arquivos e retenção |
| `trash [prefixo] [--empty]` | Arquivos apagados recuperáveis |
| `gc` | Apaga do backend os blocos que nenhum arquivo nem versão usa mais |
| `verify [prefixo]` | Baixa e confere todos os blocos |
| `info` | Estatísticas e economia por deduplicação/compressão |
| `mount [T: \| pasta] [opções de cache]` | Monta como unidade do Windows (WinFsp) ou pasta no Linux (FUSE) |
| `cache [--clear]` | Mostra ou esvazia o cache de blocos em disco |
| `backup [--force]` | Envia o backup cifrado do índice (automático após alterações) |
| `restore [--backend …] [--force]` | Reconstrói o índice a partir do backend |

A opção global `--no-backup` desliga o backup automático num comando.

Variáveis de ambiente: `INFINITYFS_REPO` (pasta do repositório, padrão `%APPDATA%\InfinityFS\default`),
`INFINITYFS_PASSPHRASE` (evita o prompt de senha; cuidado em máquinas compartilhadas),
`TG_API_ID`, `TG_API_HASH`, `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_REGION`,
`INFINITYFS_WEBDAV_USER`, `INFINITYFS_WEBDAV_PASSWORD`.

## ⚠️ Cuidados

- **Sem a senha não há recuperação.** Não existe "esqueci minha senha".
- **O índice é recuperável a partir do backend até o último backup.** Confira com `infinityfs info`
  quando foi o último. Arquivos ainda na fila de envio da unidade virtual ficam só no disco local
  (`staging`) até serem enviados.
- O cabeçalho do manifesto expõe ao provedor o sal do scrypt e os parâmetros do repositório (não são
  segredos) e o tamanho aproximado do índice.
- **`telegram.session` dá acesso total à sua conta do Telegram.** Proteja essa pasta. Pelo mesmo
  motivo, use no S3/WebDAV uma chave ou senha de app **restrita** ao bucket/pasta: ela fica no índice
  local (não vai para o backup do índice).
- Versões guardam o conteúdo anterior dos arquivos: apagar um arquivo **não** apaga os dados dele
  até a versão sair da retenção (ou `trash --empty`) e o `gc` rodar.
- O índice local e a pasta `staging` (arquivos em edição ou aguardando envio) ficam **em texto claro**
  no seu disco; os blocos no backend e no cache em disco são cifrados. Use BitLocker/LUKS se o
  computador for compartilhado.
- Na unidade virtual, permissões (NTFS ou Unix), atributos e datas definidos manualmente não são guardados.
- Editar um arquivo grande pela unidade exige espaço livre local equivalente até ele ser enviado.
- Com a abertura automática ligada, a senha do repositório fica no cofre do sistema (Gerenciador de
  Credenciais do Windows / Keychain do macOS): quem usar a sua conta do computador abre o repositório
  sem digitá-la. Desligue a opção em computadores compartilhados.
- O Telegram não oferece SLA nem garantia de durabilidade, e contas podem sofrer limites ou bloqueios.
  **Não use como cópia única de nada importante.**
- O uso deve respeitar os [Termos de Serviço](https://telegram.org/tos) e os termos da API do Telegram.

## Roadmap

| Versão | Entrega | Status |
| --- | --- | --- |
| v0.1 | Storage Engine: blocos, criptografia, deduplicação, SQLite, CLI, backends local e Telegram | ✅ |
| v0.2 | Unidade virtual no Windows (WinFsp), pastas, leitura parcial com cache em memória, envio em segundo plano | ✅ |
| v0.3 | Backup cifrado do índice no backend (automático, 3 snapshots) e reconstrução a partir dele | ✅ |
| v0.4 | Cache em disco (cifrado), pré-busca para streaming, FUSE no Linux | ✅ |
| v0.5 | Interface gráfica (Tauri + React) e monitor de transferências | ✅ |
| v1.0 | Múltiplos backends (S3, WebDAV), sincronização e versionamento | ✅ |
| v1.1 | Login no Telegram por QR Code, canal privado criado automaticamente, bandeja e início com o sistema | ✅ |

## Testes

```powershell
cargo test                                   # CLI e bibliotecas
cd crates\infinityfs-gui; npm run build; cargo test -p infinityfs-gui   # interface
```

A lógica da unidade virtual (`infinityfs-vfs/tests`) é testada sem WinFsp nem FUSE. A CI (GitHub
Actions) roda os testes no Windows, no Linux e no macOS, compila a interface gráfica nos três
sistemas (e, no macOS, também a montagem com o macFUSE instalado) e faz uma **montagem FUSE de verdade** no Linux
(`scripts/fuse-smoke.sh`): copia, edita, renomeia e apaga arquivos pela pasta montada, remonta e
confere o conteúdo, inclusive lendo só do cache em disco, com o backend fora do ar.

Os backends S3 e WebDAV são testados contra um servidor falso embutido nos testes (que confere a
assinatura SigV4 e as regras do WebDAV) e, na CI, contra servidores reais (`rclone serve s3` e
`rclone serve webdav`). Para testar contra o seu:
`INFINITYFS_TEST_S3="https://endpoint|bucket|chave|segredo"` ou
`INFINITYFS_TEST_WEBDAV="https://servidor/pasta|usuário|senha"` e
`cargo test -p infinityfs-backends --test http_backends`.

Cada tag `v*` dispara `.github/workflows/release.yml`, que gera os pacotes de Windows (NSIS), Linux
(.deb e AppImage, compilados no Ubuntu 22.04 para rodar em distribuições mais novas) e macOS
(.dmg universal), além da CLI de cada sistema, e os anexa à release da tag.

## Licença

MIT.

[grammers]: https://codeberg.org/Lonami/grammers
