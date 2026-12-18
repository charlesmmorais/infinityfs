# InfinityFS

[![CI](https://github.com/charlesmmorais/infinityfs/actions/workflows/ci.yml/badge.svg)](https://github.com/charlesmmorais/infinityfs/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/charlesmmorais/infinityfs)](https://github.com/charlesmmorais/infinityfs/releases)
[![Lizenz: MIT](https://img.shields.io/badge/Lizenz-MIT-blue)](LICENSE)
![Windows | Linux | macOS](https://img.shields.io/badge/Plattformen-Windows%20%7C%20Linux%20%7C%20macOS-555)

[Português](README.md) · [English](README.en.md) · [Español](README.es.md) · [Français](README.fr.md) ·
[Italiano](README.it.md) · **Deutsch** · [Русский](README.ru.md) · [日本語](README.ja.md) ·
[中文](README.zh-CN.md)

Ein **verschlüsseltes**, **anbieterunabhängiges** virtuelles Dateisystem, geschrieben in Rust. Deine
Dateien werden zu verschlüsselten Blöcken, die in einem Ordner oder auf einer externen Festplatte,
auf **Telegram**, in jedem **S3** (AWS, Backblaze B2, Cloudflare R2, Wasabi, MinIO…) oder auf einem
**WebDAV**-Server (Nextcloud, ownCloud, NAS…) liegen können, und du kannst jederzeit von einem zum
anderen wechseln. Das Repository erscheint als **Laufwerk unter Windows** oder als **Ordner unter
Linux und macOS** oder wird über die Desktop-App und die Kommandozeile genutzt.

> [!WARNING]
> **Nutze Telegram nur als zweite Sicherung oder für Dateien, deren Verlust du verkraften kannst.** Die
> Blöcke sind verschlüsselt, niemand kann den Inhalt lesen, aber es gibt keine Garantie, dass sie dort
> bleiben: Telegram ist kein Speicherdienst, bietet kein SLA und kann das Konto (und damit die Blöcke)
> jederzeit einschränken, sperren oder löschen. Für die Hauptkopie nimm besser einen Ordner, eine
> externe Festplatte, S3 oder WebDAV.

## Funktionen

- **Ende-zu-Ende-Verschlüsselung**: AES-256-GCM mit einem aus deiner Passphrase abgeleiteten
  Schlüssel (scrypt). Der Anbieter sieht nur undurchsichtige Blöcke mit zufällig wirkenden Namen.
- **Vier Backends**, mit **Migration** zwischen ihnen, ohne etwas zu entschlüsseln: lokaler
  Ordner/externe Festplatte, Telegram (privater Kanal wird automatisch angelegt), S3 und WebDAV.
- **Deduplizierung und Kompression**: Blockgrenzen richten sich nach dem Inhalt (FastCDC), daher lädt eine Änderung an einer großen Datei nur den geänderten Teil neu hoch; wiederholte Blöcke werden nur einmal hochgeladen; zstd vor der
- **[Adaptive Uploads und gebündigtes Löschen von Versionen](docs/uploads.md)** · [v1.3.0](CHANGELOG.md)
- **[Signierte Updates und Wiederherstellung](docs/updates.md)** · ML-DSA-65 · Installiere die erste Version 1.4 manuell. Unter **Updates** in der Repository-Auswahl kannst du signierte Updates für die Benutzeroberfläche automatisch vorbereiten lassen.
  Verschlüsselung.
- **Virtuelles Laufwerk**: WinFsp unter Windows, FUSE unter Linux, macFUSE unter macOS. Schreiben
  landet sofort auf der lokalen Platte, das Hochladen läuft im Hintergrund und wird nach einem
  Absturz fortgesetzt.
- **Lesen auf Abruf** mit Speicher-Cache, (verschlüsseltem) Festplatten-Cache und Vorauslesen für
  Videos.
- **Versionen und Papierkorb**: ersetzte oder gelöschte Dateien bleiben wiederherstellbar.
- **Ordnersynchronisation** in beide Richtungen, mit Konfliktbehandlung.
- **Notfallwiederherstellung**: auch der Index wird verschlüsselt im Backend gespeichert; mit Backend
  und Passphrase stellst du alles auf einem anderen Computer wieder her.
- **Desktop-App** (Tauri + React) mit Dateibrowser, Übertragungsmonitor, Infobereich und Autostart;
  vollständige **CLI**.
- **Fertige Pakete** für Windows, Linux und macOS (Intel und Apple Silicon).

## Schnellstart

**Desktop-App**: Lade das Paket für dein System aus den
[Releases](https://github.com/charlesmmorais/infinityfs/releases) herunter (siehe
[Installation](#installation)), öffne **InfinityFS**, klicke auf **Neues Repository**, wähle aus,
wo die Blöcke gespeichert werden sollen, und lege die Passphrase fest. Danach einfach Dateien ins
Fenster ziehen oder auf **Einbinden** klicken.

**Kommandozeile**:

```bash
infinityfs init --backend local --path /mnt/externe-platte/bloecke   # legt das Repository an (fragt nach der Passphrase)
infinityfs put ~/Dokumente --dest /docs                              # lädt einen Ordner hoch
infinityfs ls /docs                                                  # listet auf
infinityfs get /docs/Dokumente ~/Wiederhergestellt                   # lädt herunter
infinityfs mount ~/InfinityFS                                        # bindet als Ordner ein (T: unter Windows)
```

> Die Meldungen der Kommandozeile sind vorerst auf Portugiesisch; die Desktop-App folgt der
> Systemsprache.

## Warum nicht einfach eine „unbegrenzte Telegram-Festplatte"?

- **Deine Daten werden verschlüsselt, bevor sie den Computer verlassen.** Weder der Anbieter noch
  jemand, der in das Konto eindringt, kann den Inhalt lesen, und die Blocknamen sind HMACs, sodass
  sich nicht einmal feststellen lässt, ob du eine bekannte Datei speicherst.
- **Geprüfte Integrität**: Jeder Block wird authentifiziert (GCM) und per SHA-256 geprüft; das
  Austauschen oder Beschädigen eines Blocks wird erkannt.
- **Austauschbarer Anbieter**: Die Engine kennt nur das Trait `StorageBackend`. Ändert Telegram die
  Regeln, kopiert `migrate` alles in einen S3-Bucket, einen WebDAV-Ordner oder auf eine Festplatte.
- **Nichts geht versehentlich verloren**: Ersetzte oder gelöschte Dateien werden zu früheren
  Versionen.
- **Open Source**: kein fremdes Programm mit Zugriff auf dein Konto.

## Architektur

### Überblick

```mermaid
flowchart TB
    subgraph Oberflächen
        GUI["infinityfs-gui<br/>Tauri + React"]
        CLI["infinityfs-cli<br/>Programm infinityfs"]
    end
    APP["infinityfs-app<br/>Repositories, Einbinden, periodische Sicherung,<br/>Migration, Synchronisation"]
    VFS["infinityfs-vfs<br/>portable Vfs + Adapter"]
    CORE["infinityfs-core<br/>Engine: Codec, Schlüssel, SQLite-Index,<br/>Caches, Versionen, Index-Sicherung"]
    BACK["infinityfs-backends<br/>Trait StorageBackend"]
    OS["WinFsp · FUSE · macFUSE"]
    STORE[("Ordner/Platte · Telegram · S3 · WebDAV")]

    GUI --> APP
    CLI --> APP
    APP --> VFS
    APP --> CORE
    APP --> BACK
    VFS --> CORE
    VFS --> OS
    CORE -->|verschlüsselte Blöcke| BACK
    BACK --> STORE
```

| Crate | Aufgabe |
| --- | --- |
| `infinityfs-core` | Engine: Codec (zstd + AES-GCM), Schlüssel (scrypt), SQLite-Index mit Ordnern, Deduplizierung, Speicher- und Festplatten-Cache, Versionen, Prüfung, GC, Index-Sicherung, Repository-Sperre |
| `infinityfs-backends` | `LocalBackend` (Ordner/Platte/NAS), `TelegramBackend` (MTProto über [grammers]), `S3Backend` (eigene SigV4-Signatur) und `WebDavBackend` (reqwest + rustls) |
| `infinityfs-vfs` | Portable Schicht `Vfs` (Pfade, wahlfreies Lesen, Schreiben über eine Arbeitsdatei, Upload-Warteschlange), ohne Betriebssystem testbar, dazu die Adapter `winfsp_fs` (Windows) und `fuse_fs` (Linux und macOS) |
| `infinityfs-app` | Gemeinsame Logik von CLI und App: Repositories anlegen/öffnen, Backend wählen, Cache, Einbinden, periodische Sicherung, Migration und Synchronisation |
| `infinityfs-cli` | Programm `infinityfs` (clap) |
| `infinityfs-gui` | Desktop-App: Tauri-Backend in `src-tauri/` (Befehle, die `infinityfs-app` aufrufen), React- und TypeScript-Frontend in `src/` |
| `infinityfs-macfuse` | Brücke zu `fuser` mit der libfuse von macFUSE (nur mit der Feature `macfuse` unter macOS) |

### Datenweg

```mermaid
flowchart LR
    F["Datei"] --> C["Blöcke von 2 bis 32 MiB<br/>(inhaltsbasiert)"]
    C --> H["SHA-256"]
    H -->|schon im Index| D["nur Verweis<br/>(Deduplizierung)"]
    H -->|neu| Z["zstd"] --> E["AES-256-GCM"] --> B[("Backend")]
    H --> I[("SQLite-Index<br/>Datei → Blöcke")]
```

Blöcke werden anhand des Inhalts geschnitten (**FastCDC**): Ein Schnittpunkt hängt nur von den
zuletzt gelesenen 64 Bytes ab. Wer Daten mitten in einer Datei einfügt oder löscht, ändert daher nur
die Blöcke an dieser Stelle; die übrigen bleiben gleich und werden dedupliziert. Mit dem Standardwert
von 32 MiB (`init --chunk-mib`) sind Blöcke 2 bis 32 MiB groß, im Mittel etwa 8 MiB. Repositories aus
früheren Versionen behalten feste Blöcke von 32 MiB, und `init --fixed-chunks` legt ebenfalls ein
solches an.

![Erneutes Hochladen einer an zwei Stellen geänderten 114-MiB-Datei: 114,4 MiB mit festen Blöcken, 18,1 MiB mit FastCDC](docs/img/fastcdc-benchmark.png)

Die Anzahl paralleler Uploads richtet sich nach der Latenz. Standardmäßig sind es höchstens 4 für S3 und WebDAV, 2 für lokale Laufwerke und 1 für Telegram. Setze vor dem Start `INFINITYFS_UPLOAD_PARALLEL=1`, um Blöcke einzeln hochzuladen. [Konfiguration und Benchmark (Portugiesisch)](docs/uploads.md)

Jeder Block im Backend hat das Format `"IFS1" | flags | nonce(12) | ciphertext+tag`. Der entfernte
Name ist `HMAC-SHA256(Unterschlüssel, SHA-256 des Inhalts)`, und dieser Name ist zugleich die AAD von
GCM: Tauscht jemand beim Anbieter einen Block gegen einen anderen, schlägt die Entschlüsselung fehl.
Bei Telegram ist jeder Block ein Dokument (bis 2000 MiB) in einem Chat; bei S3 und WebDAV ein
Objekt; im lokalen Backend eine Datei.

### Schlüssel und Verschlüsselung

```mermaid
flowchart LR
    P["Passphrase"] --> S["scrypt<br/>N=2^15, r=8, p=1<br/>16-Byte-Salt"]
    S --> K["Hauptschlüssel<br/>256 Bit"]
    K --> A["AES-256-GCM<br/>Blockinhalte<br/>und Index-Snapshots"]
    K --> M["HMAC-SHA256<br/>Unterschlüssel für Namen"]
    K --> V["Prüfwert<br/>erkennt falsche Passphrase"]
```

Der Hauptschlüssel wird nie gespeichert: Er wird bei jedem Öffnen aus der Passphrase abgeleitet und
beim Verwerfen im Speicher gelöscht. Der Prüfwert (ein bekannter, verschlüsselter Text) erlaubt es,
eine falsche Passphrase abzulehnen, bevor irgendein Block angefasst wird. Repositories lassen sich
auch ohne Verschlüsselung anlegen (für lokale Sicherungen); dann sind die Namen der reine SHA-256.

**Was jede Seite sieht:**

| | Inhalt | Namen und Ordner | Größen | Salt und Parameter |
| --- | --- | --- | --- | --- |
| Anbieter (Telegram, S3, WebDAV…) | nein | nein | ungefähr (Blöcke) | ja (Kopf des Manifests) |
| Festplatten-Cache (`<repo>/cache`) | nein (verschlüsselte Blöcke) | nein | ja | nein |
| Lokaler Index (`index.db`) und `staging/` | Dateien in Bearbeitung | ja | ja | ja |

### Index

Der Index ist eine SQLite-Datenbank in `<repo>/index.db` mit den Tabellen `chunks` (eindeutige
Blöcke, adressiert über den SHA-256 ihres Inhalts, mit dem Verweis im Backend), `files` und
`file_chunks` (jede Datei als Folge von Blöcken), `dirs` (Ordner, auch leere), `versions` und
`version_chunks` (frühere Versionen und gelöschte Dateien), `pending_uploads` (Upload-Warteschlange
des virtuellen Laufwerks) und `meta` (Backend, Salt, Prüfwert, Blockgröße, Kompression). Pfade
werden auf allen Systemen **ohne Unterscheidung von Groß- und Kleinschreibung** verglichen.

### Schreiben über das virtuelle Laufwerk (Write-back)

Blöcke im Backend sind unveränderlich und das Hochladen ist langsam, deshalb schreibt das Laufwerk
zuerst auf die lokale Platte:

```mermaid
sequenceDiagram
    participant P as Programm
    participant V as Vfs
    participant S as staging/ (lokal)
    participant Q as Upload-Warteschlange
    participant B as Backend
    P->>V: öffnet und schreibt
    V->>S: kopiert die Datei beim 1. Schreiben
    P->>V: Lesen und Schreiben (Plattentempo)
    P->>V: schließt
    V->>S: wird zum Snapshot
    V->>Q: in SQLite vermerkt (pending_uploads)
    Note over P,V: die Datei zeigt schon die richtige Größe
    Q->>B: verschlüsselt und lädt die Blöcke im Hintergrund hoch
    Q->>S: löscht den Snapshot nach dem Upload
```

Stürzt das Programm ab, wird die Warteschlange beim nächsten Öffnen **fortgesetzt**.

### Lesen: zweistufiger Cache und Vorauslesen

```mermaid
flowchart LR
    R["Lesen"] --> M{"Speicher-Cache<br/>entschlüsselte Blöcke<br/>256 MiB"}
    M -->|fehlt| D{"Festplatten-Cache<br/>verschlüsselte Blöcke<br/>4 GiB, LRU"}
    D -->|fehlt| B[("Backend")]
```

- Beim Lesen werden nur die benötigten Blöcke heruntergeladen; gleichzeitige Zugriffe auf denselben
  Block warten auf **einen einzigen** Download.
- Der **Festplatten-Cache** speichert die Blöcke so, wie sie vom Backend kommen (**verschlüsselt**),
  übersteht Neustarts und verwirft beschädigte Kopien.
- **Vorauslesen**: Beim sequenziellen Lesen (Video, Kopieren, `cat`) werden die nächsten Blöcke
  (standardmäßig 2) parallel heruntergeladen. Sprünge (Spulen im Video) lösen keine zusätzlichen
  Downloads aus.

### Index-Sicherung und Notfallwiederherstellung

Ohne den Index sind die Blöcke im Backend nur verschlüsseltes Rauschen. Deshalb kommt auch der Index
ins Backend:

- Nach jedem Befehl, der den Index ändert (und alle 5 Minuten bei eingebundenem Laufwerk), wird ein
  **verschlüsselter Snapshot** der SQLite-Datenbank hochgeladen, in Teile zerlegt wie jede Datei.
  Hat sich nichts geändert, wird nichts hochgeladen.
- Ein einziges benanntes Objekt, das **Manifest** (`ifsmanifest`), verweist auf die **3 neuesten
  Snapshots**. Es beginnt mit einem Klartext-Kopf, der nur das zur Schlüsselableitung Nötige enthält
  (Salt, Prüfwert, Parameter); die Snapshot-Liste ist verschlüsselt.
- `infinityfs restore` findet das Manifest, prüft die Passphrase, lädt den neuesten intakten
  Snapshot (oder den vorherigen, falls er beschädigt ist) und erzeugt `index.db` neu.

### Das Repository auf der Platte

```text
<repo>/                      Standard: %APPDATA%\InfinityFS\default (Windows),
│                            ~/.local/share/InfinityFS/default (Linux),
│                            ~/Library/Application Support/InfinityFS/default (macOS)
├── index.db                 SQLite-Index
├── staging/                 Dateien in Bearbeitung oder wartend auf Upload
├── cache/                   Festplatten-Cache (verschlüsselte Blöcke)
├── sync/                    Zustand der Ordnersynchronisationen
├── telegram.session         Telegram-Sitzung (nur beim Telegram-Backend)
└── repo.lock                Sperre: jeweils ein Programm
```

## Installation

Die [Releases](https://github.com/charlesmmorais/infinityfs/releases) enthalten fertige Pakete:

| System | Desktop-App | Nur Kommandozeile |
| --- | --- | --- |
| Windows (x64) | `InfinityFS_<version>_windows_x64-setup.exe` | `infinityfs-cli_<version>_windows_x64.zip` |
| Linux (x86_64) | `infinityfs_<version>_amd64.deb` oder `InfinityFS_<version>_x86_64.AppImage` | `infinityfs-cli_<version>_linux_x86_64.tar.gz` |
| macOS (Intel und Apple Silicon) | `InfinityFS_<version>_macos_universal.dmg` | `infinityfs-cli_<version>_macos_universal.tar.gz` |

Mit der Datei `SHA256SUMS.txt` jedes Releases lassen sich die Downloads prüfen.

Zum Einbinden als Laufwerk/Ordner installiere zusätzlich [WinFsp](https://winfsp.dev/rel/)
(Windows), das Paket `fuse3` (Linux) oder [macFUSE](https://macfuse.github.io) (macOS). Ohne sie
funktioniert alles andere; nur das Einbinden steht nicht zur Verfügung.

### macOS: die nicht signierte App öffnen

Die macOS-Pakete sind **weder von Apple signiert noch notarisiert** (dafür ist ein kostenpflichtiges
Entwicklerkonto nötig), daher blockiert Gatekeeper den ersten Start. So öffnest du sie:

- ziehe **InfinityFS** in den Ordner Programme, wähle **Rechtsklick › Öffnen** und bestätige mit
  **Öffnen**. Unter macOS 15 oder neuer: Falls die Option nicht erscheint, versuche einmal, die App
  zu öffnen, und nutze dann **Systemeinstellungen › Datenschutz & Sicherheit › Dennoch öffnen**;
  oder
- entferne die Quarantäne im Terminal:

```bash
xattr -dr com.apple.quarantine /Applications/InfinityFS.app
xattr -d com.apple.quarantine ./infinityfs      # die CLI, nach dem Entpacken des .tar.gz
```

## Verwendung

### Desktop-App

Öffne **InfinityFS**. Der Startbildschirm listet die Repositories im Standardordner und die, die du
mit **Vorhandenes hinzufügen** ergänzt. Von dort aus kannst du:

- **Repositories anlegen** (lokaler Ordner/externe Festplatte, Telegram, S3 oder WebDAV, mit oder
  ohne Verschlüsselung) und dich **bei Telegram anmelden** (per **QR-Code** oder Telefonnummer und
  Code, mit dem Passwort der zweistufigen Bestätigung), ohne das Terminal zu benutzen. Bei Telegram
  werden die Blöcke standardmäßig in einem **neuen privaten Kanal** gespeichert („InfinityFS" oder
  ein Name deiner Wahl), der automatisch in deinem Konto angelegt wird;
- ein Repository mit der Passphrase **öffnen** und die Dateien durchsuchen: Dateien und Ordner
  hochladen (Schaltflächen oder **per Drag-and-drop** ins Fenster), herunterladen, Ordner anlegen,
  umbenennen und löschen;
- die **Versionen** einer Datei anzeigen (Doppelklick), um eine davon herunterzuladen oder
  wiederherzustellen, und gelöschte Dateien aus dem **Papierkorb** zurückholen;
- **einen Ordner** des Computers mit einem Ordner des Repositorys **synchronisieren** (vorher
  simulierbar);
- das Repository mit einem Klick als Laufwerk (mit wählbarem Buchstaben) oder als Ordner
  **einbinden**;
- den **Übertragungsmonitor** verfolgen: Geschwindigkeit in Echtzeit (Diagramm der letzten 90 s),
  Uploads und Downloads mit Fortschritt und Restzeit, Upload-Warteschlange, Deduplizierung,
  Cache-Treffer und Ereignisprotokoll;
- im **Infobereich** bleiben: Das Schließen des Fensters hängt das Laufwerk nicht aus. Unter
  **Wartung › Autostart und Infobereich** kannst du **mit dem System starten** und ein Repository
  automatisch öffnen und einbinden lassen (die Passphrase liegt in der Windows-Anmeldeinformationsverwaltung
  oder im macOS-Schlüsselbund, nie in einer Datei; unter Linux im Kernel-Keyring, bis zum
  Neustart);
- unter **Wartung**: die Integrität prüfen, die Aufbewahrung von Versionen einstellen, Speicher
  freigeben (GC), den Festplatten-Cache leeren und die Index-Sicherung hochladen.

Beim Beenden (**Beenden** im Menü des Infobereichs oder Schließen des Fensters bei deaktivierter
Option) mit geöffnetem Repository hängt die App das Laufwerk aus, wartet auf ausstehende Uploads
(oder beendet sich ohne zu warten: sie werden beim nächsten Öffnen fortgesetzt) und lädt die
Index-Sicherung hoch. Ein Repository kann jeweils nur in einem Programm geöffnet sein (der App,
`mount` oder einem Befehl, der den Index ändert).

### Kommandozeile: Backends

#### Lokaler Ordner oder externe Festplatte

```powershell
infinityfs init --backend local --path D:\InfinityBlocks
infinityfs put C:\Users\ich\Dokumente --dest /backup
infinityfs ls /backup
infinityfs get /backup/Dokumente C:\Wiederhergestellt
infinityfs verify
infinityfs info
```

#### Telegram

1. Erstelle eine `api_id` und einen `api_hash` unter <https://my.telegram.org> › *API development
   tools*.
2. Initialisieren und anmelden (einmalig):

```powershell
$env:TG_API_ID = "123456"
$env:TG_API_HASH = "abcdef..."
infinityfs init --backend telegram --target new     # legt den privaten Kanal „InfinityFS" an
infinityfs login                                    # QR-Code im Terminal; oder --phone +491510000000
infinityfs put .\Projekte --dest /projekte
```

`login` zeigt einen **QR-Code**: Öffne auf dem Handy Telegram › Einstellungen › Geräte › Desktop-Gerät
verbinden und richte die Kamera darauf (der Code erneuert sich selbst). Ohne Kamera nutze
`login --phone +…`, um dich mit dem an die App gesendeten Code anzumelden. Die zweistufige
Bestätigung wird in beiden Fällen abgefragt.

`--target new` legt in deinem Konto einen **privaten Kanal** namens „InfinityFS" an (du als
einziges Mitglied, ohne öffentlichen Link), beim ersten Gebrauch nach der Anmeldung;
`--target "new:Familienfotos"` wählt einen anderen Namen. Die ID des angelegten Kanals wird im
Repository gespeichert, er wird also nur einmal angelegt. Weitere Ziele: `--target me`
(*Gespeicherte Nachrichten*), `--target @kanal` oder die ID eines bestehenden Kanals/einer Gruppe:

```powershell
infinityfs telegram-chats                          # listet deine Kanäle und Gruppen mit ihren IDs
infinityfs migrate --backend telegram --target=-1001234567890
infinityfs migrate --backend telegram --target new # zieht in einen neuen privaten Kanal um
```

Öffentliche Kanäle (`@name`) funktionieren auch, aber jeder, der den Namen findet, sieht die
(verschlüsselten) Blöcke und kann sie herunterladen.

#### S3 (AWS, Backblaze B2, Cloudflare R2, Wasabi, MinIO…)

Lege in der Konsole des Anbieters einen Bucket und einen darauf beschränkten Zugriffsschlüssel an:

```powershell
$env:AWS_ACCESS_KEY_ID = "..."
$env:AWS_SECRET_ACCESS_KEY = "..."
infinityfs init --backend s3 --bucket mein-bucket --region eu-central-1                 # AWS
infinityfs init --backend s3 --bucket mein-bucket --endpoint https://s3.us-west-004.backblazeb2.com --region us-west-004
infinityfs init --backend s3 --bucket mein-bucket --endpoint https://<konto>.r2.cloudflarestorage.com --region auto
infinityfs init --backend s3 --bucket mein-bucket --endpoint http://nas.local:9000      # MinIO
```

`--prefix ordner` legt alles in einem Ordner des Buckets ab (mehrere Repositories in einem Bucket).
Mit `--endpoint` steht der Bucket im URL-Pfad (`server/bucket`), was bei allen kompatiblen Diensten
funktioniert; `--virtual-hosted` nutzt `bucket.server`. Ohne `--secret-key` wird der Schlüssel
abgefragt.

#### WebDAV (Nextcloud, ownCloud, Synology/QNAP, Koofr…)

```powershell
infinityfs init --backend webdav --url https://cloud.beispiel.de/remote.php/dav/files/ana/InfinityFS --user ana
```

Das Passwort wird abgefragt (oder `INFINITYFS_WEBDAV_PASSWORD`); bei Nextcloud besser ein
**App-Passwort** verwenden (Einstellungen › Sicherheit). Der Ordner und seine übergeordneten Ordner
werden angelegt, falls sie fehlen.

Bei S3 und WebDAV schreibt, liest und löscht `init` (und `migrate`) vorab ein Testobjekt, um sofort
zu scheitern, falls Schlüssel, Passwort oder Berechtigungen falsch sind. Die Zugangsdaten liegen im
lokalen Index (wie die Telegram-Sitzung) und **gehen nicht in die Index-Sicherung**: Gib sie bei
einem `restore` erneut an.

### Versionen und Papierkorb

Wird eine Datei **ersetzt** (per `put`, über das eingebundene Laufwerk, durch die Synchronisation…)
oder **gelöscht**, bleibt die vorherige Version erhalten. Da Blöcke inhaltsadressiert sind, kostet
sie nur die geänderten Blöcke. Standardmäßig bleiben die **10 neuesten Versionen** jeder Datei
erhalten (`--keep 0` schaltet das ab), optional nur die der letzten *N* Tage. Leere Dateien und
Überschreiben mit gleichem Inhalt erzeugen keine Version. Der Verlauf folgt umbenannten Ordnern; der
einer einzeln umbenannten Datei bleibt am alten Pfad (Editoren wie Word speichern, indem sie das
Original umbenennen).

```powershell
infinityfs versions list /docs/vertrag.docx         # frühere Versionen, mit ID
infinityfs versions get 42 C:\Temp\                  # lädt Version 42 herunter
infinityfs versions restore 42                       # setzt die Datei darauf zurück (die aktuelle wird zur Version)
infinityfs versions restore 42 --to "/docs/vertrag (alt).docx"
infinityfs trash                                     # wiederherstellbare gelöschte Dateien
infinityfs versions policy --keep 20 --max-days 90   # Aufbewahrung
infinityfs trash --empty; infinityfs gc              # endgültig löschen und Speicher freigeben
```

**In der App** befindet sich die Schaltfläche **Papierkorb** in der Leiste über der Dateiliste, neben
**Versionen**. Sie zeigt die gelöschten Dateien des aktuellen Ordners (mit **Ganzes Repository** alle);
Dateien auswählen und auf **Wiederherstellen** oder **Endgültig löschen** klicken. **Auf der
Kommandozeile** listet `infinityfs trash` die gelöschten Dateien mit ihrer ID auf, und
`infinityfs versions restore <id>` stellt eine wieder her.

Löschen auf dem eingebundenen Laufwerk oder Ordner funktioniert genauso: Die Datei landet im Papierkorb
von InfinityFS, nicht im Papierkorb von Windows, macOS oder Linux. Unter Windows meldet der Explorer
eventuell, dass das Löschen endgültig ist, die Datei bleibt aber im Papierkorb von InfinityFS
wiederherstellbar, solange die Aufbewahrung es erlaubt.

### Ordner synchronisieren

```powershell
infinityfs sync C:\Users\ich\Dokumente /Dokumente              # in beide Richtungen
infinityfs sync C:\Users\ich\Dokumente /Dokumente --dry-run    # zeigt nur, was passieren würde
infinityfs sync D:\Fotos /Fotos --mode push --delete           # Spiegel: der Computer gibt vor
infinityfs sync C:\Arbeit /Arbeit --every 300                  # wiederholt alle 5 min bis Strg+C
```

Die Synchronisation vergleicht beide Seiten mit dem Stand des letzten Laufs (in `<repo>/sync/`):

- **`two-way`** (Standard): Änderungen auf jeder Seite gehen auf die andere, einschließlich
  Löschungen. Hat sich dieselbe Datei auf beiden Seiten geändert, geht nichts verloren: Die lokale
  Kopie wird zu `name (conflito JJJJ-MM-TT HHMM).ext`, und beide Versionen landen auf beiden Seiten.
- **`push`** / **`pull`**: eine Seite gibt vor; mit `--delete` wird das Ziel zum Spiegel der Quelle.

Lokale Dateien werden nur neu gelesen, wenn sich Größe oder Datum geändert haben. Was die
Synchronisation im Repository ersetzt oder löscht, bleibt in Versionen und Papierkorb
wiederherstellbar. Auf einem anderen Computer holt derselbe Befehl alles herunter und synchronisiert
weiter: Das Repository funktioniert wie ein verschlüsselter Cloud-Ordner.

### Ziel wechseln (Migration)

`migrate` verschiebt das Repository an ein anderes Ziel (einen anderen Telegram-Chat, einen anderen
Ordner oder ein anderes Backend) und kopiert die Blöcke unverändert (verschlüsselt; nichts muss
entschlüsselt werden):

```powershell
infinityfs migrate --backend telegram --target=-1001234567890   # Gespeicherte Nachrichten → privater Kanal
infinityfs migrate --backend local --path E:\InfinityBlocks       # Telegram → externe Festplatte
infinityfs migrate --backend s3 --bucket mein-bucket --endpoint https://s3.us-west-004.backblazeb2.com --region us-west-004
infinityfs migrate --backend telegram --api-id 123456 --target=-100…  # Ordner → Telegram (vorher `login --api-id …`)
```

- Zwischen Telegram-Chats werden die Blöcke in Gruppen zu 100 **weitergeleitet**, ohne
  Herunterladen oder erneutes Hochladen.
- Der Index wechselt erst am Ende zum neuen Ziel. Wird die Migration unterbrochen, starte den Befehl
  erneut: Sie macht dort weiter, wo sie aufgehört hat, und bis dahin arbeitet das Repository weiter
  mit dem alten Ziel.
- Am Ende wird eine neue Index-Sicherung zum neuen Ziel hochgeladen (`restore` verwendet sie dann).
- `--delete-old` löscht die Blöcke und Index-Sicherungen am alten Ziel, sobald alles geklappt hat.

In der Desktop-App: Schaltfläche **Ziel ändern…** auf der Karte des Repositorys.

### Einbinden

#### Windows (WinFsp)

1. Installiere WinFsp: <https://winfsp.dev/rel/> (oder `winget install WinFsp.WinFsp`).
2. Binde mit `infinityfs mount T:` ein (oder mit der Schaltfläche **Einbinden** der App).

Das Laufwerk erscheint im Explorer mit 1 PB angezeigter Kapazität. Kopiere, öffne, bearbeite,
benenne um und lösche Dateien wie gewohnt. **Strg+C** hängt aus und wartet, bis ausstehende Uploads
fertig sind.

#### Linux (FUSE)

```bash
sudo apt install fuse3
mkdir -p ~/InfinityFS
infinityfs mount ~/InfinityFS
```

Funktioniert mit jedem Programm (Dateimanager, `cp`, `rsync`, Videoplayer). **Strg+C** (oder
`kill`/SIGTERM, praktisch mit systemd) hängt aus und wartet auf die Uploads. `--allow-other` gibt
anderen Benutzern Zugriff (erfordert `user_allow_other` in `/etc/fuse.conf`).

#### macOS (macFUSE)

macOS hat kein eingebautes FUSE. Das Einbinden nutzt [macFUSE](https://macfuse.github.io), das
**optional** ist: Die Release-Pakete binden libfuse schwach (weak linking), öffnen sich also auch
ohne macFUSE normal, und erst **Einbinden** (oder `infinityfs mount`) fordert zur Installation auf.

1. Installiere macFUSE: `brew install --cask macfuse` (oder den Installer von der Website).
2. Erlaube die Systemerweiterung unter **Systemeinstellungen › Datenschutz & Sicherheit** und starte
   neu. Auf **Apple Silicon** musst du vorher im Recovery die **reduzierte Sicherheit** aktivieren
   (Mac ausschalten, Ein/Aus-Taste gedrückt halten › Optionen › Startsicherheitsdienstprogramm ›
   *Reduzierte Sicherheit* › *Benutzerverwaltung von Kernel-Erweiterungen erlauben*). Aktuelle
   macFUSE-Versionen bieten unter macOS 15.4+ auch einen Modus ohne Kernel-Erweiterung (FSKit);
   siehe deren Dokumentation.
3. Binde über die App (**Einbinden**) oder mit `infinityfs mount ~/InfinityFS` ein.

Der Ordner erscheint im Finder als **InfinityFS**, ohne die `._*`-Dateien des Finders
(`noappledouble`).

**FUSE-T** ([fuse-t.org](https://www.fuse-t.org)) ist eine Alternative ohne Kernel-Erweiterung (sie
nutzt einen lokalen NFS-Server) und zur libfuse-API kompatibel. `fuser` sucht libfuse über
`pkg-config` unter dem Namen `fuse`, FUSE-T installiert aber `fuse-t.pc`: Nötig wäre eine `fuse.pc`,
die im `PKG_CONFIG_PATH` auf `libfuse-t` zeigt. **Ungetestet.**

#### Unterschiede zu einer normalen Platte

- Namen unterscheiden auf keinem System **zwischen Groß- und Kleinschreibung** (der Index ist
  derselbe).
- Berechtigungen (NTFS oder Unix), Eigentümer, Verknüpfungen und manuell gesetzte Zeitstempel werden
  nicht gespeichert: Unter Linux und macOS gehört alles dem Benutzer, der eingebunden hat
  (`644`/`755`).
- Das Bearbeiten einer großen Datei braucht bis zum Upload ebenso viel freien lokalen Speicher.
- Solange das Laufwerk eingebunden ist, ist das Repository für Befehle gesperrt, die den Index ändern
  (`put`, `rm`, `mv`, `mkdir`, `gc`, `backup`, `restore`); `ls`, `get`, `info` und `verify`
  funktionieren weiter.

#### Cache-Optionen beim Einbinden

| Option | Standard | Wirkung |
| --- | --- | --- |
| `--cache-mib` | 256 | Speicher-Cache für entschlüsselte Blöcke |
| `--disk-cache-mib` | 4096 | Festplatten-Cache für verschlüsselte Blöcke (`0` schaltet ihn ab) |
| `--readahead` | 2 | Blöcke, die beim sequenziellen Lesen vorab geladen werden (`0` schaltet es ab) |

`infinityfs cache` zeigt die Belegung des Festplatten-Caches; `infinityfs cache --clear` leert ihn.

### Wiederherstellen auf einem anderen Computer

Du brauchst nur das Backend und die Passphrase:

```powershell
# Lokales Backend (z. B. eine externe Festplatte, die jetzt als E: erscheint)
infinityfs restore --backend local --path E:\InfinityBlocks

# S3 / WebDAV: dieselben Optionen wie bei init
infinityfs restore --backend s3 --bucket mein-bucket --region eu-central-1
infinityfs restore --backend webdav --url https://cloud.beispiel.de/remote.php/dav/files/ana/InfinityFS --user ana

# Telegram: der erste Befehl speichert die Einstellungen; anmelden und wiederholen
infinityfs restore --backend telegram --api-id 123456 --target me
infinityfs login
infinityfs restore
```

Änderungen nach der letzten Sicherung fehlen im wiederhergestellten Index (ihre Blöcke bleiben
verwaist im Backend, und `gc` entfernt sie). Führe nach der Wiederherstellung `infinityfs verify` aus.

### Befehlsübersicht

| Befehl | Wirkung |
| --- | --- |
| `init` | Legt das Repository an (Backend, Passphrase, Blockgröße, Kompression) |
| `login [--phone +…]` | Meldet sich bei Telegram an (QR-Code oder Code) und speichert die Sitzung |
| `telegram-chats` | Listet deine Kanäle und Gruppen (um einen privaten Kanal als Ziel zu nutzen) |
| `migrate --backend … [--delete-old]` | Wechselt das Ziel der Blöcke und kopiert alles (fortsetzbar) |
| `put <quellen…> --dest /ordner` | Lädt Dateien/Ordner hoch (wiederholte Blöcke werden nicht erneut hochgeladen) |
| `get <pfad> [ziel]` | Lädt eine Datei oder einen Ordner herunter und prüft den Hash |
| `ls [präfix] [-l]` | Listet Dateien auf |
| `mv <quelle> <ziel>` | Benennt um/verschiebt (nur Metadaten) |
| `mkdir <pfad>` | Legt einen Ordner an |
| `rm <pfade…>` | Entfernt aus dem Index (landet im Papierkorb) |
| `sync <ordner> [/ordner] [--mode two-way\|push\|pull] [--delete] [--dry-run] [--every s]` | Synchronisiert einen lokalen Ordner mit einem im Repository |
| `versions list\|get\|restore\|rm\|policy` | Frühere Versionen von Dateien und Aufbewahrung |
| `trash [präfix] [--empty]` | Wiederherstellbare gelöschte Dateien |
| `gc` | Löscht im Backend die Blöcke, die keine Datei und keine Version mehr nutzt |
| `verify [präfix]` | Lädt alle Blöcke herunter und prüft sie |
| `info` | Statistiken und Ersparnis durch Deduplizierung/Kompression |
| `mount [T: \| ordner] [Cache-Optionen]` | Bindet als Windows-Laufwerk oder Linux/macOS-Ordner ein |
| `cache [--clear]` | Zeigt oder leert den Block-Cache auf der Platte |
| `backup [--force]` | Lädt die verschlüsselte Index-Sicherung hoch (automatisch nach Änderungen) |
| `restore [--backend …] [--force]` | Baut den Index aus dem Backend neu auf |

Die globale Option `--no-backup` schaltet die automatische Sicherung für einen Befehl ab;
`--repo <ordner>` wählt das Repository.

Umgebungsvariablen: `INFINITYFS_REPO` (Ordner des Repositorys), `INFINITYFS_PASSPHRASE` (erspart die
Passphrase-Abfrage; Vorsicht auf gemeinsam genutzten Rechnern), `TG_API_ID`, `TG_API_HASH`,
`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_REGION`, `INFINITYFS_WEBDAV_USER`,
`INFINITYFS_WEBDAV_PASSWORD`.

## Kompilieren

Gemeinsame Voraussetzungen: [Rust](https://rustup.rs) 1.89+. Für die Desktop-App zusätzlich
[Node.js](https://nodejs.org) 20+.

**Windows**: Visual Studio Build Tools (C++) und **libclang**, mit der die Anbindung an WinFsp
erzeugt wird. Die Build Tools bringen libclang bereits mit; du musst nur darauf verweisen:

```powershell
$env:LIBCLANG_PATH = "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\Llvm\x64\bin"
cargo build --release      # Programm in target\release\infinityfs.exe
```

Das Programm startet auch ohne installiertes WinFsp (die DLL wird bei Bedarf geladen); nur `mount`
benötigt es.

**Linux**: ein C-Compiler und zum Einbinden das Paket `fuse3` (`libfuse-dev` ist nicht nötig):

```bash
sudo apt install build-essential fuse3
cargo build --release      # Programm in target/release/infinityfs
```

**macOS** (11 Big Sur oder neuer): die Xcode-Befehlszeilenwerkzeuge (`xcode-select --install`):

```bash
cargo build --release                       # ohne Einbinden; macFUSE nicht nötig
cargo build --release --features macfuse    # mit Einbinden; braucht macFUSE zum Kompilieren
```

Mit `--features macfuse` startet das Programm nur mit installiertem macFUSE, außer libfuse wird
schwach gebunden, wie es das Release tut: `RUSTFLAGS="-C link-arg=-Wl,-weak-lfuse"`.

*Features* der CLI: `telegram`, `http` (S3 und WebDAV), `mount` und unter macOS `macfuse`. Beispiel
ohne virtuelles Laufwerk (braucht keine libclang):
`cargo build --release -p infinityfs-cli --no-default-features --features telegram,http`.

**Desktop-App**: Unter Linux zuerst die WebView-Bibliotheken installieren
(`sudo apt install libwebkit2gtk-4.1-dev libxdo-dev libssl-dev librsvg2-dev`); unter Windows und
macOS ist die WebView im System enthalten.

```bash
cd crates/infinityfs-gui
npm install
npm run tauri dev                              # Entwicklung, mit automatischem Neuladen
npm run tauri build                            # NSIS unter Windows; .deb/AppImage unter Linux
npm run tauri build -- --bundles dmg           # macOS (--features macfuse anhängen, um einzubinden)
```

## ⚠️ Hinweise

- **Ohne die Passphrase gibt es keine Wiederherstellung.** Es gibt kein „Passwort vergessen".
- **Der Index lässt sich bis zur letzten Sicherung aus dem Backend wiederherstellen.** Wann das war,
  zeigt `infinityfs info`. Dateien, die noch in der Upload-Warteschlange des virtuellen Laufwerks
  stehen, liegen bis zum Upload nur auf der lokalen Platte (`staging`).
- Der Kopf des Manifests verrät dem Anbieter das scrypt-Salt und die Parameter des Repositorys (das
  sind keine Geheimnisse) sowie die ungefähre Größe des Index.
- **`telegram.session` gibt vollen Zugriff auf dein Telegram-Konto.** Schütze diesen Ordner. Aus dem
  gleichen Grund solltest du bei S3/WebDAV einen auf den Bucket/Ordner **beschränkten** Schlüssel
  oder ein App-Passwort verwenden: Er liegt im lokalen Index (nicht in der Index-Sicherung).
- Versionen bewahren den früheren Inhalt von Dateien auf: Das Löschen einer Datei löscht ihre Daten
  **nicht**, bis die Version aus der Aufbewahrung fällt (oder `trash --empty`) und `gc` läuft.
- Der lokale Index und der Ordner `staging` liegen **unverschlüsselt** auf deiner Platte; die Blöcke
  im Backend und im Festplatten-Cache sind verschlüsselt. Nutze BitLocker, LUKS oder FileVault, wenn
  der Computer geteilt wird.
- Bei aktiviertem automatischem Öffnen liegt die Passphrase des Repositorys im Tresor des Systems
  (Windows-Anmeldeinformationsverwaltung oder macOS-Schlüsselbund): Wer dein Benutzerkonto nutzt,
  öffnet das Repository ohne Eingabe. Schalte die Option auf geteilten Computern ab.
- Telegram bietet weder SLA noch Haltbarkeitsgarantie, und Konten können eingeschränkt oder gesperrt
  werden. **Nutze es nicht als einzige Kopie von etwas Wichtigem.**
- Die Nutzung muss die [Nutzungsbedingungen](https://telegram.org/tos) und die API-Bedingungen von
  Telegram einhalten.

## Roadmap

| Version | Lieferung | Status |
| --- | --- | --- |
| v0.1 | Speicher-Engine: Blöcke, Verschlüsselung, Deduplizierung, SQLite, CLI, lokales und Telegram-Backend | ✅ |
| v0.2 | Virtuelles Laufwerk unter Windows (WinFsp), Ordner, teilweises Lesen mit Speicher-Cache, Upload im Hintergrund | ✅ |
| v0.3 | Verschlüsselte Index-Sicherung im Backend (automatisch, 3 Snapshots) und Wiederaufbau daraus | ✅ |
| v0.4 | Festplatten-Cache (verschlüsselt), Vorauslesen für Streaming, FUSE unter Linux | ✅ |
| v0.5 | Desktop-App (Tauri + React) und Übertragungsmonitor | ✅ |
| v1.0 | Mehrere Backends (S3, WebDAV), Synchronisation und Versionen | ✅ |
| v1.1 | Telegram-Anmeldung per QR-Code, automatischer privater Kanal, Infobereich, Autostart, macOS, Pakete für alle drei Systeme und Oberfläche in 9 Sprachen | ✅ |
| v1.2 | Inhaltsbasierte Blöcke (FastCDC): Nach einer Änderung wird nur der geänderte Teil neu hochgeladen | ✅ |
| v1.3 | Adaptive Uploads und gebündigtes Löschen von Versionen | ✅ |
| v1.4 | ML-DSA-65 · Signierte Updates und Wiederherstellung | 🧪 |
| Demnächst | Echter Einbindungstest unter macOS, native Dateien auf Abruf (Cloud Files unter Windows, File Provider unter macOS) | 🔜 |

## Tests und CI

```bash
cargo test                                                        # CLI und Bibliotheken
cd crates/infinityfs-gui && npm run build && cargo test -p infinityfs-gui   # Desktop-App
```

Die Logik des virtuellen Laufwerks (`infinityfs-vfs/tests`) wird ohne WinFsp oder FUSE getestet. Die
CI (GitHub Actions) führt Tests und clippy unter Windows, Linux und macOS aus, baut die App auf allen
drei Systemen (unter macOS auch das Einbinden mit installiertem macFUSE) und führt unter Linux ein
**echtes FUSE-Einbinden** durch (`scripts/fuse-smoke.sh`): Sie kopiert, bearbeitet, benennt um und
löscht Dateien im eingebundenen Ordner, bindet neu ein und prüft den Inhalt, auch beim Lesen nur aus
dem Festplatten-Cache bei ausgefallenem Backend. Unter macOS wird das Einbinden nicht echt getestet,
weil sich die macFUSE-Erweiterung auf einem CI-Server nicht freigeben lässt.

Die Backends S3 und WebDAV werden gegen einen in die Tests eingebauten Scheinserver getestet (der die
SigV4-Signatur und die WebDAV-Regeln prüft) und in der CI gegen echte Server (`rclone serve s3` und
`rclone serve webdav`). Zum Testen gegen deinen eigenen:
`INFINITYFS_TEST_S3="https://endpoint|bucket|schlüssel|geheimnis"` oder
`INFINITYFS_TEST_WEBDAV="https://server/ordner|benutzer|passwort"` und
`cargo test -p infinityfs-backends --test http_backends`.

Jedes Tag `v*` startet `.github/workflows/release.yml`, das die Pakete für Windows (NSIS), Linux (.deb
und AppImage, gebaut unter Ubuntu 22.04, damit sie auf neueren Distributionen laufen) und macOS
(universelles .dmg, mit Prüfung, dass es ohne macFUSE startet) sowie die CLI jedes Systems und
`SHA256SUMS.txt` erzeugt und an das Release des Tags anhängt.

## Lizenz

[MIT](LICENSE).

[grammers]: https://codeberg.org/Lonami/grammers
