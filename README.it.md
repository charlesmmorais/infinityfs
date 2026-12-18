# InfinityFS

[![CI](https://github.com/charlesmmorais/infinityfs/actions/workflows/ci.yml/badge.svg)](https://github.com/charlesmmorais/infinityfs/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/charlesmmorais/infinityfs)](https://github.com/charlesmmorais/infinityfs/releases)
[![Licenza: MIT](https://img.shields.io/badge/licenza-MIT-blue)](LICENSE)
![Windows | Linux | macOS](https://img.shields.io/badge/piattaforme-Windows%20%7C%20Linux%20%7C%20macOS-555)

[Português](README.md) · [English](README.en.md) · [Español](README.es.md) · [Français](README.fr.md) ·
**Italiano** · [Deutsch](README.de.md) · [Русский](README.ru.md) · [日本語](README.ja.md) ·
[中文](README.zh-CN.md)

File system virtuale **cifrato** e **indipendente dal provider**, scritto in Rust. I tuoi file
diventano blocchi cifrati che possono stare in una cartella o un disco esterno, su **Telegram**, in
qualsiasi **S3** (AWS, Backblaze B2, Cloudflare R2, Wasabi, MinIO…) o su un server **WebDAV**
(Nextcloud, ownCloud, NAS…), e puoi passare dall'uno all'altro quando vuoi. Il repository compare
come **unità su Windows** o **cartella su Linux e macOS**, oppure si usa dall'app desktop e dalla
riga di comando.

> [!WARNING]
> **Usa Telegram solo come secondo backup o per file che accetti di perdere.** I blocchi sono cifrati,
> quindi nessuno ne legge il contenuto, ma non c'è garanzia che restino lì: Telegram non è un servizio
> di archiviazione, non offre SLA e può limitare, bloccare o eliminare l'account (e con esso i blocchi)
> in qualsiasi momento. Per la copia principale, preferisci una cartella, un disco esterno, S3 o WebDAV.

## Funzionalità

- **Cifratura end-to-end**: AES-256-GCM con chiave derivata dalla tua passphrase (scrypt). Il
  provider vede solo blocchi opachi con nomi casuali.
- **Quattro backend**, con **migrazione** tra di essi senza decifrare nulla: cartella locale/disco
  esterno, Telegram (canale privato creato automaticamente), S3 e WebDAV.
- **Deduplicazione e compressione**: i blocchi vengono tagliati in base al contenuto (FastCDC), quindi modificare un file grande ricarica solo la parte cambiata; i blocchi ripetuti vengono caricati una sola volta; zstd prima
- **[Caricamenti adattivi e pulizia delle versioni in blocco](docs/uploads.md)** · [v1.3.0](CHANGELOG.md)
- **[Aggiornamenti firmati e ripristino](docs/updates.md)** · ML-DSA-65 · Installa manualmente la prima versione 1.4. In **Aggiornamenti** nella schermata dei repository puoi preparare automaticamente le versioni firmate dell’interfaccia.
  della cifratura.
- **Unità virtuale**: WinFsp su Windows, FUSE su Linux, macFUSE su macOS. Scrittura locale immediata
  e caricamento in background, ripreso se il programma si chiude in modo anomalo.
- **Lettura su richiesta** con cache in memoria, cache su disco (cifrata) e lettura anticipata per
  i video.
- **Versioni e cestino**: i file sostituiti o eliminati restano recuperabili.
- **Sincronizzazione di cartelle** in entrambe le direzioni, con gestione dei conflitti.
- **Disaster recovery**: anche l'indice viene salvato, cifrato, sul backend; con il backend e la
  passphrase ricostruisci tutto su un altro computer.
- **App desktop** (Tauri + React) con esplora file, monitor dei trasferimenti, area di notifica e
  avvio automatico; **CLI** completa.
- **Pacchetti pronti** per Windows, Linux e macOS (Intel e Apple Silicon).

## Avvio rapido

**App desktop**: scarica il pacchetto per il tuo sistema dalle
[release](https://github.com/charlesmmorais/infinityfs/releases) (vedi [Installazione](#installazione)),
apri **InfinityFS**, fai clic su **Nuovo repository**, scegli dove salvare i blocchi e imposta la
passphrase. Poi basta trascinare i file nella finestra o fare clic su **Monta**.

**Riga di comando**:

```bash
infinityfs init --backend local --path /mnt/disco-esterno/blocchi   # crea il repository (chiede la passphrase)
infinityfs put ~/Documenti --dest /docs                             # carica una cartella
infinityfs ls /docs                                                 # elenca
infinityfs get /docs/Documenti ~/Ripristinato                       # scarica
infinityfs mount ~/InfinityFS                                       # monta come cartella (T: su Windows)
```

> Per ora i messaggi della riga di comando sono in portoghese; l'app desktop segue la lingua del
> sistema.

## Perché non usare semplicemente un "disco illimitato su Telegram"?

- **I tuoi dati vengono cifrati prima di lasciare il computer.** Né il provider né chi entra
  nell'account può leggere il contenuto, e i nomi dei blocchi sono HMAC, quindi non si può nemmeno
  scoprire se conservi un file noto.
- **Integrità verificata**: ogni blocco è autenticato (GCM) e controllato con SHA-256; sostituire o
  corrompere un blocco viene rilevato.
- **Provider intercambiabile**: il motore conosce solo il trait `StorageBackend`. Se Telegram cambia
  le regole, `migrate` copia tutto in un bucket S3, una cartella WebDAV o un disco.
- **Niente va perso per errore**: i file sostituiti o eliminati diventano versioni precedenti.
- **Open source**: nessun eseguibile di terze parti con accesso al tuo account.

## Architettura

### Panoramica

```mermaid
flowchart TB
    subgraph Interfacce
        GUI["infinityfs-gui<br/>Tauri + React"]
        CLI["infinityfs-cli<br/>binario infinityfs"]
    end
    APP["infinityfs-app<br/>repository, montaggio, backup periodico,<br/>migrazione, sincronizzazione"]
    VFS["infinityfs-vfs<br/>Vfs portabile + adattatori"]
    CORE["infinityfs-core<br/>motore: codec, chiavi, indice SQLite,<br/>cache, versioni, backup dell'indice"]
    BACK["infinityfs-backends<br/>trait StorageBackend"]
    OS["WinFsp · FUSE · macFUSE"]
    STORE[("Cartella/disco · Telegram · S3 · WebDAV")]

    GUI --> APP
    CLI --> APP
    APP --> VFS
    APP --> CORE
    APP --> BACK
    VFS --> CORE
    VFS --> OS
    CORE -->|blocchi cifrati| BACK
    BACK --> STORE
```

| Crate | Responsabilità |
| --- | --- |
| `infinityfs-core` | Motore: codec (zstd + AES-GCM), chiavi (scrypt), indice SQLite con cartelle, deduplicazione, cache in memoria e su disco, versioni, verifica, GC, backup dell'indice, blocco del repository |
| `infinityfs-backends` | `LocalBackend` (cartella/disco/NAS), `TelegramBackend` (MTProto tramite [grammers]), `S3Backend` (firma SigV4 propria) e `WebDavBackend` (reqwest + rustls) |
| `infinityfs-vfs` | Livello portabile `Vfs` (percorsi, lettura casuale, scrittura tramite file di appoggio, coda di caricamento), testabile senza il sistema operativo, e gli adattatori `winfsp_fs` (Windows) e `fuse_fs` (Linux e macOS) |
| `infinityfs-app` | Logica condivisa da CLI e app: creare/aprire repository, scegliere il backend, cache, montaggio, backup periodico, migrazione e sincronizzazione |
| `infinityfs-cli` | Binario `infinityfs` (clap) |
| `infinityfs-gui` | App desktop: backend Tauri in `src-tauri/` (comandi che chiamano `infinityfs-app`), frontend React + TypeScript in `src/` |
| `infinityfs-macfuse` | Ponte verso `fuser` con la libfuse di macFUSE (solo con la feature `macfuse` su macOS) |

### Percorso dei dati

```mermaid
flowchart LR
    F["file"] --> C["blocchi da 2 a 32 MiB<br/>(taglio per contenuto)"]
    C --> H["SHA-256"]
    H -->|già nell'indice| D["solo riferimento<br/>(deduplicazione)"]
    H -->|nuovo| Z["zstd"] --> E["AES-256-GCM"] --> B[("backend")]
    H --> I[("indice SQLite<br/>file → blocchi")]
```

I blocchi vengono tagliati in base al contenuto (**FastCDC**): il punto di taglio dipende solo
dagli ultimi 64 byte letti, quindi inserire o eliminare dati a metà di un file cambia solo i blocchi
di quella zona, e gli altri restano identici e vengono deduplicati. Con il valore predefinito di
32 MiB (`init --chunk-mib`), i blocchi vanno da 2 a 32 MiB, circa 8 MiB in media. I repository creati
con versioni precedenti mantengono blocchi fissi da 32 MiB, e anche `init --fixed-chunks` ne crea uno
così.

![Ricaricare un file da 114 MiB modificato in due punti: 114,4 MiB con blocchi fissi, 18,1 MiB con FastCDC](docs/img/fastcdc-benchmark.png)

Il motore adatta i caricamenti alla latenza. I limiti predefiniti sono 4 per S3 e WebDAV, 2 per il disco locale e 1 per Telegram. Imposta `INFINITYFS_UPLOAD_PARALLEL=1` prima dell’avvio per inviare un blocco alla volta. [Configurazione e benchmark (portoghese)](docs/uploads.md)

Ogni blocco sul backend ha il formato `"IFS1" | flags | nonce(12) | ciphertext+tag`. Il nome remoto
è `HMAC-SHA256(sottochiave, SHA-256 del contenuto)`, e quel nome è anche l'AAD di GCM: sostituire un
blocco con un altro presso il provider fa fallire la decifratura. Su Telegram ogni blocco è un
documento (fino a 2000 MiB) in una chat; su S3 e WebDAV, un oggetto; sul backend locale, un file.

### Chiavi e cifratura

```mermaid
flowchart LR
    P["passphrase"] --> S["scrypt<br/>N=2^15, r=8, p=1<br/>salt di 16 byte"]
    S --> K["chiave principale<br/>256 bit"]
    K --> A["AES-256-GCM<br/>contenuto dei blocchi<br/>e snapshot dell'indice"]
    K --> M["HMAC-SHA256<br/>sottochiave dei nomi"]
    K --> V["verificatore<br/>rileva una passphrase errata"]
```

La chiave principale non viene mai scritta: viene derivata dalla passphrase a ogni apertura e
cancellata dalla memoria quando non serve più. Il verificatore (un testo noto, cifrato) permette di
rifiutare una passphrase errata prima di toccare qualsiasi blocco. I repository possono essere
creati senza cifratura (per backup locali); in tal caso i nomi sono lo SHA-256 in chiaro.

**Che cosa vede ciascuna parte:**

| | Contenuto | Nomi e cartelle | Dimensioni | Salt e parametri |
| --- | --- | --- | --- | --- |
| Provider (Telegram, S3, WebDAV…) | no | no | approssimative (blocchi) | sì (intestazione del manifest) |
| Cache su disco (`<repo>/cache`) | no (blocchi cifrati) | no | sì | no |
| Indice locale (`index.db`) e `staging/` | file in modifica | sì | sì | sì |

### Indice

L'indice è un database SQLite in `<repo>/index.db` con le tabelle `chunks` (blocchi unici,
indirizzati dallo SHA-256 del contenuto, con il riferimento sul backend), `files` e `file_chunks`
(ogni file come sequenza di blocchi), `dirs` (cartelle, anche vuote), `versions` e `version_chunks`
(versioni precedenti e file eliminati), `pending_uploads` (coda di caricamento dell'unità virtuale)
e `meta` (backend, salt, verificatore, dimensione dei blocchi, compressione). I percorsi vengono
confrontati **senza distinguere maiuscole e minuscole** su tutti i sistemi.

### Scrittura tramite l'unità virtuale (write-back)

I blocchi sul backend sono immutabili e il caricamento è lento, quindi l'unità scrive prima sul
disco locale:

```mermaid
sequenceDiagram
    participant P as Programma
    participant V as Vfs
    participant S as staging/ (locale)
    participant Q as coda di caricamento
    participant B as backend
    P->>V: apre e scrive
    V->>S: copia il file alla 1ª scrittura
    P->>V: letture e scritture (velocità del disco)
    P->>V: chiude
    V->>S: diventa uno snapshot
    V->>Q: registrato in SQLite (pending_uploads)
    Note over P,V: il file mostra già la dimensione corretta
    Q->>B: cifra e carica i blocchi in background
    Q->>S: elimina lo snapshot dopo il caricamento
```

Se il programma si chiude in modo anomalo, la coda viene **ripresa** all'apertura successiva.

### Lettura: cache a due livelli e lettura anticipata

```mermaid
flowchart LR
    R["lettura"] --> M{"cache in memoria<br/>blocchi decifrati<br/>256 MiB"}
    M -->|mancante| D{"cache su disco<br/>blocchi cifrati<br/>4 GiB, LRU"}
    D -->|mancante| B[("backend")]
```

- Le letture scaricano solo i blocchi necessari; letture simultanee dello stesso blocco attendono
  un **unico** download.
- La **cache su disco** conserva i blocchi così come arrivano dal backend (**cifrati**), sopravvive
  ai riavvii e scarta le copie corrotte.
- **Lettura anticipata**: nella lettura sequenziale (video, copia, `cat`), i blocchi successivi (2
  per impostazione predefinita) vengono scaricati in parallelo. I salti (avanzare in un video) non
  generano download aggiuntivi.

### Backup dell'indice e disaster recovery

Senza l'indice, i blocchi sul backend sono solo rumore cifrato. Per questo anche l'indice va sul
backend:

- Dopo ogni comando che modifica l'indice (e ogni 5 minuti con l'unità montata) viene caricato uno
  **snapshot cifrato** del database SQLite, diviso in parti come qualsiasi file. Se non è cambiato
  nulla, non viene caricato nulla.
- Un unico oggetto con nome, il **manifest** (`ifsmanifest`), punta ai **3 snapshot più recenti**.
  Inizia con un'intestazione in chiaro con solo il necessario per derivare la chiave (salt,
  verificatore, parametri); l'elenco degli snapshot è cifrato.
- `infinityfs restore` trova il manifest, verifica la passphrase, scarica lo snapshot integro più
  recente (o il precedente, se è corrotto) e ricrea `index.db`.

### Il repository sul disco

```text
<repo>/                      predefinito: %APPDATA%\InfinityFS\default (Windows),
│                            ~/.local/share/InfinityFS/default (Linux),
│                            ~/Library/Application Support/InfinityFS/default (macOS)
├── index.db                 indice SQLite
├── staging/                 file in modifica o in attesa di caricamento
├── cache/                   cache su disco (blocchi cifrati)
├── sync/                    stato delle sincronizzazioni di cartelle
├── telegram.session         sessione di Telegram (solo con il backend Telegram)
└── repo.lock                blocco: un programma alla volta
```

## Installazione

Le [release](https://github.com/charlesmmorais/infinityfs/releases) includono pacchetti pronti:

| Sistema | App desktop | Solo riga di comando |
| --- | --- | --- |
| Windows (x64) | `InfinityFS_<versione>_windows_x64-setup.exe` | `infinityfs-cli_<versione>_windows_x64.zip` |
| Linux (x86_64) | `infinityfs_<versione>_amd64.deb` o `InfinityFS_<versione>_x86_64.AppImage` | `infinityfs-cli_<versione>_linux_x86_64.tar.gz` |
| macOS (Intel e Apple Silicon) | `InfinityFS_<versione>_macos_universal.dmg` | `infinityfs-cli_<versione>_macos_universal.tar.gz` |

Il file `SHA256SUMS.txt` di ogni release permette di verificare i download.

Per montare come unità/cartella, installa anche [WinFsp](https://winfsp.dev/rel/) (Windows), il
pacchetto `fuse3` (Linux) o [macFUSE](https://macfuse.github.io) (macOS). Senza di essi tutto il
resto funziona; solo il montaggio non è disponibile.

### macOS: aprire l'app non firmata

I pacchetti per macOS **non sono firmati né notarizzati da Apple** (serve un account sviluppatore a
pagamento), quindi Gatekeeper blocca la prima apertura. Per aprirla:

- trascina **InfinityFS** in Applicazioni, fai **clic destro › Apri** e conferma con **Apri**. Su
  macOS 15 o successivo, se l'opzione non compare, prova ad aprirla una volta e poi usa
  **Impostazioni di Sistema › Privacy e sicurezza › Apri comunque**; oppure
- rimuovi la quarantena dal Terminale:

```bash
xattr -dr com.apple.quarantine /Applications/InfinityFS.app
xattr -d com.apple.quarantine ./infinityfs      # la CLI, dopo aver estratto il .tar.gz
```

## Utilizzo

### App desktop

Apri **InfinityFS**. La schermata iniziale elenca i repository della cartella predefinita e quelli
che aggiungi con **Aggiungi esistente**. Da qui puoi:

- **creare repository** (cartella locale/disco esterno, Telegram, S3 o WebDAV, con o senza
  cifratura) e **accedere a Telegram** (tramite **codice QR** o telefono e codice, con la password
  della verifica in due passaggi) senza usare il terminale. Su Telegram, per impostazione
  predefinita i blocchi vengono salvati in un **nuovo canale privato** ("InfinityFS" o il nome che
  scegli), creato automaticamente nel tuo account;
- **aprire** un repository con la passphrase e sfogliare i file: caricare file e cartelle (pulsanti
  o **trascinandoli** nella finestra), scaricare, creare cartelle, rinominare ed eliminare;
- vedere le **versioni** di un file (doppio clic) per scaricarne o ripristinarne una, e recuperare i
  file eliminati dal **cestino**;
- **sincronizzare una cartella** del computer con una cartella del repository (puoi simulare prima);
- **montare** il repository come unità (scegliendo la lettera) o come cartella, con un clic;
- seguire il **monitor dei trasferimenti**: velocità in tempo reale (grafico degli ultimi 90 s),
  caricamenti e download con avanzamento e tempo rimanente, coda di caricamento, deduplicazione,
  hit della cache e registro degli eventi;
- restare nell'**area di notifica**: chiudere la finestra non smonta l'unità. In **Manutenzione ›
  Avvio e area di notifica** puoi **avviare con il sistema** e aprire e montare un repository
  automaticamente (la passphrase è conservata in Gestione credenziali di Windows o nel Portachiavi
  di macOS, mai in un file; su Linux, nel keyring del kernel, fino al riavvio);
- in **Manutenzione**: verificare l'integrità, regolare la conservazione delle versioni, liberare
  spazio (GC), svuotare la cache su disco e caricare il backup dell'indice.

Quando esci (**Esci** nel menu dell'area di notifica, o chiudendo la finestra con l'opzione
disattivata) con un repository aperto, l'app smonta l'unità, attende i caricamenti in sospeso (o
esce senza attendere: riprenderanno all'apertura successiva) e carica il backup dell'indice. Un
repository può essere aperto in un solo programma alla volta (l'app, `mount` o un comando che
modifica l'indice).

### Riga di comando: backend

#### Cartella locale o disco esterno

```powershell
infinityfs init --backend local --path D:\InfinityBlocks
infinityfs put C:\Users\io\Documenti --dest /backup
infinityfs ls /backup
infinityfs get /backup/Documenti C:\Ripristinato
infinityfs verify
infinityfs info
```

#### Telegram

1. Crea un `api_id` e un `api_hash` su <https://my.telegram.org> › *API development tools*.
2. Inizializza ed esegui l'accesso (una volta):

```powershell
$env:TG_API_ID = "123456"
$env:TG_API_HASH = "abcdef..."
infinityfs init --backend telegram --target new     # crea il canale privato "InfinityFS"
infinityfs login                                    # codice QR nel terminale; oppure --phone +393330000000
infinityfs put .\Progetti --dest /progetti
```

`login` mostra un **codice QR**: sul telefono, apri Telegram › Impostazioni › Dispositivi › Collega
dispositivo desktop e inquadra il codice (si rinnova da solo). Senza fotocamera, usa
`login --phone +…` per accedere con il codice inviato all'app. La verifica in due passaggi viene
richiesta in entrambi i casi.

`--target new` crea nel tuo account un **canale privato** chiamato "InfinityFS" (tu come unico
membro, senza link pubblico), al primo utilizzo dopo l'accesso; `--target "new:Foto di famiglia"`
sceglie un altro nome. L'id del canale creato viene salvato nel repository, quindi viene creato una
sola volta. Altre destinazioni: `--target me` (*Messaggi salvati*), `--target @canale` o l'id di un
canale/gruppo esistente:

```powershell
infinityfs telegram-chats                          # elenca canali e gruppi, con l'id di ciascuno
infinityfs migrate --backend telegram --target=-1001234567890
infinityfs migrate --backend telegram --target new # sposta in un nuovo canale privato
```

Anche i canali pubblici (`@nome`) funzionano, ma chiunque trovi il nome vede e scarica i blocchi
(cifrati).

#### S3 (AWS, Backblaze B2, Cloudflare R2, Wasabi, MinIO…)

Crea un bucket e una chiave di accesso limitata a quel bucket nella console del provider:

```powershell
$env:AWS_ACCESS_KEY_ID = "..."
$env:AWS_SECRET_ACCESS_KEY = "..."
infinityfs init --backend s3 --bucket mio-bucket --region eu-south-1                    # AWS
infinityfs init --backend s3 --bucket mio-bucket --endpoint https://s3.us-west-004.backblazeb2.com --region us-west-004
infinityfs init --backend s3 --bucket mio-bucket --endpoint https://<account>.r2.cloudflarestorage.com --region auto
infinityfs init --backend s3 --bucket mio-bucket --endpoint http://nas.local:9000       # MinIO
```

`--prefix cartella` mette tutto in una cartella del bucket (più repository nello stesso bucket). Con
`--endpoint`, il bucket va nel percorso dell'URL (`server/bucket`), che funziona con tutti i servizi
compatibili; `--virtual-hosted` usa `bucket.server`. Senza `--secret-key`, la chiave viene
richiesta.

#### WebDAV (Nextcloud, ownCloud, Synology/QNAP, Koofr…)

```powershell
infinityfs init --backend webdav --url https://cloud.esempio.it/remote.php/dav/files/ana/InfinityFS --user ana
```

La password viene richiesta (o `INFINITYFS_WEBDAV_PASSWORD`); su Nextcloud è meglio una **password
per app** (Impostazioni › Sicurezza). La cartella e quelle superiori vengono create se non esistono.

Su S3 e WebDAV, `init` (e `migrate`) scrive, legge ed elimina un oggetto di prova prima di
continuare, per fallire subito se la chiave, la password o i permessi sono sbagliati. Le credenziali
restano nell'indice locale (come la sessione di Telegram) e **non finiscono nel backup dell'indice**:
in un `restore`, indicale di nuovo.

### Versioni e cestino

Quando un file viene **sostituito** (con `put`, dall'unità montata, dalla sincronizzazione…) o
**eliminato**, la versione precedente viene conservata. Poiché i blocchi sono indirizzati dal
contenuto, costa solo i blocchi cambiati. Per impostazione predefinita restano le **10 versioni** più
recenti di ogni file (`--keep 0` disattiva), eventualmente solo quelle degli ultimi *N* giorni. I
file vuoti e le riscritture con lo stesso contenuto non creano versioni. La cronologia segue le
cartelle rinominate; quella di un file rinominato da solo resta al vecchio percorso (editor come Word
salvano rinominando l'originale).

```powershell
infinityfs versions list /docs/contratto.docx       # versioni precedenti, con id
infinityfs versions get 42 C:\Temp\                  # scarica la versione 42
infinityfs versions restore 42                       # riporta il file a quella versione (l'attuale diventa versione)
infinityfs versions restore 42 --to "/docs/contratto (vecchio).docx"
infinityfs trash                                     # file eliminati recuperabili
infinityfs versions policy --keep 20 --max-days 90   # conservazione
infinityfs trash --empty; infinityfs gc              # elimina definitivamente e libera spazio
```

**Nell'app**, il pulsante **Cestino** si trova nella barra sopra l'elenco dei file, accanto a
**Versioni**. Mostra i file eliminati dalla cartella corrente (spunta **Tutto il repository** per
vederli tutti); selezionali e fai clic su **Recupera**, oppure su **Elimina definitivamente**. **Da riga
di comando**, `infinityfs trash` elenca i file eliminati con il loro id, e
`infinityfs versions restore <id>` ne recupera uno.

Eliminare sull'unità o nella cartella montata funziona allo stesso modo: il file va nel cestino di
InfinityFS, non nel Cestino di Windows, macOS o Linux. Su Windows, Esplora file può avvisare che
l'eliminazione è definitiva, ma il file resta recuperabile dal cestino di InfinityFS finché la
conservazione lo consente.

### Sincronizzare cartelle

```powershell
infinityfs sync C:\Users\io\Documenti /Documenti              # in entrambe le direzioni
infinityfs sync C:\Users\io\Documenti /Documenti --dry-run    # mostra solo cosa farebbe
infinityfs sync D:\Foto /Foto --mode push --delete            # mirror: comanda il computer
infinityfs sync C:\Lavoro /Lavoro --every 300                 # ripete ogni 5 min fino a Ctrl+C
```

La sincronizzazione confronta i due lati con lo stato dell'ultima esecuzione (in `<repo>/sync/`):

- **`two-way`** (predefinito): le modifiche di ciascun lato vanno all'altro, eliminazioni comprese.
  Se lo stesso file è cambiato da entrambe le parti, non si perde nulla: la copia locale diventa
  `nome (conflito AAAA-MM-GG HHMM).ext` ed entrambe le versioni finiscono su entrambi i lati.
- **`push`** / **`pull`**: comanda un lato; con `--delete`, la destinazione diventa il mirror
  dell'origine.

I file locali vengono riletti solo se sono cambiate dimensione o data. Ciò che la sincronizzazione
sostituisce o elimina nel repository resta recuperabile nelle versioni e nel cestino. Su un altro
computer, lo stesso comando scarica tutto e continua a sincronizzare: il repository funziona come
una cartella nel cloud, cifrata.

### Cambiare destinazione (migrazione)

`migrate` sposta il repository in un'altra destinazione (un'altra chat di Telegram, un'altra
cartella o un altro backend), copiando i blocchi così come sono (cifrati; non serve decifrare
nulla):

```powershell
infinityfs migrate --backend telegram --target=-1001234567890   # Messaggi salvati → canale privato
infinityfs migrate --backend local --path E:\InfinityBlocks       # Telegram → disco esterno
infinityfs migrate --backend s3 --bucket mio-bucket --endpoint https://s3.us-west-004.backblazeb2.com --region us-west-004
infinityfs migrate --backend telegram --api-id 123456 --target=-100…  # cartella → Telegram (prima `login --api-id …`)
```

- Tra chat di Telegram i blocchi vengono **inoltrati** a gruppi di 100, senza scaricarli né
  ricaricarli.
- L'indice passa alla nuova destinazione solo alla fine. Se la migrazione si interrompe, ripeti il
  comando: riprende da dove si era fermata, e nel frattempo il repository continua a funzionare
  sulla vecchia destinazione.
- Alla fine viene caricato un nuovo backup dell'indice nella nuova destinazione (`restore` inizia a
  usarlo).
- `--delete-old` elimina dalla vecchia destinazione i blocchi e i backup dell'indice quando tutto è
  andato a buon fine.

Nell'app desktop: pulsante **Cambia destinazione…** nella scheda del repository.

### Montaggio

#### Windows (WinFsp)

1. Installa WinFsp: <https://winfsp.dev/rel/> (oppure `winget install WinFsp.WinFsp`).
2. Monta con `infinityfs mount T:` (o con il pulsante **Monta** dell'app).

L'unità compare in Esplora file con 1 PB di capacità dichiarata. Copia, apri, modifica, rinomina ed
elimina i file normalmente. **Ctrl+C** smonta e attende la fine dei caricamenti in sospeso.

#### Linux (FUSE)

```bash
sudo apt install fuse3
mkdir -p ~/InfinityFS
infinityfs mount ~/InfinityFS
```

Funziona con qualsiasi programma (file manager, `cp`, `rsync`, lettori video). **Ctrl+C** (o
`kill`/SIGTERM, comodo con systemd) smonta e attende i caricamenti. `--allow-other` dà accesso ad
altri utenti (richiede `user_allow_other` in `/etc/fuse.conf`).

#### macOS (macFUSE)

macOS non ha un FUSE nativo. Il montaggio usa [macFUSE](https://macfuse.github.io), che è
**facoltativo**: i pacchetti delle release collegano libfuse in modo debole, quindi si aprono
normalmente senza macFUSE e solo **Monta** (o `infinityfs mount`) chiede di installarlo.

1. Installa macFUSE: `brew install --cask macfuse` (o il programma di installazione dal sito).
2. Consenti l'estensione di sistema in **Impostazioni di Sistema › Privacy e sicurezza** e riavvia.
   Su **Apple Silicon**, prima occorre attivare la **sicurezza ridotta** in Recovery (spegni il Mac,
   tieni premuto il tasto di accensione › Opzioni › Utility Sicurezza Avvio › *Sicurezza ridotta* ›
   *Consenti all'utente la gestione delle estensioni del kernel*). Le versioni recenti di macFUSE su
   macOS 15.4+ offrono anche una modalità senza estensione del kernel (FSKit); vedi la sua
   documentazione.
3. Monta dall'app (**Monta**) o con `infinityfs mount ~/InfinityFS`.

La cartella compare nel Finder come **InfinityFS**, senza i file `._*` del Finder (`noappledouble`).

**FUSE-T** ([fuse-t.org](https://www.fuse-t.org)) è un'alternativa senza estensione del kernel (usa
un server NFS locale) compatibile con l'API di libfuse. `fuser` cerca libfuse tramite `pkg-config`
con il nome `fuse`, e FUSE-T installa `fuse-t.pc`: servirebbe un `fuse.pc` che punti a `libfuse-t`
in `PKG_CONFIG_PATH`. **Non testato.**

#### Differenze rispetto a un disco normale

- I nomi **non distinguono maiuscole e minuscole** su nessun sistema (l'indice è lo stesso).
- Permessi (NTFS o Unix), proprietario, collegamenti e date impostate a mano non vengono salvati: su
  Linux e macOS tutto appare dell'utente che ha montato (`644`/`755`).
- Modificare un file grande richiede altrettanto spazio libero locale finché non viene caricato.
- Mentre l'unità è montata, il repository è bloccato per i comandi che modificano l'indice (`put`,
  `rm`, `mv`, `mkdir`, `gc`, `backup`, `restore`); `ls`, `get`, `info` e `verify` continuano a
  funzionare.

#### Opzioni di cache del montaggio

| Opzione | Predefinito | Che cosa fa |
| --- | --- | --- |
| `--cache-mib` | 256 | Cache in memoria dei blocchi decifrati |
| `--disk-cache-mib` | 4096 | Cache su disco dei blocchi cifrati (`0` la disattiva) |
| `--readahead` | 2 | Blocchi scaricati in anticipo nella lettura sequenziale (`0` la disattiva) |

`infinityfs cache` mostra l'uso della cache su disco; `infinityfs cache --clear` la svuota.

### Ripristinare su un altro computer

Servono solo il backend e la passphrase:

```powershell
# Backend locale (es. un disco esterno che ora compare come E:)
infinityfs restore --backend local --path E:\InfinityBlocks

# S3 / WebDAV: le stesse opzioni di init
infinityfs restore --backend s3 --bucket mio-bucket --region eu-south-1
infinityfs restore --backend webdav --url https://cloud.esempio.it/remote.php/dav/files/ana/InfinityFS --user ana

# Telegram: il primo comando salva la configurazione; accedi e ripeti
infinityfs restore --backend telegram --api-id 123456 --target me
infinityfs login
infinityfs restore
```

Le modifiche fatte dopo l'ultimo backup non saranno nell'indice ripristinato (i loro blocchi restano
orfani sul backend e `gc` li rimuove). Esegui `infinityfs verify` dopo il ripristino.

### Riferimento dei comandi

| Comando | Che cosa fa |
| --- | --- |
| `init` | Crea il repository (backend, passphrase, dimensione dei blocchi, compressione) |
| `login [--phone +…]` | Accede a Telegram (codice QR o codice) e salva la sessione |
| `telegram-chats` | Elenca canali e gruppi (per usare un canale privato come destinazione) |
| `migrate --backend … [--delete-old]` | Cambia la destinazione dei blocchi copiando tutto (riprendibile) |
| `put <origini…> --dest /cartella` | Carica file/cartelle (i blocchi ripetuti non vengono ricaricati) |
| `get <percorso> [destinazione]` | Scarica un file o una cartella verificando l'hash |
| `ls [prefisso] [-l]` | Elenca i file |
| `mv <origine> <destinazione>` | Rinomina/sposta (solo metadati) |
| `mkdir <percorso>` | Crea una cartella |
| `rm <percorsi…>` | Rimuove dall'indice (va nel cestino) |
| `sync <cartella> [/cartella] [--mode two-way\|push\|pull] [--delete] [--dry-run] [--every s]` | Sincronizza una cartella locale con una del repository |
| `versions list\|get\|restore\|rm\|policy` | Versioni precedenti dei file e conservazione |
| `trash [prefisso] [--empty]` | File eliminati recuperabili |
| `gc` | Elimina dal backend i blocchi non più usati da file o versioni |
| `verify [prefisso]` | Scarica e verifica tutti i blocchi |
| `info` | Statistiche e risparmio da deduplicazione/compressione |
| `mount [T: \| cartella] [opzioni di cache]` | Monta come unità Windows o cartella Linux/macOS |
| `cache [--clear]` | Mostra o svuota la cache dei blocchi su disco |
| `backup [--force]` | Carica il backup cifrato dell'indice (automatico dopo le modifiche) |
| `restore [--backend …] [--force]` | Ricostruisce l'indice dal backend |

L'opzione globale `--no-backup` disattiva il backup automatico per un comando; `--repo <cartella>`
sceglie il repository.

Variabili d'ambiente: `INFINITYFS_REPO` (cartella del repository), `INFINITYFS_PASSPHRASE` (evita la
richiesta della passphrase; attenzione sui computer condivisi), `TG_API_ID`, `TG_API_HASH`,
`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_REGION`, `INFINITYFS_WEBDAV_USER`,
`INFINITYFS_WEBDAV_PASSWORD`.

## Compilazione

Requisiti comuni: [Rust](https://rustup.rs) 1.89+. Per l'app desktop, anche
[Node.js](https://nodejs.org) 20+.

**Windows**: Visual Studio Build Tools (C++) e **libclang**, usata per generare i binding con
WinFsp. I Build Tools includono già libclang; basta indicarla:

```powershell
$env:LIBCLANG_PATH = "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\Llvm\x64\bin"
cargo build --release      # binario in target\release\infinityfs.exe
```

Il binario si apre anche senza WinFsp installato (la DLL viene caricata su richiesta); solo `mount`
ne ha bisogno.

**Linux**: un compilatore C e, per montare, il pacchetto `fuse3` (`libfuse-dev` non serve):

```bash
sudo apt install build-essential fuse3
cargo build --release      # binario in target/release/infinityfs
```

**macOS** (11 Big Sur o successivo): gli strumenti da riga di comando di Xcode
(`xcode-select --install`):

```bash
cargo build --release                       # senza montaggio; macFUSE non serve
cargo build --release --features macfuse    # con montaggio; serve macFUSE per compilare
```

Con `--features macfuse`, il binario si apre solo con macFUSE installato, a meno che libfuse sia
collegata in modo debole, come fa la release: `RUSTFLAGS="-C link-arg=-Wl,-weak-lfuse"`.

*Feature* della CLI: `telegram`, `http` (S3 e WebDAV), `mount` e, su macOS, `macfuse`. Esempio
senza l'unità virtuale (libclang non serve):
`cargo build --release -p infinityfs-cli --no-default-features --features telegram,http`.

**App desktop**: su Linux, installa prima le librerie del WebView
(`sudo apt install libwebkit2gtk-4.1-dev libxdo-dev libssl-dev librsvg2-dev`); su Windows e macOS il
WebView è già incluso nel sistema.

```bash
cd crates/infinityfs-gui
npm install
npm run tauri dev                              # sviluppo, con ricaricamento automatico
npm run tauri build                            # NSIS su Windows; .deb/AppImage su Linux
npm run tauri build -- --bundles dmg           # macOS (aggiungi --features macfuse per montare)
```

## ⚠️ Avvertenze

- **Senza la passphrase non c'è recupero.** Non esiste "password dimenticata".
- **L'indice è recuperabile dal backend fino all'ultimo backup.** Controlla quando è stato con
  `infinityfs info`. I file ancora nella coda di caricamento dell'unità virtuale esistono solo sul
  disco locale (`staging`) finché non vengono caricati.
- L'intestazione del manifest espone al provider il salt di scrypt e i parametri del repository (non
  sono segreti), oltre alla dimensione approssimativa dell'indice.
- **`telegram.session` dà accesso completo al tuo account Telegram.** Proteggi quella cartella. Per
  lo stesso motivo, su S3/WebDAV usa una chiave o una password per app **limitata** al
  bucket/cartella: resta nell'indice locale (non va nel backup dell'indice).
- Le versioni conservano il contenuto precedente dei file: eliminare un file **non** cancella i suoi
  dati finché la versione non esce dalla conservazione (o `trash --empty`) e `gc` non viene eseguito.
- L'indice locale e la cartella `staging` sono **in chiaro** sul tuo disco; i blocchi sul backend e
  nella cache su disco sono cifrati. Usa BitLocker, LUKS o FileVault se il computer è condiviso.
- Con l'apertura automatica attiva, la passphrase del repository è conservata nel portachiavi del
  sistema (Gestione credenziali di Windows o Portachiavi di macOS): chi usa il tuo account del
  computer apre il repository senza digitarla. Disattiva l'opzione sui computer condivisi.
- Telegram non offre SLA né garanzie di durabilità, e gli account possono subire limiti o blocchi.
  **Non usarlo come unica copia di qualcosa di importante.**
- L'uso deve rispettare i [Termini di servizio](https://telegram.org/tos) e i termini dell'API di
  Telegram.

## Roadmap

| Versione | Consegna | Stato |
| --- | --- | --- |
| v0.1 | Motore di archiviazione: blocchi, cifratura, deduplicazione, SQLite, CLI, backend locale e Telegram | ✅ |
| v0.2 | Unità virtuale su Windows (WinFsp), cartelle, lettura parziale con cache in memoria, caricamento in background | ✅ |
| v0.3 | Backup cifrato dell'indice sul backend (automatico, 3 snapshot) e ricostruzione a partire da esso | ✅ |
| v0.4 | Cache su disco (cifrata), lettura anticipata per lo streaming, FUSE su Linux | ✅ |
| v0.5 | App desktop (Tauri + React) e monitor dei trasferimenti | ✅ |
| v1.0 | Più backend (S3, WebDAV), sincronizzazione e versioni | ✅ |
| v1.1 | Accesso a Telegram con codice QR, canale privato automatico, area di notifica, avvio con il sistema, macOS, pacchetti per i tre sistemi e interfaccia in 9 lingue | ✅ |
| v1.2 | Blocchi tagliati in base al contenuto (FastCDC): modificare un file ricarica solo la parte cambiata | ✅ |
| v1.3 | Caricamenti adattivi e pulizia delle versioni in blocco | ✅ |
| v1.4 | ML-DSA-65 · Aggiornamenti firmati e ripristino | 🧪 |
| Prossime | Test di montaggio reale su macOS, file su richiesta nativi (Cloud Files su Windows, File Provider su macOS) | 🔜 |

## Test e CI

```bash
cargo test                                                        # CLI e librerie
cd crates/infinityfs-gui && npm run build && cargo test -p infinityfs-gui   # app desktop
```

La logica dell'unità virtuale (`infinityfs-vfs/tests`) viene testata senza WinFsp né FUSE. La CI
(GitHub Actions) esegue i test e clippy su Windows, Linux e macOS, compila l'app sui tre sistemi (e,
su macOS, anche il montaggio con macFUSE installato) ed esegue un **vero montaggio FUSE** su Linux
(`scripts/fuse-smoke.sh`): copia, modifica, rinomina ed elimina file nella cartella montata, rimonta
e verifica il contenuto, anche leggendo solo dalla cache su disco con il backend non disponibile. Su
macOS il montaggio non viene testato davvero, perché l'estensione di macFUSE non può essere
autorizzata su un server di CI.

I backend S3 e WebDAV vengono testati con un server finto integrato nei test (che verifica la firma
SigV4 e le regole di WebDAV) e, in CI, con server reali (`rclone serve s3` e `rclone serve webdav`).
Per testare con il tuo:
`INFINITYFS_TEST_S3="https://endpoint|bucket|chiave|segreto"` oppure
`INFINITYFS_TEST_WEBDAV="https://server/cartella|utente|password"` e
`cargo test -p infinityfs-backends --test http_backends`.

Ogni tag `v*` avvia `.github/workflows/release.yml`, che genera i pacchetti per Windows (NSIS), Linux
(.deb e AppImage, compilati su Ubuntu 22.04 per funzionare sulle distribuzioni più recenti) e macOS
(.dmg universale, verificando che si apra senza macFUSE), oltre alla CLI di ogni sistema e a
`SHA256SUMS.txt`, e li allega alla release del tag.

## Licenza

[MIT](LICENSE).

[grammers]: https://codeberg.org/Lonami/grammers
