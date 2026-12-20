# InfinityFS

[![CI](https://github.com/charlesmmorais/infinityfs/actions/workflows/ci.yml/badge.svg)](https://github.com/charlesmmorais/infinityfs/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/charlesmmorais/infinityfs)](https://github.com/charlesmmorais/infinityfs/releases)
[![Licença: MIT](https://img.shields.io/badge/licen%C3%A7a-MIT-blue)](LICENSE)
![Windows | Linux | macOS](https://img.shields.io/badge/plataformas-Windows%20%7C%20Linux%20%7C%20macOS-555)

**Português** · [English](README.en.md) · [Español](README.es.md) · [Français](README.fr.md) ·
[Italiano](README.it.md) · [Deutsch](README.de.md) · [Русский](README.ru.md) · [日本語](README.ja.md) ·
[中文](README.zh-CN.md)

[Guia experimental para usar Telegram em T: e OneDrive em O: na mesma janela](docs/multirepo.md)

Sistema de arquivos virtual, **criptografado** e **independente de provedor**, escrito em Rust.
Seus arquivos viram blocos cifrados que podem ficar numa pasta ou HD externo, no **Telegram**, em
qualquer **S3** (AWS, Backblaze B2, Cloudflare R2, Wasabi, MinIO…) ou num servidor **WebDAV**
(Nextcloud, ownCloud, NAS…), e você muda de um para outro quando quiser. O repositório aparece como
uma **unidade no Windows** ou uma **pasta no Linux e no macOS**, ou é usado pela interface gráfica e
pela linha de comando.

> [!WARNING]
> **Use o Telegram só como segundo backup ou para arquivos que você aceita perder.** Os blocos vão
> cifrados, então ninguém lê o conteúdo, mas não há garantia de que continuem lá: o Telegram não é um
> serviço de armazenamento, não oferece SLA e pode limitar, bloquear ou apagar a conta (e com ela os
> blocos) a qualquer momento. Para a cópia principal, prefira uma pasta, um disco externo, S3 ou WebDAV.

## OneDrive no Windows · prévia 1.5.0

A opção **OneDrive** usa o Microsoft Graph e a montagem WinFsp existente. Consulte o [guia de configuração e teste](docs/onedrive.md) para autorizar a conta e montar a unidade. O ID público do InfinityFS já vem configurado.

## Recursos

- **Criptografia de ponta a ponta**: AES-256-GCM com chave derivada da senha (scrypt). O provedor
  só vê blocos opacos com nomes aleatórios.
- **Cinco backends**, com **migração** entre eles sem decifrar nada: pasta local/HD externo,
  Telegram (canal privado criado automaticamente), S3, WebDAV e OneDrive (destino de migração pela CLI).
- **Deduplicação e compressão**: blocos cortados pelo conteúdo (FastCDC), então editar um arquivo grande reenvia só o trecho alterado; blocos repetidos são enviados uma vez só; zstd antes de cifrar.
- **[Envio adaptativo e limpeza de versões em lote](docs/uploads.md)** · [v1.3.0](CHANGELOG.md)
- **[Atualização assinada e recuperação](docs/updates.md)** · ML-DSA-65 · Na tela de repositórios, abra **Atualizações**. A primeira instalação da série 1.4 é manual. Depois, você pode ativar a preparação automática de versões assinadas da interface.
- **Unidade virtual**: WinFsp no Windows, FUSE no Linux, macFUSE no macOS. Gravação local imediata e
  envio em segundo plano, retomado se o programa cair.
- **Leitura sob demanda** com cache em memória, cache em disco (cifrado) e pré-busca para vídeo.
- **Versionamento e lixeira**: arquivos substituídos ou apagados continuam recuperáveis.
- **Sincronização de pastas** nos dois sentidos, com tratamento de conflitos.
- **Recuperação de desastre**: o índice também vai cifrado para o backend; com o backend e a senha
  você reconstrói tudo em outro computador.
- **Interface gráfica** (Tauri + React) com navegador de arquivos, monitor de transferências,
  bandeja do sistema e início automático; **CLI** completa.
- **Pacotes prontos** para Windows, Linux e macOS (Intel e Apple Silicon).

## Início rápido

**Interface gráfica**: baixe o pacote do seu sistema nas
[releases](https://github.com/charlesmmorais/infinityfs/releases) (veja [Instalando](#instalando)),
abra o **InfinityFS**, clique em **Novo repositório**, escolha onde guardar os blocos e defina a
senha. Depois é só arrastar arquivos para a janela ou clicar em **Montar**.

**Linha de comando**:

```bash
infinityfs init --backend local --path /mnt/hd-externo/blocos   # cria o repositório (pede a senha)
infinityfs put ~/Documentos --dest /docs                        # envia uma pasta
infinityfs ls /docs                                             # lista
infinityfs get /docs/Documentos ~/Restaurado                    # baixa
infinityfs mount ~/InfinityFS                                   # monta como pasta (T: no Windows)
```

## Por que não usar só um "HD ilimitado no Telegram"?

- **Seus dados são cifrados antes de sair do computador.** Nem o provedor nem quem invadir a conta
  consegue ler o conteúdo, e os nomes dos blocos são HMACs, então também não dá para descobrir se
  você guarda um arquivo conhecido.
- **Integridade verificada**: cada bloco é autenticado (GCM) e conferido por SHA-256; trocar ou
  corromper um bloco é detectado.
- **Provedor plugável**: o motor só conhece o trait `StorageBackend`. Se o Telegram mudar as regras,
  `migrate` copia tudo para um bucket S3, uma pasta WebDAV ou um HD.
- **Nada se perde por engano**: arquivos substituídos ou apagados viram versões anteriores.
- **Código aberto**: nada de executável de terceiros com acesso à sua conta.

## Arquitetura

### Visão geral

```mermaid
flowchart TB
    subgraph Interfaces
        GUI["infinityfs-gui<br/>Tauri + React"]
        CLI["infinityfs-cli<br/>binário infinityfs"]
    end
    APP["infinityfs-app<br/>repositórios, montagem, backup periódico,<br/>migração, sincronização"]
    VFS["infinityfs-vfs<br/>Vfs portátil + adaptadores"]
    CORE["infinityfs-core<br/>motor: codec, chaves, índice SQLite,<br/>caches, versões, backup do índice"]
    BACK["infinityfs-backends<br/>trait StorageBackend"]
    OS["WinFsp · FUSE · macFUSE"]
    STORE[("Pasta/HD · Telegram · S3 · WebDAV")]

    GUI --> APP
    CLI --> APP
    APP --> VFS
    APP --> CORE
    APP --> BACK
    VFS --> CORE
    VFS --> OS
    CORE -->|blocos cifrados| BACK
    BACK --> STORE
```

| Crate | Responsabilidade |
| --- | --- |
| `infinityfs-core` | Motor: codec (zstd + AES-GCM), chaves (scrypt), índice SQLite com pastas, deduplicação, caches em memória e em disco, versões, verificação, GC, backup do índice, trava do repositório |
| `infinityfs-backends` | `LocalBackend` (pasta/HD/NAS), `TelegramBackend` (MTProto via [grammers]), `S3Backend` (assinatura SigV4 própria) e `WebDavBackend` (reqwest + rustls) |
| `infinityfs-vfs` | Camada portátil `Vfs` (caminhos, leitura aleatória, escrita com arquivo de preparo, fila de envio), testável sem sistema operacional, e os adaptadores `winfsp_fs` (Windows) e `fuse_fs` (Linux e macOS) |
| `infinityfs-app` | Lógica compartilhada pela CLI e pela interface: criar/abrir repositórios, escolher backend, cache, montagem, backup periódico, migração e sincronização |
| `infinityfs-cli` | Binário `infinityfs` (clap) |
| `infinityfs-gui` | Interface gráfica: backend Tauri em `src-tauri/` (comandos que chamam o `infinityfs-app`), frontend React + TypeScript em `src/` |
| `infinityfs-macfuse` | Ponte para o `fuser` com a libfuse do macFUSE (só com a feature `macfuse` no macOS) |

### Caminho dos dados

```mermaid
flowchart LR
    F["arquivo"] --> C["blocos de 2 a 32 MiB<br/>(corte pelo conteúdo)"]
    C --> H["SHA-256"]
    H -->|já existe no índice| D["só referencia<br/>(deduplicação)"]
    H -->|novo| Z["zstd"] --> E["AES-256-GCM"] --> B[("backend")]
    H --> I[("índice SQLite<br/>arquivo → blocos")]
```

Os blocos são cortados pelo conteúdo (**FastCDC**): o ponto de corte depende só dos últimos 64 bytes
lidos, então inserir ou apagar dados no meio de um arquivo muda apenas os blocos daquele trecho, e os
outros continuam iguais e são deduplicados. Com o padrão de 32 MiB (`init --chunk-mib`), os blocos
têm de 2 a 32 MiB, cerca de 8 MiB em média. Repositórios criados em versões anteriores continuam com
blocos fixos de 32 MiB, e `init --fixed-chunks` também cria um repositório assim.

![Reenvio de um arquivo de 114 MiB editado em dois lugares: 114,4 MiB com blocos fixos, 18,1 MiB com FastCDC](docs/img/fastcdc-benchmark.png)

O motor ajusta os envios simultâneos conforme a latência. Por padrão, usa até 4 no S3 e no WebDAV, 2 no disco local e 1 no Telegram. Para enviar um bloco por vez, defina `INFINITYFS_UPLOAD_PARALLEL=1` antes de abrir o programa. [Configuração e benchmark](docs/uploads.md)

Cada bloco no backend tem o formato `"IFS1" | flags | nonce(12) | ciphertext+tag`. O nome remoto é
`HMAC-SHA256(subchave, SHA-256 do conteúdo)`, e esse nome é também o AAD do GCM: trocar um bloco
por outro no provedor faz a decifragem falhar. No Telegram, cada bloco é um documento (até 2000 MiB)
num chat; no S3 e no WebDAV, um objeto; no backend local, um arquivo.

### Chaves e criptografia

```mermaid
flowchart LR
    P["senha"] --> S["scrypt<br/>N=2^15, r=8, p=1<br/>sal de 16 bytes"]
    S --> K["chave mestra<br/>256 bits"]
    K --> A["AES-256-GCM<br/>conteúdo dos blocos<br/>e snapshots do índice"]
    K --> M["HMAC-SHA256<br/>subchave dos nomes"]
    K --> V["verificador<br/>detecta senha errada"]
```

A chave mestra nunca é gravada: ela é derivada da senha a cada abertura e zerada da memória ao ser
descartada. O verificador (um texto conhecido cifrado) permite recusar uma senha errada antes de
tocar em qualquer bloco. Repositórios podem ser criados sem criptografia (para backups locais), e
então os nomes são o próprio SHA-256.

**O que cada parte vê:**

| | Conteúdo | Nomes e pastas | Tamanhos | Sal e parâmetros |
| --- | --- | --- | --- | --- |
| Provedor (Telegram, S3, WebDAV…) | não | não | aproximados (blocos) | sim (cabeçalho do manifesto) |
| Cache em disco (`<repo>/cache`) | não (blocos cifrados) | não | sim | não |
| Índice local (`index.db`) e `staging/` | arquivos em edição | sim | sim | sim |

### Índice

O índice é um SQLite em `<repo>/index.db` com as tabelas `chunks` (blocos únicos, endereçados pelo
SHA-256 do conteúdo, com a referência no backend), `files` e `file_chunks` (cada arquivo como uma
sequência de blocos), `dirs` (pastas, inclusive vazias), `versions` e `version_chunks` (versões
anteriores e arquivos apagados), `pending_uploads` (fila de envio da unidade virtual) e `meta`
(backend, sal, verificador, tamanho de bloco, compressão). Caminhos são comparados **sem distinção
de maiúsculas/minúsculas** em todos os sistemas.

### Gravação pela unidade virtual (write-back)

Blocos no backend são imutáveis e o envio é lento, então a unidade grava primeiro no disco local:

```mermaid
sequenceDiagram
    participant P as Programa
    participant V as Vfs
    participant S as staging/ (local)
    participant Q as fila de envio
    participant B as backend
    P->>V: abre e escreve
    V->>S: copia o arquivo na 1ª escrita
    P->>V: escritas e leituras (velocidade de disco)
    P->>V: fecha
    V->>S: vira snapshot
    V->>Q: registra no SQLite (pending_uploads)
    Note over P,V: o arquivo já aparece com o tamanho certo
    Q->>B: cifra e envia os blocos em segundo plano
    Q->>S: apaga o snapshot depois do envio
```

Se o programa cair, a fila é **retomada** na próxima abertura.

### Leitura: cache em dois níveis e pré-busca

```mermaid
flowchart LR
    R["leitura"] --> M{"cache em memória<br/>blocos decifrados<br/>256 MiB"}
    M -->|falta| D{"cache em disco<br/>blocos cifrados<br/>4 GiB, LRU"}
    D -->|falta| B[("backend")]
```

- Leituras baixam só os blocos necessários; leituras simultâneas do mesmo bloco esperam **um único**
  download.
- O **cache em disco** guarda os blocos como vieram do backend (**cifrados**), sobrevive a
  reinícios e descarta cópias corrompidas.
- **Pré-busca**: em leitura sequencial (vídeo, cópia, `cat`), os próximos blocos (2, por padrão)
  são baixados em paralelo. Saltos (pular no vídeo) não disparam downloads extras.

### Backup do índice e recuperação de desastre

Sem o índice, os blocos no backend são só ruído cifrado. Por isso o índice também vai para o backend:

- Depois de cada comando que altera o índice (e a cada 5 minutos com a unidade montada), um
  **snapshot cifrado** do SQLite é enviado, dividido em partes como qualquer arquivo. Se nada mudou,
  nada é enviado.
- Um único objeto nomeado, o **manifesto** (`ifsmanifest`), aponta para os **3 snapshots mais
  recentes**. Ele começa com um cabeçalho em texto claro só com o necessário para derivar a chave
  (sal, verificador, parâmetros); a lista de snapshots é cifrada.
- `infinityfs restore` acha o manifesto, confere a senha, baixa o snapshot íntegro mais recente
  (ou o anterior, se ele estiver corrompido) e recria o `index.db`.

### Repositório no disco

```text
<repo>/                      padrão: %APPDATA%\InfinityFS\default (Windows),
│                            ~/.local/share/InfinityFS/default (Linux),
│                            ~/Library/Application Support/InfinityFS/default (macOS)
├── index.db                 índice SQLite
├── staging/                 arquivos em edição e aguardando envio
├── cache/                   cache em disco (blocos cifrados)
├── sync/                    estado das sincronizações de pastas
├── telegram.session         sessão do Telegram (só no backend Telegram)
└── repo.lock                trava: um programa por vez
```

## Instalando

As [releases](https://github.com/charlesmmorais/infinityfs/releases) trazem pacotes prontos:

| Sistema | Interface gráfica | Só a linha de comando |
| --- | --- | --- |
| Windows (x64) | `InfinityFS_<versão>_windows_x64-setup.exe` | `infinityfs-cli_<versão>_windows_x64.zip` |
| Linux (x86_64) | `infinityfs_<versão>_amd64.deb` ou `InfinityFS_<versão>_x86_64.AppImage` | `infinityfs-cli_<versão>_linux_x86_64.tar.gz` |
| macOS (Intel e Apple Silicon) | `InfinityFS_<versão>_macos_universal.dmg` | `infinityfs-cli_<versão>_macos_universal.tar.gz` |

O arquivo `SHA256SUMS.txt` de cada release permite conferir os downloads.

Para montar como unidade/pasta, instale também o [WinFsp](https://winfsp.dev/rel/) (Windows), o
pacote `fuse3` (Linux) ou o [macFUSE](https://macfuse.github.io) (macOS). Sem eles todo o resto
funciona; só a montagem fica indisponível.

### macOS: abrindo o app não assinado

Os pacotes do macOS **não são assinados nem notarizados pela Apple** (isso exige uma conta paga de
desenvolvedor), então o Gatekeeper bloqueia a primeira abertura. Para abrir:

- arraste o **InfinityFS** para Aplicativos, clique com o **botão direito › Abrir** e confirme em
  **Abrir**. No macOS 15 ou mais novo, se a opção não aparecer, tente abrir uma vez e depois use
  **Ajustes do Sistema › Privacidade e Segurança › Abrir Mesmo Assim**; ou
- remova a quarentena pelo Terminal:

```bash
xattr -dr com.apple.quarantine /Applications/InfinityFS.app
xattr -d com.apple.quarantine ./infinityfs      # a CLI, depois de extrair o .tar.gz
```

## Uso

### Interface gráfica

Abra o **InfinityFS**. A tela inicial lista os repositórios da pasta padrão e os que você adicionar
com **Adicionar existente**. Por ela você:

- **cria repositórios** (pasta local/HD externo, Telegram, S3 ou WebDAV, com ou sem criptografia) e
  faz o **login no Telegram** (por **QR Code** ou telefone e código, com a senha de duas etapas) sem
  usar o terminal. No Telegram, o padrão é guardar os blocos num **canal privado novo**
  ("InfinityFS" ou o nome que você escolher), criado sozinho na sua conta;
- **abre** um repositório com a senha e navega pelos arquivos: enviar arquivos e pastas (botões ou
  **arrastando** para a janela), baixar, criar pasta, renomear e apagar;
- mostra as **versões** de um arquivo (duplo clique) para baixar ou restaurar uma delas, e recupera
  arquivos apagados na **lixeira**;
- **sincroniza uma pasta** do computador com uma pasta do repositório (pode simular antes);
- **monta** o repositório como unidade (escolhendo a letra) ou como pasta, com um clique;
- acompanha o **monitor de transferências**: velocidade em tempo real (gráfico dos últimos 90 s),
  envios e downloads com progresso e tempo restante, fila de envio, deduplicação, acertos de cache e
  o registro de eventos;
- fica na **bandeja do sistema**: fechar a janela não desmonta a unidade. Em **Manutenção ›
  Inicialização e bandeja** dá para **iniciar com o sistema** e abrir e montar um repositório
  sozinho (a senha fica no Gerenciador de Credenciais do Windows ou no Keychain do macOS, nunca em
  arquivo; no Linux, no keyring do kernel, até reiniciar);
- em **Manutenção**: verifica a integridade, ajusta a retenção de versões, libera espaço (GC),
  esvazia o cache em disco e envia o backup do índice.

Ao sair (**Sair** no menu da bandeja, ou fechar a janela com a opção de bandeja desligada) com um
repositório aberto, a interface desmonta a unidade, espera os envios pendentes (ou sai sem esperar:
eles são retomados na próxima abertura) e envia o backup do índice. Um repositório só pode estar
aberto em um programa por vez (interface, `mount` ou um comando que altere o índice).

### Linha de comando: backends

#### Pasta local ou HD externo

```powershell
infinityfs init --backend local --path D:\InfinityBlocks
infinityfs put C:\Users\eu\Documentos --dest /backup
infinityfs ls /backup
infinityfs get /backup/Documentos C:\Restaurado
infinityfs verify
infinityfs info
```

#### Telegram

1. Crie um `api_id` e `api_hash` em <https://my.telegram.org> › *API development tools*.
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
nome. O id do canal criado fica gravado no repositório, então ele é criado uma vez só. Outros
destinos: `--target me` (*Mensagens Salvas*), `--target @canal` ou o id de um canal/grupo que já
existe:

```powershell
infinityfs telegram-chats                          # lista seus canais e grupos, com o id de cada um
infinityfs migrate --backend telegram --target=-1001234567890
infinityfs migrate --backend telegram --target new # move para um canal privado novo
```

Canais públicos (`@nome`) também funcionam, mas qualquer pessoa que achar o nome vê e baixa os
blocos (cifrados).

#### S3 (AWS, Backblaze B2, Cloudflare R2, Wasabi, MinIO…)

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

#### WebDAV (Nextcloud, ownCloud, Synology/QNAP, Koofr…)

```powershell
infinityfs init --backend webdav --url https://nuvem.exemplo.com/remote.php/dav/files/ana/InfinityFS --user ana
```

A senha é pedida (ou `INFINITYFS_WEBDAV_PASSWORD`); no Nextcloud prefira uma **senha de app**
(Configurações › Segurança). A pasta e as subpastas são criadas se não existirem.

No S3 e no WebDAV, `init` (e `migrate`) grava, lê e apaga um objeto de teste antes de continuar,
para falhar logo se a chave, a senha ou as permissões estiverem erradas. As credenciais ficam no
índice local (como a sessão do Telegram) e **não vão para o backup do índice**: num `restore`,
informe-as de novo.

### Versões e lixeira

Quando um arquivo é **substituído** (por `put`, pela unidade montada, pela sincronização…) ou
**apagado**, a versão anterior fica guardada. Como os blocos são endereçados pelo conteúdo, ela só
custa os blocos que mudaram. Por padrão ficam as **10 versões** mais recentes de cada arquivo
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

**No app**, o botão **Lixeira** fica na barra acima da lista de arquivos, ao lado de **Versões**. Ele
mostra os arquivos apagados da pasta atual (marque **Todo o repositório** para ver todos); selecione e
clique em **Recuperar**, ou em **Apagar de vez**. **Na linha de comando**, `infinityfs trash` lista os
arquivos apagados com o id de cada um, e `infinityfs versions restore <id>` recupera.

Apagar na unidade ou pasta montada funciona igual: o arquivo vai para a lixeira do InfinityFS, e não
para a Lixeira do Windows, do macOS ou do Linux. No Windows, o Explorador pode avisar que a exclusão é
permanente, mas o arquivo continua recuperável na lixeira do InfinityFS enquanto a retenção permitir.

### Sincronizando pastas

```powershell
infinityfs sync C:\Users\eu\Documentos /Documentos              # nos dois sentidos
infinityfs sync C:\Users\eu\Documentos /Documentos --dry-run    # só mostra o que faria
infinityfs sync D:\Fotos /Fotos --mode push --delete            # espelho: o computador manda
infinityfs sync C:\Trabalho /Trabalho --every 300               # repete a cada 5 min até Ctrl+C
```

A sincronização compara os dois lados com o estado da última execução (em `<repo>/sync/`):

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

Na interface gráfica: botão **Mudar destino…** no cartão do repositório.

### Montagem

#### Windows (WinFsp)

1. Instale o WinFsp: <https://winfsp.dev/rel/> (ou `winget install WinFsp.WinFsp`).
2. Monte com `infinityfs mount T:` (ou pelo botão **Montar** da interface).

A unidade aparece no Explorer com 1 PB de capacidade anunciada. Copie, abra, edite, renomeie e
apague arquivos normalmente. **Ctrl+C** desmonta e espera os envios pendentes terminarem.

#### Linux (FUSE)

```bash
sudo apt install fuse3
mkdir -p ~/InfinityFS
infinityfs mount ~/InfinityFS
```

Funciona com qualquer programa (gerenciador de arquivos, `cp`, `rsync`, players de vídeo).
**Ctrl+C** (ou `kill`/SIGTERM, útil com systemd) desmonta e espera os envios. `--allow-other` dá
acesso a outros usuários (exige `user_allow_other` em `/etc/fuse.conf`).

#### macOS (macFUSE)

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
3. Monte pela interface (**Montar**) ou com `infinityfs mount ~/InfinityFS`.

A pasta aparece no Finder como **InfinityFS**, sem os arquivos `._*` do Finder (`noappledouble`).

**FUSE-T** ([fuse-t.org](https://www.fuse-t.org)) é uma alternativa sem extensão de kernel (usa um
servidor NFS local) e compatível com a API da libfuse. O `fuser` procura a libfuse pelo `pkg-config`
com o nome `fuse`, e o FUSE-T instala `fuse-t.pc`: seria preciso um `fuse.pc` apontando para a
`libfuse-t` no `PKG_CONFIG_PATH`. **Não testado.**

#### Diferenças em relação a um disco comum

- Nomes **não distinguem maiúsculas/minúsculas** em nenhum sistema (o índice é o mesmo).
- Permissões (NTFS ou Unix), dono, links e datas definidas manualmente não são guardados: no Linux e
  no macOS tudo aparece como do usuário que montou (`644`/`755`).
- Editar um arquivo grande exige espaço livre local equivalente até ele ser enviado.
- Enquanto a unidade está montada, o repositório fica travado para os comandos que alteram o índice
  (`put`, `rm`, `mv`, `mkdir`, `gc`, `backup`, `restore`); `ls`, `get`, `info` e `verify` continuam
  funcionando.

#### Opções de cache da montagem

| Opção | Padrão | O que faz |
| --- | --- | --- |
| `--cache-mib` | 256 | Cache de blocos decifrados em memória |
| `--disk-cache-mib` | 4096 | Cache em disco de blocos cifrados (`0` desliga) |
| `--readahead` | 2 | Blocos baixados adiantado em leitura sequencial (`0` desliga) |

`infinityfs cache` mostra o uso do cache em disco; `infinityfs cache --clear` o esvazia.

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

### Referência de comandos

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
| `mount [T: \| pasta] [opções de cache]` | Monta como unidade do Windows ou pasta no Linux/macOS |
| `cache [--clear]` | Mostra ou esvazia o cache de blocos em disco |
| `backup [--force]` | Envia o backup cifrado do índice (automático após alterações) |
| `restore [--backend …] [--force]` | Reconstrói o índice a partir do backend |

A opção global `--no-backup` desliga o backup automático num comando; `--repo <pasta>` escolhe o
repositório.

Variáveis de ambiente: `INFINITYFS_REPO` (pasta do repositório), `INFINITYFS_PASSPHRASE` (evita o
prompt de senha; cuidado em máquinas compartilhadas), `TG_API_ID`, `TG_API_HASH`,
`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_REGION`, `INFINITYFS_WEBDAV_USER`,
`INFINITYFS_WEBDAV_PASSWORD`.

## Compilando

Requisitos comuns: [Rust](https://rustup.rs) 1.89+. Para a interface, também o
[Node.js](https://nodejs.org) 20+.

**Windows**: Visual Studio Build Tools (C++) e **libclang**, usada para gerar as ligações com o
WinFsp. O Build Tools já traz a libclang; basta apontar para ela:

```powershell
$env:LIBCLANG_PATH = "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\Llvm\x64\bin"
cargo build --release      # binário em target\release\infinityfs.exe
```

O binário abre sem o WinFsp instalado (a DLL é carregada sob demanda); só o `mount` o exige.

**Linux**: um compilador C e, para montar, o pacote `fuse3` (não é preciso a `libfuse-dev`):

```bash
sudo apt install build-essential fuse3
cargo build --release      # binário em target/release/infinityfs
```

**macOS** (11 Big Sur ou mais novo): as ferramentas de linha de comando do Xcode
(`xcode-select --install`):

```bash
cargo build --release                       # sem montagem; não precisa do macFUSE
cargo build --release --features macfuse    # com montagem; exige o macFUSE para compilar
```

Com `--features macfuse`, o binário só abre com o macFUSE instalado, a não ser que a libfuse seja
ligada de forma fraca, como a release faz: `RUSTFLAGS="-C link-arg=-Wl,-weak-lfuse"`.

*Features* da CLI: `telegram`, `http` (S3 e WebDAV), `mount` e, no macOS, `macfuse`. Exemplo sem a
unidade virtual (dispensa a libclang):
`cargo build --release -p infinityfs-cli --no-default-features --features telegram,http`.

**Interface gráfica**: no Linux, instale antes as bibliotecas do WebView
(`sudo apt install libwebkit2gtk-4.1-dev libxdo-dev libssl-dev librsvg2-dev`); no Windows e no
macOS o WebView já vem com o sistema.

```bash
cd crates/infinityfs-gui
npm install
npm run tauri dev                              # desenvolvimento, com recarga automática
npm run tauri build                            # NSIS no Windows; .deb/AppImage no Linux
npm run tauri build -- --bundles dmg           # macOS (acrescente --features macfuse para montar)
```

## ⚠️ Cuidados

- **Sem a senha não há recuperação.** Não existe "esqueci minha senha".
- **O índice é recuperável a partir do backend até o último backup.** Confira com `infinityfs info`
  quando foi o último. Arquivos ainda na fila de envio da unidade virtual ficam só no disco local
  (`staging`) até serem enviados.
- O cabeçalho do manifesto expõe ao provedor o sal do scrypt e os parâmetros do repositório (não são
  segredos) e o tamanho aproximado do índice.
- **`telegram.session` dá acesso total à sua conta do Telegram.** Proteja essa pasta. Pelo mesmo
  motivo, use no S3/WebDAV uma chave ou senha de app **restrita** ao bucket/pasta: ela fica no
  índice local (não vai para o backup do índice).
- Versões guardam o conteúdo anterior dos arquivos: apagar um arquivo **não** apaga os dados dele
  até a versão sair da retenção (ou `trash --empty`) e o `gc` rodar.
- O índice local e a pasta `staging` ficam **em texto claro** no seu disco; os blocos no backend e no
  cache em disco são cifrados. Use BitLocker, LUKS ou FileVault se o computador for compartilhado.
- Com a abertura automática ligada, a senha do repositório fica no cofre do sistema (Gerenciador de
  Credenciais do Windows ou Keychain do macOS): quem usar a sua conta do computador abre o
  repositório sem digitá-la. Desligue a opção em computadores compartilhados.
- O Telegram não oferece SLA nem garantia de durabilidade, e contas podem sofrer limites ou
  bloqueios. **Não use como cópia única de nada importante.**
- O uso deve respeitar os [Termos de Serviço](https://telegram.org/tos) e os termos da API do
  Telegram.

## Roadmap

| Versão | Entrega | Status |
| --- | --- | --- |
| v0.1 | Storage Engine: blocos, criptografia, deduplicação, SQLite, CLI, backends local e Telegram | ✅ |
| v0.2 | Unidade virtual no Windows (WinFsp), pastas, leitura parcial com cache em memória, envio em segundo plano | ✅ |
| v0.3 | Backup cifrado do índice no backend (automático, 3 snapshots) e reconstrução a partir dele | ✅ |
| v0.4 | Cache em disco (cifrado), pré-busca para streaming, FUSE no Linux | ✅ |
| v0.5 | Interface gráfica (Tauri + React) e monitor de transferências | ✅ |
| v1.0 | Múltiplos backends (S3, WebDAV), sincronização e versionamento | ✅ |
| v1.1 | Login no Telegram por QR Code, canal privado automático, bandeja, início com o sistema, macOS, pacotes para os três sistemas e interface em 9 idiomas | ✅ |
| v1.2 | Blocos cortados pelo conteúdo (FastCDC): editar um arquivo reenvia só o trecho alterado | ✅ |
| v1.3 | Envio adaptativo e limpeza de versões em lote | ✅ |
| v1.4 | ML-DSA-65 · Atualização assinada e recuperação | 🧪 |
| Próximas | Teste de montagem real no macOS, arquivos sob demanda nativos (Cloud Files no Windows, File Provider no macOS) | 🔜 |

## Testes e CI

```bash
cargo test                                                        # CLI e bibliotecas
cd crates/infinityfs-gui && npm run build && cargo test -p infinityfs-gui   # interface
```

A lógica da unidade virtual (`infinityfs-vfs/tests`) é testada sem WinFsp nem FUSE. A CI (GitHub
Actions) roda os testes e o clippy no Windows, no Linux e no macOS, compila a interface gráfica nos
três sistemas (e, no macOS, também a montagem com o macFUSE instalado) e faz uma **montagem FUSE
de verdade** no Linux (`scripts/fuse-smoke.sh`): copia, edita, renomeia e apaga arquivos pela pasta
montada, remonta e confere o conteúdo, inclusive lendo só do cache em disco, com o backend fora do
ar. No macOS a montagem não é testada de verdade, porque a extensão do macFUSE não pode ser aprovada
num servidor de CI.

Os backends S3 e WebDAV são testados contra um servidor falso embutido nos testes (que confere a
assinatura SigV4 e as regras do WebDAV) e, na CI, contra servidores reais (`rclone serve s3` e
`rclone serve webdav`). Para testar contra o seu:
`INFINITYFS_TEST_S3="https://endpoint|bucket|chave|segredo"` ou
`INFINITYFS_TEST_WEBDAV="https://servidor/pasta|usuário|senha"` e
`cargo test -p infinityfs-backends --test http_backends`.

Cada tag `v*` dispara `.github/workflows/release.yml`, que gera os pacotes de Windows (NSIS), Linux
(.deb e AppImage, compilados no Ubuntu 22.04 para rodar em distribuições mais novas) e macOS
(.dmg universal, conferindo que abre sem o macFUSE), além da CLI de cada sistema e do
`SHA256SUMS.txt`, e os anexa à release da tag.

## Licença

[MIT](LICENSE).

[grammers]: https://codeberg.org/Lonami/grammers
