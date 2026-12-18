# InfinityFS

[![CI](https://github.com/charlesmmorais/infinityfs/actions/workflows/ci.yml/badge.svg)](https://github.com/charlesmmorais/infinityfs/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/charlesmmorais/infinityfs)](https://github.com/charlesmmorais/infinityfs/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
![Windows | Linux | macOS](https://img.shields.io/badge/platforms-Windows%20%7C%20Linux%20%7C%20macOS-555)

[Português](README.md) · **English** · [Español](README.es.md) · [Français](README.fr.md) ·
[Italiano](README.it.md) · [Deutsch](README.de.md) · [Русский](README.ru.md) · [日本語](README.ja.md) ·
[中文](README.zh-CN.md)

An **encrypted**, **provider-independent** virtual file system written in Rust. Your files become
encrypted chunks that can live in a local folder or external drive, on **Telegram**, in any **S3**
(AWS, Backblaze B2, Cloudflare R2, Wasabi, MinIO…) or on a **WebDAV** server (Nextcloud, ownCloud,
NAS…), and you can move from one to another whenever you like. The repository shows up as a
**drive on Windows** or a **folder on Linux and macOS**, or is used through the desktop app and the
command line.

> [!WARNING]
> **Use Telegram only as a second backup or for files you can afford to lose.** The blocks are
> encrypted, so nobody can read the content, but there is no guarantee they will stay there: Telegram
> is not a storage service, offers no SLA and may limit, block or delete the account (and the blocks
> with it) at any time. For the main copy, prefer a folder, an external disk, S3 or WebDAV.

## Features

- **End-to-end encryption**: AES-256-GCM with a key derived from your passphrase (scrypt). The
  provider only sees opaque chunks with random-looking names.
- **Four backends**, with **migration** between them without decrypting anything: local
  folder/external drive, Telegram (private channel created automatically), S3 and WebDAV.
- **Deduplication and compression**: chunk boundaries are set by the content (FastCDC), so editing a large file re-uploads only the changed part; repeated chunks are uploaded only once; zstd before encryption.
- **[Adaptive uploads and batched version cleanup](docs/uploads.md)** · [v1.3.0](CHANGELOG.md)
- **[Signed updates and rollback](docs/updates.md)** · ML-DSA-65 · Install the first 1.4 desktop build manually. In the repository picker, open **Updates** to enable automatic staging of signed releases.
- **Virtual drive**: WinFsp on Windows, FUSE on Linux, macFUSE on macOS. Writes land on local disk
  immediately and are uploaded in the background, resumed if the program crashes.
- **On-demand reads** with a memory cache, an (encrypted) disk cache and read-ahead for video.
- **Versioning and trash**: replaced or deleted files remain recoverable.
- **Two-way folder sync**, with conflict handling.
- **Disaster recovery**: the index is also stored, encrypted, on the backend; with the backend and
  the passphrase you rebuild everything on another computer.
- **Desktop app** (Tauri + React) with file browser, transfer monitor, system tray and start at
  login; full-featured **CLI**.
- **Ready-made packages** for Windows, Linux and macOS (Intel and Apple Silicon).

## Quick start

**Desktop app**: download the package for your system from the
[releases](https://github.com/charlesmmorais/infinityfs/releases) (see [Installing](#installing)),
open **InfinityFS**, click **New repository**, choose where to store the chunks
and set the passphrase. Then just drag files into the window or click **Mount**.

**Command line**:

```bash
infinityfs init --backend local --path /mnt/external-drive/chunks   # creates the repository (asks for the passphrase)
infinityfs put ~/Documents --dest /docs                             # uploads a folder
infinityfs ls /docs                                                 # lists
infinityfs get /docs/Documents ~/Restored                           # downloads
infinityfs mount ~/InfinityFS                                       # mounts as a folder (T: on Windows)
```

> The command-line messages are in Portuguese for now; the desktop app follows your system language.

## Why not just use an "unlimited Telegram drive"?

- **Your data is encrypted before it leaves your computer.** Neither the provider nor someone who
  breaks into the account can read the content, and chunk names are HMACs, so nobody can tell
  whether you store a known file either.
- **Verified integrity**: every chunk is authenticated (GCM) and checked with SHA-256; swapping or
  corrupting a chunk is detected.
- **Pluggable provider**: the engine only knows the `StorageBackend` trait. If Telegram changes its
  rules, `migrate` copies everything to an S3 bucket, a WebDAV folder or a drive.
- **Nothing is lost by mistake**: replaced or deleted files become previous versions.
- **Open source**: no third-party executable with access to your account.

## Architecture

### Overview

```mermaid
flowchart TB
    subgraph Interfaces
        GUI["infinityfs-gui<br/>Tauri + React"]
        CLI["infinityfs-cli<br/>infinityfs binary"]
    end
    APP["infinityfs-app<br/>repositories, mounting, periodic backup,<br/>migration, sync"]
    VFS["infinityfs-vfs<br/>portable Vfs + adapters"]
    CORE["infinityfs-core<br/>engine: codec, keys, SQLite index,<br/>caches, versions, index backup"]
    BACK["infinityfs-backends<br/>StorageBackend trait"]
    OS["WinFsp · FUSE · macFUSE"]
    STORE[("Folder/drive · Telegram · S3 · WebDAV")]

    GUI --> APP
    CLI --> APP
    APP --> VFS
    APP --> CORE
    APP --> BACK
    VFS --> CORE
    VFS --> OS
    CORE -->|encrypted chunks| BACK
    BACK --> STORE
```

| Crate | Responsibility |
| --- | --- |
| `infinityfs-core` | Engine: codec (zstd + AES-GCM), keys (scrypt), SQLite index with folders, deduplication, memory and disk caches, versions, verification, GC, index backup, repository lock |
| `infinityfs-backends` | `LocalBackend` (folder/drive/NAS), `TelegramBackend` (MTProto via [grammers]), `S3Backend` (own SigV4 signing) and `WebDavBackend` (reqwest + rustls) |
| `infinityfs-vfs` | Portable `Vfs` layer (paths, random-access reads, writes through a staging file, upload queue), testable without the OS, plus the `winfsp_fs` (Windows) and `fuse_fs` (Linux and macOS) adapters |
| `infinityfs-app` | Logic shared by the CLI and the desktop app: create/open repositories, pick the backend, cache, mounting, periodic backup, migration and sync |
| `infinityfs-cli` | The `infinityfs` binary (clap) |
| `infinityfs-gui` | Desktop app: Tauri backend in `src-tauri/` (commands that call `infinityfs-app`), React + TypeScript frontend in `src/` |
| `infinityfs-macfuse` | Bridge to `fuser` with macFUSE's libfuse (only with the `macfuse` feature on macOS) |

### Data path

```mermaid
flowchart LR
    F["file"] --> C["2 to 32 MiB chunks<br/>(content-defined)"]
    C --> H["SHA-256"]
    H -->|already in the index| D["reference only<br/>(deduplication)"]
    H -->|new| Z["zstd"] --> E["AES-256-GCM"] --> B[("backend")]
    H --> I[("SQLite index<br/>file → chunks")]
```

Chunks are cut by content (**FastCDC**): a cut point depends only on the last 64 bytes read, so
inserting or deleting data in the middle of a file changes only the chunks around that spot, and the
rest stay identical and are deduplicated. With the default of 32 MiB (`init --chunk-mib`), chunks are
2 to 32 MiB, about 8 MiB on average. Repositories created by earlier versions keep fixed 32 MiB
chunks, and `init --fixed-chunks` also creates one like that.

![Re-uploading a 114 MiB file edited in two places: 114.4 MiB with fixed chunks, 18.1 MiB with FastCDC](docs/img/fastcdc-benchmark.png)

The engine adjusts concurrency to upload latency. Default limits are 4 for S3 and WebDAV, 2 for local storage and 1 for Telegram. Set `INFINITYFS_UPLOAD_PARALLEL=1` before launch for sequential uploads. [Configuration and benchmark (Portuguese)](docs/uploads.md)

Each chunk on the backend has the format `"IFS1" | flags | nonce(12) | ciphertext+tag`. The remote
name is `HMAC-SHA256(subkey, SHA-256 of the content)`, and that name is also the GCM AAD: swapping
one chunk for another at the provider makes decryption fail. On Telegram each chunk is a document
(up to 2000 MiB) in a chat; on S3 and WebDAV, an object; on the local backend, a file.

### Keys and encryption

```mermaid
flowchart LR
    P["passphrase"] --> S["scrypt<br/>N=2^15, r=8, p=1<br/>16-byte salt"]
    S --> K["master key<br/>256 bits"]
    K --> A["AES-256-GCM<br/>chunk contents<br/>and index snapshots"]
    K --> M["HMAC-SHA256<br/>name subkey"]
    K --> V["verifier<br/>detects a wrong passphrase"]
```

The master key is never written down: it is derived from the passphrase on every open and wiped
from memory when dropped. The verifier (a known text, encrypted) lets a wrong passphrase be rejected
before touching any chunk. Repositories can be created without encryption (for local backups), in
which case names are the plain SHA-256.

**What each party sees:**

| | Content | Names and folders | Sizes | Salt and parameters |
| --- | --- | --- | --- | --- |
| Provider (Telegram, S3, WebDAV…) | no | no | approximate (chunks) | yes (manifest header) |
| Disk cache (`<repo>/cache`) | no (encrypted chunks) | no | yes | no |
| Local index (`index.db`) and `staging/` | files being edited | yes | yes | yes |

### Index

The index is a SQLite database at `<repo>/index.db` with the tables `chunks` (unique chunks,
addressed by the SHA-256 of their content, with the backend reference), `files` and `file_chunks`
(each file as a sequence of chunks), `dirs` (folders, including empty ones), `versions` and
`version_chunks` (previous versions and deleted files), `pending_uploads` (the virtual drive's
upload queue) and `meta` (backend, salt, verifier, chunk size, compression). Paths are compared
**case-insensitively** on every system.

### Writing through the virtual drive (write-back)

Chunks on the backend are immutable and uploading is slow, so the drive writes to local disk first:

```mermaid
sequenceDiagram
    participant P as Program
    participant V as Vfs
    participant S as staging/ (local)
    participant Q as upload queue
    participant B as backend
    P->>V: opens and writes
    V->>S: copies the file on the 1st write
    P->>V: reads and writes (disk speed)
    P->>V: closes
    V->>S: becomes a snapshot
    V->>Q: recorded in SQLite (pending_uploads)
    Note over P,V: the file already shows the right size
    Q->>B: encrypts and uploads chunks in the background
    Q->>S: deletes the snapshot after the upload
```

If the program crashes, the queue is **resumed** on the next open.

### Reading: two-level cache and read-ahead

```mermaid
flowchart LR
    R["read"] --> M{"memory cache<br/>decrypted chunks<br/>256 MiB"}
    M -->|miss| D{"disk cache<br/>encrypted chunks<br/>4 GiB, LRU"}
    D -->|miss| B[("backend")]
```

- Reads download only the chunks they need; concurrent reads of the same chunk wait for a **single**
  download.
- The **disk cache** keeps chunks exactly as they came from the backend (**encrypted**), survives
  restarts and discards corrupted copies.
- **Read-ahead**: on sequential reads (video, copy, `cat`), the next chunks (2 by default) are
  downloaded in parallel. Jumps (seeking in a video) do not trigger extra downloads.

### Index backup and disaster recovery

Without the index, the chunks on the backend are just encrypted noise. That is why the index goes to
the backend too:

- After every command that changes the index (and every 5 minutes while the drive is mounted), an
  **encrypted snapshot** of the SQLite database is uploaded, split into parts like any file. If
  nothing changed, nothing is uploaded.
- A single named object, the **manifest** (`ifsmanifest`), points to the **3 most recent
  snapshots**. It starts with a plaintext header holding only what is needed to derive the key
  (salt, verifier, parameters); the snapshot list is encrypted.
- `infinityfs restore` finds the manifest, checks the passphrase, downloads the most recent intact
  snapshot (or the previous one, if it is corrupted) and recreates `index.db`.

### Repository on disk

```text
<repo>/                      default: %APPDATA%\InfinityFS\default (Windows),
│                            ~/.local/share/InfinityFS/default (Linux),
│                            ~/Library/Application Support/InfinityFS/default (macOS)
├── index.db                 SQLite index
├── staging/                 files being edited or waiting to be uploaded
├── cache/                   disk cache (encrypted chunks)
├── sync/                    folder sync state
├── telegram.session         Telegram session (Telegram backend only)
└── repo.lock                lock: one program at a time
```

## Installing

The [releases](https://github.com/charlesmmorais/infinityfs/releases) include ready-made packages:

| System | Desktop app | Command line only |
| --- | --- | --- |
| Windows (x64) | `InfinityFS_<version>_windows_x64-setup.exe` | `infinityfs-cli_<version>_windows_x64.zip` |
| Linux (x86_64) | `infinityfs_<version>_amd64.deb` or `InfinityFS_<version>_x86_64.AppImage` | `infinityfs-cli_<version>_linux_x86_64.tar.gz` |
| macOS (Intel and Apple Silicon) | `InfinityFS_<version>_macos_universal.dmg` | `infinityfs-cli_<version>_macos_universal.tar.gz` |

Each release's `SHA256SUMS.txt` lets you verify the downloads.

To mount as a drive/folder, also install [WinFsp](https://winfsp.dev/rel/) (Windows), the `fuse3`
package (Linux) or [macFUSE](https://macfuse.github.io) (macOS). Without them everything else works;
only mounting is unavailable.

### macOS: opening the unsigned app

The macOS packages are **not signed or notarized by Apple** (that requires a paid developer
account), so Gatekeeper blocks the first launch. To open it:

- drag **InfinityFS** to Applications, **right-click › Open** and confirm with **Open**. On macOS 15
  or later, if that option does not appear, try to open it once and then use **System Settings ›
  Privacy & Security › Open Anyway**; or
- remove the quarantine flag in Terminal:

```bash
xattr -dr com.apple.quarantine /Applications/InfinityFS.app
xattr -d com.apple.quarantine ./infinityfs      # the CLI, after extracting the .tar.gz
```

## Usage

### Desktop app

Open **InfinityFS**. The start screen lists the repositories in the default folder and the ones you
add with **Add existing**. From it you can:

- **create repositories** (local folder/external drive, Telegram, S3 or WebDAV, with or without
  encryption) and **log in to Telegram** (by **QR code** or phone and code, with the two-step
  verification password) without using the terminal. On Telegram, the default is to store the
  chunks in a **new private channel** ("InfinityFS" or a name you choose), created automatically in
  your account;
- **open** a repository with its passphrase and browse the files: upload files and folders (buttons
  or **drag and drop** into the window), download, create folders, rename and delete;
- see the **versions** of a file (double-click) to download or restore one of them, and recover
  deleted files from the **trash**;
- **sync a folder** on your computer with a folder in the repository (you can simulate first);
- **mount** the repository as a drive (choosing the letter) or as a folder, with one click;
- follow the **transfer monitor**: live speed (chart of the last 90 s), uploads and downloads with
  progress and time remaining, the upload queue, deduplication, cache hits and the event log;
- stay in the **system tray**: closing the window does not unmount the drive. Under **Maintenance ›
  Startup and tray** you can **start at login** and open and mount a repository automatically (the
  passphrase is kept in the Windows Credential Manager or the macOS Keychain, never in a file; on
  Linux, in the kernel keyring, until reboot);
- under **Maintenance**: verify integrity, adjust version retention, free space (GC), clear the disk
  cache and upload the index backup.

When quitting (**Quit** in the tray menu, or closing the window with the tray option off) with a
repository open, the app unmounts the drive, waits for pending uploads (or quits without waiting:
they resume the next time it opens) and uploads the index backup. A repository can only be open in
one program at a time (the app, `mount` or a command that changes the index).

### Command line: backends

#### Local folder or external drive

```powershell
infinityfs init --backend local --path D:\InfinityBlocks
infinityfs put C:\Users\me\Documents --dest /backup
infinityfs ls /backup
infinityfs get /backup/Documents C:\Restored
infinityfs verify
infinityfs info
```

#### Telegram

1. Create an `api_id` and `api_hash` at <https://my.telegram.org> › *API development tools*.
2. Initialize and log in (once):

```powershell
$env:TG_API_ID = "123456"
$env:TG_API_HASH = "abcdef..."
infinityfs init --backend telegram --target new     # creates the private channel "InfinityFS"
infinityfs login                                    # QR code in the terminal; or --phone +15551234567
infinityfs put .\Projects --dest /projects
```

`login` shows a **QR code**: on your phone, open Telegram › Settings › Devices › Link Desktop Device
and point the camera at it (the code refreshes itself). Without a camera, use `login --phone +…` to
sign in with the code sent to the app. Two-step verification is asked for in both cases.

`--target new` creates a **private channel** named "InfinityFS" in your account (you as the only
member, no public link), on first use after login; `--target "new:Family photos"` picks another
name. The created channel's id is saved in the repository, so it is created only once. Other
targets: `--target me` (*Saved Messages*), `--target @channel` or the id of an existing
channel/group:

```powershell
infinityfs telegram-chats                          # lists your channels and groups, with each id
infinityfs migrate --backend telegram --target=-1001234567890
infinityfs migrate --backend telegram --target new # moves to a new private channel
```

Public channels (`@name`) also work, but anyone who finds the name can see and download the
(encrypted) chunks.

#### S3 (AWS, Backblaze B2, Cloudflare R2, Wasabi, MinIO…)

Create a bucket and an access key restricted to it in the provider's console:

```powershell
$env:AWS_ACCESS_KEY_ID = "..."
$env:AWS_SECRET_ACCESS_KEY = "..."
infinityfs init --backend s3 --bucket my-bucket --region us-east-1                      # AWS
infinityfs init --backend s3 --bucket my-bucket --endpoint https://s3.us-west-004.backblazeb2.com --region us-west-004
infinityfs init --backend s3 --bucket my-bucket --endpoint https://<account>.r2.cloudflarestorage.com --region auto
infinityfs init --backend s3 --bucket my-bucket --endpoint http://nas.local:9000         # MinIO
```

`--prefix folder` keeps everything in a folder of the bucket (several repositories in one bucket).
With `--endpoint`, the bucket goes in the URL path (`server/bucket`), which works with every
compatible service; `--virtual-hosted` uses `bucket.server`. Without `--secret-key`, the key is
prompted for.

#### WebDAV (Nextcloud, ownCloud, Synology/QNAP, Koofr…)

```powershell
infinityfs init --backend webdav --url https://cloud.example.com/remote.php/dav/files/ana/InfinityFS --user ana
```

The password is prompted for (or `INFINITYFS_WEBDAV_PASSWORD`); on Nextcloud prefer an **app
password** (Settings › Security). The folder and its parents are created if they do not exist.

On S3 and WebDAV, `init` (and `migrate`) writes, reads and deletes a test object before going on, to
fail early if the key, password or permissions are wrong. Credentials are kept in the local index
(like the Telegram session) and **are not included in the index backup**: provide them again on a
`restore`.

### Versions and trash

When a file is **replaced** (by `put`, through the mounted drive, by sync…) or **deleted**, the
previous version is kept. Since chunks are content-addressed, it only costs the chunks that changed.
By default the **10 most recent versions** of each file are kept (`--keep 0` turns it off),
optionally only those from the last *N* days. Empty files and rewrites with the same content do not
create versions. History follows renamed folders; a file renamed on its own keeps its history at the
old path (editors like Word save by renaming the original).

```powershell
infinityfs versions list /docs/contract.docx        # previous versions, with id
infinityfs versions get 42 C:\Temp\                  # downloads version 42
infinityfs versions restore 42                       # reverts the file to it (the current one becomes a version)
infinityfs versions restore 42 --to "/docs/contract (old).docx"
infinityfs trash                                     # recoverable deleted files
infinityfs versions policy --keep 20 --max-days 90   # retention
infinityfs trash --empty; infinityfs gc              # deletes for good and frees the space
```

**In the app**, the **Trash** button is in the toolbar above the file list, next to **Versions**. It
shows the files deleted from the current folder (tick **Whole repository** to see all of them); select
them and click **Recover**, or **Delete permanently**. **On the command line**, `infinityfs trash` lists
the deleted files with their ids, and `infinityfs versions restore <id>` brings one back.

Deleting on the mounted drive or folder works the same way: the file goes to the InfinityFS trash, not
to the Windows Recycle Bin or the macOS or Linux trash. On Windows, Explorer may warn that the deletion
is permanent, but the file can still be recovered from the InfinityFS trash while retention allows.

### Syncing folders

```powershell
infinityfs sync C:\Users\me\Documents /Documents              # both ways
infinityfs sync C:\Users\me\Documents /Documents --dry-run    # only shows what it would do
infinityfs sync D:\Photos /Photos --mode push --delete        # mirror: the computer leads
infinityfs sync C:\Work /Work --every 300                     # repeats every 5 min until Ctrl+C
```

Sync compares both sides with the state of the last run (in `<repo>/sync/`):

- **`two-way`** (default): changes on either side go to the other, including deletions. If the same
  file changed on both sides, nothing is lost: the local copy becomes
  `name (conflito YYYY-MM-DD HHMM).ext` and both versions end up on both sides.
- **`push`** / **`pull`**: one side leads; with `--delete`, the destination becomes a mirror of the
  source.

Local files are only re-read if their size or date changed. Whatever sync replaces or deletes in the
repository stays recoverable in versions and the trash. On another computer, the same command brings
everything down and keeps syncing: the repository works as an encrypted cloud folder.

### Changing the destination (migration)

`migrate` moves the repository to another destination (another Telegram chat, another folder or
another backend), copying the chunks exactly as they are (encrypted; nothing needs decrypting):

```powershell
infinityfs migrate --backend telegram --target=-1001234567890   # Saved Messages → private channel
infinityfs migrate --backend local --path E:\InfinityBlocks       # Telegram → external drive
infinityfs migrate --backend s3 --bucket my-bucket --endpoint https://s3.us-west-004.backblazeb2.com --region us-west-004
infinityfs migrate --backend telegram --api-id 123456 --target=-100…  # folder → Telegram (run `login --api-id …` first)
```

- Between Telegram chats, chunks are **forwarded** in batches of 100, without downloading or
  re-uploading.
- The index only switches to the new destination at the end. If the migration is interrupted, run
  the command again: it picks up where it stopped, and until then the repository keeps working on
  the old destination.
- At the end, a fresh index backup is uploaded to the new destination (`restore` starts using it).
- `--delete-old` deletes the chunks and index backups from the old destination once everything
  succeeded.

In the desktop app: the **Change destination…** button on the repository card.

### Mounting

#### Windows (WinFsp)

1. Install WinFsp: <https://winfsp.dev/rel/> (or `winget install WinFsp.WinFsp`).
2. Mount with `infinityfs mount T:` (or with the app's **Mount** button).

The drive appears in Explorer with 1 PB of advertised capacity. Copy, open, edit, rename and delete
files as usual. **Ctrl+C** unmounts and waits for pending uploads to finish.

#### Linux (FUSE)

```bash
sudo apt install fuse3
mkdir -p ~/InfinityFS
infinityfs mount ~/InfinityFS
```

Works with any program (file manager, `cp`, `rsync`, video players). **Ctrl+C** (or `kill`/SIGTERM,
handy with systemd) unmounts and waits for uploads. `--allow-other` gives access to other users
(requires `user_allow_other` in `/etc/fuse.conf`).

#### macOS (macFUSE)

macOS has no native FUSE. Mounting uses [macFUSE](https://macfuse.github.io), which is **optional**:
the release packages link libfuse weakly, so they open normally without macFUSE and only **Mount**
(or `infinityfs mount`) asks you to install it.

1. Install macFUSE: `brew install --cask macfuse` (or the installer from its website).
2. Allow the system extension in **System Settings › Privacy & Security** and restart. On **Apple
   Silicon**, you first need to enable **reduced security** in Recovery (shut down the Mac, hold the
   power button › Options › Startup Security Utility › *Reduced Security* › *Allow user management of
   kernel extensions*). Recent macFUSE versions on macOS 15.4+ also offer a mode without a kernel
   extension (FSKit); see its documentation.
3. Mount from the app (**Mount**) or with `infinityfs mount ~/InfinityFS`.

The folder shows up in Finder as **InfinityFS**, without Finder's `._*` files (`noappledouble`).

**FUSE-T** ([fuse-t.org](https://www.fuse-t.org)) is an alternative without a kernel extension (it
uses a local NFS server) and compatible with the libfuse API. `fuser` looks for libfuse through
`pkg-config` under the name `fuse`, and FUSE-T installs `fuse-t.pc`: you would need a `fuse.pc`
pointing to `libfuse-t` in `PKG_CONFIG_PATH`. **Untested.**

#### Differences from a regular disk

- Names are **case-insensitive** on every system (the index is the same).
- Permissions (NTFS or Unix), owner, links and manually set dates are not stored: on Linux and macOS
  everything shows as owned by the user who mounted (`644`/`755`).
- Editing a large file needs as much free local space until it is uploaded.
- While the drive is mounted, the repository is locked for the commands that change the index
  (`put`, `rm`, `mv`, `mkdir`, `gc`, `backup`, `restore`); `ls`, `get`, `info` and `verify` keep
  working.

#### Mount cache options

| Option | Default | What it does |
| --- | --- | --- |
| `--cache-mib` | 256 | Memory cache of decrypted chunks |
| `--disk-cache-mib` | 4096 | Disk cache of encrypted chunks (`0` turns it off) |
| `--readahead` | 2 | Chunks downloaded ahead on sequential reads (`0` turns it off) |

`infinityfs cache` shows the disk cache usage; `infinityfs cache --clear` empties it.

### Recovering on another computer

All you need is the backend and the passphrase:

```powershell
# Local backend (e.g. an external drive that now shows up as E:)
infinityfs restore --backend local --path E:\InfinityBlocks

# S3 / WebDAV: the same options as init
infinityfs restore --backend s3 --bucket my-bucket --region us-east-1
infinityfs restore --backend webdav --url https://cloud.example.com/remote.php/dav/files/ana/InfinityFS --user ana

# Telegram: the first command saves the settings; log in and repeat
infinityfs restore --backend telegram --api-id 123456 --target me
infinityfs login
infinityfs restore
```

Changes made after the last backup will not be in the restored index (their chunks are left orphaned
on the backend and `gc` removes them). Run `infinityfs verify` after restoring.

### Command reference

| Command | What it does |
| --- | --- |
| `init` | Creates the repository (backend, passphrase, chunk size, compression) |
| `login [--phone +…]` | Signs in to Telegram (QR code or code) and saves the session |
| `telegram-chats` | Lists your channels and groups (to use a private channel as the destination) |
| `migrate --backend … [--delete-old]` | Changes the chunks' destination by copying everything (resumable) |
| `put <sources…> --dest /folder` | Uploads files/folders (repeated chunks are not re-uploaded) |
| `get <path> [destination]` | Downloads a file or folder, checking the hash |
| `ls [prefix] [-l]` | Lists files |
| `mv <source> <destination>` | Renames/moves (metadata only) |
| `mkdir <path>` | Creates a folder |
| `rm <paths…>` | Removes from the index (goes to the trash) |
| `sync <folder> [/folder] [--mode two-way\|push\|pull] [--delete] [--dry-run] [--every s]` | Syncs a local folder with one in the repository |
| `versions list\|get\|restore\|rm\|policy` | Previous versions of files and retention |
| `trash [prefix] [--empty]` | Recoverable deleted files |
| `gc` | Deletes from the backend the chunks no file or version uses anymore |
| `verify [prefix]` | Downloads and checks every chunk |
| `info` | Statistics and savings from deduplication/compression |
| `mount [T: \| folder] [cache options]` | Mounts as a Windows drive or a Linux/macOS folder |
| `cache [--clear]` | Shows or empties the disk chunk cache |
| `backup [--force]` | Uploads the encrypted index backup (automatic after changes) |
| `restore [--backend …] [--force]` | Rebuilds the index from the backend |

The global option `--no-backup` turns off the automatic backup for one command; `--repo <folder>`
picks the repository.

Environment variables: `INFINITYFS_REPO` (repository folder), `INFINITYFS_PASSPHRASE` (skips the
passphrase prompt; be careful on shared machines), `TG_API_ID`, `TG_API_HASH`, `AWS_ACCESS_KEY_ID`,
`AWS_SECRET_ACCESS_KEY`, `AWS_REGION`, `INFINITYFS_WEBDAV_USER`, `INFINITYFS_WEBDAV_PASSWORD`.

## Building

Common requirements: [Rust](https://rustup.rs) 1.89+. For the desktop app, also
[Node.js](https://nodejs.org) 20+.

**Windows**: Visual Studio Build Tools (C++) and **libclang**, used to generate the WinFsp bindings.
The Build Tools already ship libclang; just point to it:

```powershell
$env:LIBCLANG_PATH = "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\Llvm\x64\bin"
cargo build --release      # binary in target\release\infinityfs.exe
```

The binary opens without WinFsp installed (the DLL is loaded on demand); only `mount` needs it.

**Linux**: a C compiler and, to mount, the `fuse3` package (`libfuse-dev` is not needed):

```bash
sudo apt install build-essential fuse3
cargo build --release      # binary in target/release/infinityfs
```

**macOS** (11 Big Sur or later): the Xcode command line tools (`xcode-select --install`):

```bash
cargo build --release                       # without mounting; macFUSE not needed
cargo build --release --features macfuse    # with mounting; needs macFUSE to build
```

With `--features macfuse`, the binary only opens with macFUSE installed, unless libfuse is linked
weakly, as the release does: `RUSTFLAGS="-C link-arg=-Wl,-weak-lfuse"`.

CLI *features*: `telegram`, `http` (S3 and WebDAV), `mount` and, on macOS, `macfuse`. Example
without the virtual drive (no libclang needed):
`cargo build --release -p infinityfs-cli --no-default-features --features telegram,http`.

**Desktop app**: on Linux, first install the WebView libraries
(`sudo apt install libwebkit2gtk-4.1-dev libxdo-dev libssl-dev librsvg2-dev`); on Windows and macOS
the WebView ships with the system.

```bash
cd crates/infinityfs-gui
npm install
npm run tauri dev                              # development, with hot reload
npm run tauri build                            # NSIS on Windows; .deb/AppImage on Linux
npm run tauri build -- --bundles dmg           # macOS (add --features macfuse to mount)
```

## ⚠️ Caveats

- **Without the passphrase there is no recovery.** There is no "forgot my password".
- **The index can be recovered from the backend up to the last backup.** Check when that was with
  `infinityfs info`. Files still in the virtual drive's upload queue live only on local disk
  (`staging`) until they are uploaded.
- The manifest header exposes the scrypt salt and the repository parameters to the provider (they
  are not secrets), as well as the approximate size of the index.
- **`telegram.session` gives full access to your Telegram account.** Protect that folder. For the
  same reason, on S3/WebDAV use a key or app password **restricted** to the bucket/folder: it is
  kept in the local index (not in the index backup).
- Versions keep the previous content of files: deleting a file does **not** delete its data until
  the version leaves retention (or `trash --empty`) and `gc` runs.
- The local index and the `staging` folder are **unencrypted** on your disk; chunks on the backend
  and in the disk cache are encrypted. Use BitLocker, LUKS or FileVault if the computer is shared.
- With automatic opening on, the repository passphrase is kept in the system vault (Windows
  Credential Manager or macOS Keychain): anyone using your computer account opens the repository
  without typing it. Turn the option off on shared computers.
- Telegram offers no SLA or durability guarantee, and accounts may face limits or bans. **Do not use
  it as the only copy of anything important.**
- Use must comply with Telegram's [Terms of Service](https://telegram.org/tos) and API terms.

## Roadmap

| Version | Delivered | Status |
| --- | --- | --- |
| v0.1 | Storage engine: chunks, encryption, deduplication, SQLite, CLI, local and Telegram backends | ✅ |
| v0.2 | Windows virtual drive (WinFsp), folders, partial reads with memory cache, background upload | ✅ |
| v0.3 | Encrypted index backup on the backend (automatic, 3 snapshots) and rebuilding from it | ✅ |
| v0.4 | Disk cache (encrypted), read-ahead for streaming, FUSE on Linux | ✅ |
| v0.5 | Desktop app (Tauri + React) and transfer monitor | ✅ |
| v1.0 | Multiple backends (S3, WebDAV), sync and versioning | ✅ |
| v1.1 | Telegram login by QR code, automatic private channel, tray, start at login, macOS, packages for all three systems and an interface in 9 languages | ✅ |
| v1.2 | Content-defined chunks (FastCDC): editing a file re-uploads only the changed part | ✅ |
| v1.3 | Adaptive uploads and batched version cleanup | ✅ |
| v1.4 | ML-DSA-65 · Signed updates and rollback | 🧪 |
| Next | Real mount test on macOS, native files on demand (Cloud Files on Windows, File Provider on macOS) | 🔜 |

## Tests and CI

```bash
cargo test                                                        # CLI and libraries
cd crates/infinityfs-gui && npm run build && cargo test -p infinityfs-gui   # desktop app
```

The virtual drive logic (`infinityfs-vfs/tests`) is tested without WinFsp or FUSE. CI (GitHub
Actions) runs the tests and clippy on Windows, Linux and macOS, builds the desktop app on all three
systems (and, on macOS, mounting with macFUSE installed) and performs a **real FUSE mount** on Linux
(`scripts/fuse-smoke.sh`): it copies, edits, renames and deletes files through the mounted folder,
remounts and checks the content, including reading only from the disk cache with the backend down.
On macOS mounting is not tested for real, because the macFUSE extension cannot be approved on a CI
server.

The S3 and WebDAV backends are tested against a fake server built into the tests (which checks the
SigV4 signature and WebDAV rules) and, in CI, against real servers (`rclone serve s3` and
`rclone serve webdav`). To test against your own:
`INFINITYFS_TEST_S3="https://endpoint|bucket|key|secret"` or
`INFINITYFS_TEST_WEBDAV="https://server/folder|user|password"` and
`cargo test -p infinityfs-backends --test http_backends`.

Each `v*` tag triggers `.github/workflows/release.yml`, which builds the Windows (NSIS), Linux (.deb
and AppImage, built on Ubuntu 22.04 to run on newer distributions) and macOS (universal .dmg,
checking that it opens without macFUSE) packages, plus each system's CLI and `SHA256SUMS.txt`, and
attaches them to the tag's release.

## License

[MIT](LICENSE).

[grammers]: https://codeberg.org/Lonami/grammers
