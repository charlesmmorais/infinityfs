# InfinityFS

[![CI](https://github.com/charlesmmorais/infinityfs/actions/workflows/ci.yml/badge.svg)](https://github.com/charlesmmorais/infinityfs/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/charlesmmorais/infinityfs)](https://github.com/charlesmmorais/infinityfs/releases)
[![ライセンス: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
![Windows | Linux | macOS](https://img.shields.io/badge/platforms-Windows%20%7C%20Linux%20%7C%20macOS-555)

[Português](README.md) · [English](README.en.md) · [Español](README.es.md) · [Français](README.fr.md) ·
[Italiano](README.it.md) · [Deutsch](README.de.md) · [Русский](README.ru.md) · **日本語** ·
[中文](README.zh-CN.md)

Rust で書かれた、**暗号化**された**プロバイダー非依存**の仮想ファイルシステムです。
ファイルは暗号化されたブロックに変換され、フォルダーや外付けディスク、**Telegram**、任意の **S3**
(AWS、Backblaze B2、Cloudflare R2、Wasabi、MinIO…)、**WebDAV** サーバー(Nextcloud、ownCloud、NAS…)
に保存でき、いつでも別の保存先へ移行できます。リポジトリは **Windows ではドライブ**、
**Linux と macOS ではフォルダー**として見えるほか、デスクトップアプリやコマンドラインからも使えます。

> [!WARNING]
> **Telegram は 2 つ目のバックアップか、失っても構わないファイルにだけ使ってください。** ブロックは
> 暗号化されているので内容を読まれることはありませんが、残り続ける保証はありません。Telegram は
> ストレージサービスではなく、SLA もなく、いつでもアカウント(とそのブロック)を制限・停止・削除する
> 可能性があります。メインのコピーには、フォルダー、外付けディスク、S3、WebDAV を使ってください。

## 機能

- **エンドツーエンド暗号化**: パスフレーズから導出した鍵(scrypt)による AES-256-GCM。
  プロバイダーにはランダムな名前の不透明なブロックしか見えません。
- **4 種類のバックエンド**と、復号なしでの相互**移行**: ローカルフォルダー/外付けディスク、
  Telegram(非公開チャンネルを自動作成)、S3、WebDAV。
- **重複排除と圧縮**: ブロックの境界は内容で決まる (FastCDC) ため、大きなファイルを編集しても変更部分だけが再アップロードされます。重複するブロックは一度だけアップロード。暗号化の前に zstd で圧縮します。
- **[適応型アップロードとバージョンの一括削除](docs/uploads.md)** · [v1.3.0](CHANGELOG.md)
- **[署名付き更新と復元](docs/updates.md)** · ML-DSA-65 · 最初の 1.4 は手動でインストールします。リポジトリ画面の「更新」で、署名付き GUI の自動準備を有効にできます。
- **仮想ドライブ**: Windows では WinFsp、Linux では FUSE、macOS では macFUSE。書き込みはまずローカル
  ディスクに行われ、アップロードはバックグラウンドで進み、プログラムが落ちても再開されます。
- **オンデマンド読み込み**: メモリキャッシュ、(暗号化された)ディスクキャッシュ、動画向けの先読み。
- **バージョンとゴミ箱**: 置き換えたファイルや削除したファイルを復元できます。
- **フォルダー同期**: 双方向、競合の扱いも含めて対応。
- **障害からの復旧**: インデックスもバックエンドに暗号化して保存されます。バックエンドと
  パスフレーズさえあれば、別のコンピューターですべてを取り戻せます。
- **デスクトップアプリ**(Tauri + React): ファイルブラウザー、転送モニター、システムトレイ常駐、
  自動起動。完全な **CLI** も付属。
- Windows、Linux、macOS(Intel と Apple Silicon)向けの**ビルド済みパッケージ**。

## クイックスタート

**デスクトップアプリ**: [リリース](https://github.com/charlesmmorais/infinityfs/releases)から
お使いのシステム向けのパッケージをダウンロードし([インストール](#インストール)を参照)、
**InfinityFS** を開いて **新しいリポジトリ** をクリックし、ブロックの保存先を選んでパスフレーズを
設定します。あとはファイルをウィンドウにドラッグするか、**マウント** をクリックするだけです。

**コマンドライン**:

```bash
infinityfs init --backend local --path /mnt/external/blocks   # リポジトリを作成(パスフレーズを入力)
infinityfs put ~/Documents --dest /docs                       # フォルダーをアップロード
infinityfs ls /docs                                           # 一覧表示
infinityfs get /docs/Documents ~/Restored                     # ダウンロード
infinityfs mount ~/InfinityFS                                 # フォルダーとしてマウント(Windows では T:)
```

> コマンドラインのメッセージは現在ポルトガル語です。デスクトップアプリはシステムの言語に従います。

## なぜ単なる「Telegram の無制限ドライブ」ではないのか

- **データはコンピューターを出る前に暗号化されます。** プロバイダーもアカウントに侵入した人も
  中身を読めません。ブロック名は HMAC なので、既知のファイルを保存しているかどうかさえ分かりません。
- **完全性の検証**: 各ブロックは認証(GCM)され、SHA-256 でも検証されます。改ざんや破損は検出されます。
- **入れ替え可能なプロバイダー**: エンジンが知っているのは `StorageBackend` トレイトだけです。
  Telegram の規約が変わっても、`migrate` で S3 バケット、WebDAV フォルダー、ディスクへすべてコピーできます。
- **うっかり失うことはありません**: 置き換えたファイルや削除したファイルは以前のバージョンとして残ります。
- **オープンソース**: アカウントにアクセスするサードパーティのプログラムはありません。

## アーキテクチャ

### 概要

```mermaid
flowchart TB
    subgraph インターフェース
        GUI["infinityfs-gui<br/>Tauri + React"]
        CLI["infinityfs-cli<br/>infinityfs プログラム"]
    end
    APP["infinityfs-app<br/>リポジトリ、マウント、定期バックアップ、<br/>移行、同期"]
    VFS["infinityfs-vfs<br/>移植可能な Vfs + アダプター"]
    CORE["infinityfs-core<br/>エンジン: コーデック、鍵、SQLite インデックス、<br/>キャッシュ、バージョン、インデックスのバックアップ"]
    BACK["infinityfs-backends<br/>StorageBackend トレイト"]
    OS["WinFsp · FUSE · macFUSE"]
    STORE[("フォルダー/ディスク · Telegram · S3 · WebDAV")]

    GUI --> APP
    CLI --> APP
    APP --> VFS
    APP --> CORE
    APP --> BACK
    VFS --> CORE
    VFS --> OS
    CORE -->|暗号化ブロック| BACK
    BACK --> STORE
```

| クレート | 役割 |
| --- | --- |
| `infinityfs-core` | エンジン: コーデック(zstd + AES-GCM)、鍵(scrypt)、フォルダー付き SQLite インデックス、重複排除、メモリとディスクのキャッシュ、バージョン、検証、GC、インデックスのバックアップ、リポジトリのロック |
| `infinityfs-backends` | `LocalBackend`(フォルダー/ディスク/NAS)、`TelegramBackend`([grammers] による MTProto)、`S3Backend`(独自の SigV4 署名)、`WebDavBackend`(reqwest + rustls) |
| `infinityfs-vfs` | OS なしでテストできる移植可能な `Vfs` 層(パス、ランダム読み込み、ステージングへの書き込み、アップロードキュー)と、アダプター `winfsp_fs`(Windows)および `fuse_fs`(Linux と macOS) |
| `infinityfs-app` | CLI とアプリで共有するロジック: リポジトリの作成/オープン、バックエンドの選択、キャッシュ、マウント、定期バックアップ、移行、同期 |
| `infinityfs-cli` | `infinityfs` プログラム(clap) |
| `infinityfs-gui` | デスクトップアプリ: `src-tauri/` の Tauri バックエンド(`infinityfs-app` を呼び出すコマンド)と `src/` の React + TypeScript フロントエンド |
| `infinityfs-macfuse` | macFUSE の libfuse を使う `fuser` へのブリッジ(macOS で feature `macfuse` 指定時のみ) |

### データの流れ

```mermaid
flowchart LR
    F["ファイル"] --> C["2〜32 MiB のブロック<br/>(内容で分割)"]
    C --> H["SHA-256"]
    H -->|インデックスに既存| D["参照のみ<br/>(重複排除)"]
    H -->|新規| Z["zstd"] --> E["AES-256-GCM"] --> B[("バックエンド")]
    H --> I[("SQLite インデックス<br/>ファイル → ブロック")]
```

ブロックは内容で分割されます (**FastCDC**)。分割点は直前に読んだ 64 バイトだけで決まるため、ファイルの
途中にデータを挿入・削除しても変わるのはその付近のブロックだけで、残りは同一のまま重複排除されます。既定値の
32 MiB (`init --chunk-mib`) では、ブロックは 2〜32 MiB、平均約 8 MiB です。以前のバージョンで作成した
リポジトリは 32 MiB の固定ブロックのままで、`init --fixed-chunks` でも同様のリポジトリを作成できます。

![2 か所を編集した 114 MiB のファイルの再アップロード: 固定ブロックでは 114.4 MiB、FastCDC では 18.1 MiB](docs/img/fastcdc-benchmark.png)

応答時間に応じて同時送信数を調整します。既定の上限は S3 と WebDAV が 4、ローカルディスクが 2、Telegram が 1 です。順番に送信するには、起動前に `INFINITYFS_UPLOAD_PARALLEL=1` を設定してください。 [設定とベンチマーク（ポルトガル語）](docs/uploads.md)

バックエンド上の各ブロックの形式は `"IFS1" | flags | nonce(12) | ciphertext+tag` です。リモート名は
`HMAC-SHA256(サブ鍵, 内容の SHA-256)` で、この名前は GCM の AAD にもなります。プロバイダー側で
ブロックを別のものとすり替えると復号エラーになります。Telegram では各ブロックはチャットの
ドキュメント(最大 2000 MiB)、S3 と WebDAV ではオブジェクト、ローカルバックエンドではファイルです。

### 鍵と暗号化

```mermaid
flowchart LR
    P["パスフレーズ"] --> S["scrypt<br/>N=2^15, r=8, p=1<br/>16 バイトのソルト"]
    S --> K["マスター鍵<br/>256 ビット"]
    K --> A["AES-256-GCM<br/>ブロックの内容と<br/>インデックスのスナップショット"]
    K --> M["HMAC-SHA256<br/>名前用のサブ鍵"]
    K --> V["検証値<br/>誤ったパスフレーズを検出"]
```

マスター鍵がディスクに書き込まれることはありません。開くたびにパスフレーズから導出され、不要に
なるとメモリから消去されます。検証値(既知の暗号文)により、ブロックに触れることなく誤った
パスフレーズを拒否できます。暗号化なしのリポジトリも作成でき(ローカルバックアップ向け)、その場合の
名前は単純な SHA-256 です。

**誰に何が見えるか:**

| | 内容 | 名前とフォルダー | サイズ | ソルトとパラメーター |
| --- | --- | --- | --- | --- |
| プロバイダー(Telegram、S3、WebDAV…) | いいえ | いいえ | おおよそ(ブロック単位) | はい(マニフェストのヘッダー) |
| ディスクキャッシュ(`<repo>/cache`) | いいえ(暗号化ブロック) | いいえ | はい | いいえ |
| ローカルインデックス(`index.db`)と `staging/` | 編集中のファイル | はい | はい | はい |

### インデックス

インデックスは `<repo>/index.db` にある SQLite データベースで、テーブル `chunks`(内容の SHA-256 で
アドレスされる一意のブロックと、そのバックエンド上の参照)、`files` と `file_chunks`(各ファイルを
ブロックの並びとして表現)、`dirs`(空のものを含むフォルダー)、`versions` と `version_chunks`
(以前のバージョンと削除したファイル)、`pending_uploads`(仮想ドライブのアップロードキュー)、
`meta`(バックエンド、ソルト、検証値、ブロックサイズ、圧縮)を持ちます。パスはすべてのシステムで
**大文字と小文字を区別せず**に比較されます。

### 仮想ドライブでの書き込み(write-back)

バックエンドのブロックは不変で、アップロードには時間がかかるため、ドライブはまずローカルディスクに
書き込みます:

```mermaid
sequenceDiagram
    participant P as プログラム
    participant V as Vfs
    participant S as staging/(ローカル)
    participant Q as アップロードキュー
    participant B as バックエンド
    P->>V: 開いて書き込む
    V->>S: 最初の書き込みでファイルをコピー
    P->>V: 読み書き(ディスクの速度)
    P->>V: 閉じる
    V->>S: スナップショットになる
    V->>Q: SQLite に記録(pending_uploads)
    Note over P,V: ファイルはすでに正しいサイズを表示
    Q->>B: バックグラウンドでブロックを暗号化してアップロード
    Q->>S: アップロード後にスナップショットを削除
```

プログラムが落ちても、次に開いたときにキューが**再開**されます。

### 読み込み: 2 段階のキャッシュと先読み

```mermaid
flowchart LR
    R["読み込み"] --> M{"メモリキャッシュ<br/>復号済みブロック<br/>256 MiB"}
    M -->|ミス| D{"ディスクキャッシュ<br/>暗号化ブロック<br/>4 GiB、LRU"}
    D -->|ミス| B[("バックエンド")]
```

- 読み込み時には必要なブロックだけをダウンロードします。同じブロックへの同時読み込みは
  **1 回**のダウンロードを待ちます。
- **ディスクキャッシュ**はバックエンドから届いたままの(**暗号化された**)ブロックを保存し、再起動後も
  残り、破損したコピーは破棄します。
- **先読み**: 順次読み込み(動画、コピー、`cat`)では次のブロック(既定で 2 つ)を並行して
  ダウンロードします。シーク(動画の早送り)で無駄なダウンロードは発生しません。

### インデックスのバックアップと障害からの復旧

インデックスがなければ、バックエンドのブロックは暗号化されたノイズにすぎません。そのため
インデックスもバックエンドに送られます:

- インデックスを変更するコマンドの後(ドライブのマウント中は 5 分ごと)、SQLite データベースの
  **暗号化スナップショット**が、通常のファイルと同じくブロックに分割されてアップロードされます。
  変更がなければ何もアップロードしません。
- 唯一の名前付きオブジェクトである**マニフェスト**(`ifsmanifest`)が**最新 3 つのスナップショット**を
  指します。先頭には鍵の導出に必要なもの(ソルト、検証値、パラメーター)だけを含む平文のヘッダーが
  あり、スナップショットの一覧は暗号化されています。
- `infinityfs restore` はマニフェストを見つけ、パスフレーズを検証し、最新の完全なスナップショット
  (破損していればその前のもの)をダウンロードして `index.db` を作り直します。

### ディスク上のリポジトリ

```text
<repo>/                      既定: %APPDATA%\InfinityFS\default (Windows)、
│                            ~/.local/share/InfinityFS/default (Linux)、
│                            ~/Library/Application Support/InfinityFS/default (macOS)
├── index.db                 SQLite インデックス
├── staging/                 編集中のファイルとアップロード待ちのファイル
├── cache/                   ディスクキャッシュ(暗号化ブロック)
├── sync/                    フォルダー同期の状態
├── telegram.session         Telegram のセッション(Telegram バックエンドのみ)
└── repo.lock                ロック: 同時に 1 つのプログラムのみ
```

## インストール

[リリース](https://github.com/charlesmmorais/infinityfs/releases)にビルド済みパッケージがあります:

| システム | デスクトップアプリ | コマンドラインのみ |
| --- | --- | --- |
| Windows (x64) | `InfinityFS_<バージョン>_windows_x64-setup.exe` | `infinityfs-cli_<バージョン>_windows_x64.zip` |
| Linux (x86_64) | `infinityfs_<バージョン>_amd64.deb` または `InfinityFS_<バージョン>_x86_64.AppImage` | `infinityfs-cli_<バージョン>_linux_x86_64.tar.gz` |
| macOS (Intel と Apple Silicon) | `InfinityFS_<バージョン>_macos_universal.dmg` | `infinityfs-cli_<バージョン>_macos_universal.tar.gz` |

各リリースの `SHA256SUMS.txt` でダウンロードを検証できます。

リポジトリをドライブやフォルダーとしてマウントするには、[WinFsp](https://winfsp.dev/rel/)(Windows)、
`fuse3` パッケージ(Linux)、[macFUSE](https://macfuse.github.io)(macOS)もインストールしてください。
これらがなくても他の機能はすべて動作し、マウントだけが使えません。

### macOS: 未署名のアプリを開く

macOS 向けパッケージは **Apple による署名と公証を受けていません**(有料の開発者アカウントが必要な
ため)。そのため Gatekeeper が初回起動をブロックします。開くには:

- **InfinityFS** を「アプリケーション」にドラッグし、**右クリック › 開く** を選んで **開く** で確定します。
  macOS 15 以降でこの項目がない場合は、一度アプリを開こうとしてから
  **システム設定 › プライバシーとセキュリティ › このまま開く** を使います。または
- ターミナルで隔離属性を外します:

```bash
xattr -dr com.apple.quarantine /Applications/InfinityFS.app
xattr -d com.apple.quarantine ./infinityfs      # CLI、.tar.gz の展開後
```

## 使い方

### デスクトップアプリ

**InfinityFS** を開きます。最初の画面には既定のフォルダーにあるリポジトリと、**既存を追加** で
追加したリポジトリが表示されます。ここでは次のことができます:

- **リポジトリの作成**(ローカルフォルダー/外付けディスク、Telegram、S3、WebDAV、暗号化あり/なし)と、
  ターミナルを使わない **Telegram へのログイン**(**QR コード**、または電話番号とコード、2 段階認証の
  パスワードにも対応)。Telegram ではブロックは既定で、アカウント内に自動作成される
  **新しい非公開チャンネル**(「InfinityFS」または任意の名前)に保存されます。
- パスフレーズでリポジトリを**開き**、ファイルを操作: ファイルやフォルダーのアップロード(ボタンまたは
  ウィンドウへの**ドラッグ**)、ダウンロード、フォルダーの作成、名前の変更、削除。
- ファイルの**バージョン**を表示(ダブルクリック)してダウンロードや復元を行い、削除したファイルを
  **ゴミ箱**から戻す。
- コンピューターのフォルダーとリポジトリのフォルダーを**同期**(事前にドライランも可能)。
- リポジトリをドライブ(ドライブ文字を選択)やフォルダーとしてワンクリックで**マウント**。
- **転送モニター**を確認: リアルタイムの速度(直近 90 秒のグラフ)、進捗と残り時間付きの
  アップロード/ダウンロード、アップロードキュー、重複排除、キャッシュヒット、イベントログ。
- **システムトレイ**に常駐: ウィンドウを閉じてもドライブはマウントされたままです。
  **メンテナンス › 起動とトレイ** では、**システムと一緒に起動**、リポジトリの自動オープンと自動マウントを
  有効にできます(パスフレーズは Windows 資格情報マネージャーまたは macOS キーチェーンに保存され、
  ファイルには保存されません。Linux ではカーネルのキーリングに再起動まで保存されます)。
- **メンテナンス** では: 完全性の検証、バージョン保持の設定、領域の解放(GC)、ディスクキャッシュの
  消去、インデックスのバックアップ送信。

リポジトリを開いたまま終了する(トレイメニューの **終了**、またはトレイのオプションが無効なときに
ウィンドウを閉じる)と、アプリはドライブをアンマウントし、アップロードの完了を待ち(待たずに終了する
こともでき、その場合は次回開いたときに再開します)、インデックスのバックアップを送信します。
リポジトリは同時に 1 つのプログラム(アプリ、`mount`、インデックスを変更するコマンド)でしか開けません。

### コマンドライン: バックエンド

#### ローカルフォルダーまたは外付けディスク

```powershell
infinityfs init --backend local --path D:\InfinityBlocks
infinityfs put C:\Users\me\Documents --dest /backup
infinityfs ls /backup
infinityfs get /backup/Documents C:\Restored
infinityfs verify
infinityfs info
```

#### Telegram

1. <https://my.telegram.org> › *API development tools* で `api_id` と `api_hash` を作成します。
2. リポジトリを初期化してログインします(1 回だけ):

```powershell
$env:TG_API_ID = "123456"
$env:TG_API_HASH = "abcdef..."
infinityfs init --backend telegram --target new     # 非公開チャンネル「InfinityFS」を作成
infinityfs login                                    # ターミナルに QR コード。または --phone +819000000000
infinityfs put .\Projects --dest /projects
```

`login` は **QR コード**を表示します。スマートフォンで Telegram › 設定 › デバイス › デバイスを接続 を
開き、カメラを向けてください(コードは自動で更新されます)。カメラがない場合は `login --phone +…` で
アプリに届くコードを使ってログインします。2 段階認証はどちらの場合も求められます。

`--target new` はログイン後の初回使用時に、アカウント内に**非公開チャンネル**「InfinityFS」(参加者は
自分だけ、公開リンクなし)を作成します。`--target "new:家族の写真"` で別の名前を付けられます。作成した
チャンネルの id はリポジトリに保存されるので、作成は一度だけです。その他の保存先: `--target me`
(*保存済みメッセージ*)、`--target @チャンネル`、または既存のチャンネル/グループの id:

```powershell
infinityfs telegram-chats                          # チャンネルとグループを id 付きで一覧表示
infinityfs migrate --backend telegram --target=-1001234567890
infinityfs migrate --backend telegram --target new # 新しい非公開チャンネルへ移動
```

公開チャンネル(`@名前`)も使えますが、名前を見つけた人は誰でも(暗号化された)ブロックを見て
ダウンロードできます。

#### S3(AWS、Backblaze B2、Cloudflare R2、Wasabi、MinIO…)

プロバイダーのコンソールでバケットと、そのバケットに限定したアクセスキーを作成します:

```powershell
$env:AWS_ACCESS_KEY_ID = "..."
$env:AWS_SECRET_ACCESS_KEY = "..."
infinityfs init --backend s3 --bucket my-bucket --region ap-northeast-1                 # AWS
infinityfs init --backend s3 --bucket my-bucket --endpoint https://s3.us-west-004.backblazeb2.com --region us-west-004
infinityfs init --backend s3 --bucket my-bucket --endpoint https://<account>.r2.cloudflarestorage.com --region auto
infinityfs init --backend s3 --bucket my-bucket --endpoint http://nas.local:9000         # MinIO
```

`--prefix フォルダー` を使うとバケット内のフォルダーにすべてを保存します(1 つのバケットに複数の
リポジトリ)。`--endpoint` 指定時はバケットを URL のパス(`サーバー/バケット`)に置き、互換サービス
すべてで動作します。`--virtual-hosted` は `バケット.サーバー` を使います。`--secret-key` を省略すると
入力を求められます。

#### WebDAV(Nextcloud、ownCloud、Synology/QNAP、Koofr…)

```powershell
infinityfs init --backend webdav --url https://cloud.example.com/remote.php/dav/files/ana/InfinityFS --user ana
```

パスワードは入力を求められます(または `INFINITYFS_WEBDAV_PASSWORD`)。Nextcloud では
**アプリパスワード**(設定 › セキュリティ)を使うのが望ましいです。フォルダーと親フォルダーが
なければ作成されます。

S3 と WebDAV では、`init`(と `migrate`)がまずテスト用オブジェクトを書き込み、読み出し、削除するので、
キー、パスワード、権限の誤りはすぐに分かります。認証情報はローカルインデックスに保存され
(Telegram のセッションと同様)、**インデックスのバックアップには含まれません**。`restore` の際には
再度指定してください。

### バージョンとゴミ箱

ファイルが(`put`、マウントしたドライブ、同期などで)**置き換えられた**とき、または**削除された**
とき、以前のバージョンが保存されます。ブロックは内容でアドレスされるため、変更されたブロック分の
容量しか使いません。既定では各ファイルの**最新 10 バージョン**を保持し(`--keep 0` で無効)、必要なら
直近 *N* 日分に限定できます。空のファイルや同じ内容での上書きではバージョンは作られません。履歴は
名前を変えたフォルダーに追従しますが、個別に名前を変えたファイルの履歴は古いパスに残ります
(Word などのエディターは元のファイルの名前を変えて保存します)。

```powershell
infinityfs versions list /docs/contract.docx        # 以前のバージョンを id 付きで表示
infinityfs versions get 42 C:\Temp\                  # バージョン 42 をダウンロード
infinityfs versions restore 42                       # ファイルをそのバージョンに戻す(現在のものはバージョンになる)
infinityfs versions restore 42 --to "/docs/contract (old).docx"
infinityfs trash                                     # 復元できる削除済みファイル
infinityfs versions policy --keep 20 --max-days 90   # 保持期間
infinityfs trash --empty; infinityfs gc              # 完全に削除して領域を解放
```

**アプリでは**、ファイル一覧の上のツールバー、**バージョン** の隣に **ゴミ箱** ボタンがあります。現在の
フォルダーから削除されたファイルが表示されます(すべて見るには **リポジトリ全体** にチェック)。選択して
**復元** または **完全に削除** をクリックします。**コマンドラインでは**、`infinityfs trash` が削除された
ファイルを id 付きで一覧表示し、`infinityfs versions restore <id>` で復元します。

マウントしたドライブやフォルダーで削除した場合も同じで、ファイルは Windows・macOS・Linux のゴミ箱ではなく
InfinityFS のゴミ箱に入ります。Windows ではエクスプローラーが完全に削除されると警告することがありますが、
保持期間内であれば InfinityFS のゴミ箱から復元できます。

### フォルダー同期

```powershell
infinityfs sync C:\Users\me\Documents /Documents              # 双方向
infinityfs sync C:\Users\me\Documents /Documents --dry-run    # 実行内容を表示するだけ
infinityfs sync D:\Photos /Photos --mode push --delete        # ミラー: メインのコンピューター
infinityfs sync C:\Work /Work --every 300                     # Ctrl+C まで 5 分ごとに繰り返す
```

同期は両側を前回実行時の状態(`<repo>/sync/` 内)と比較します:

- **`two-way`**(既定): 各側の変更(削除を含む)を反対側に反映します。同じファイルが両側で変更されて
  いても失われるものはありません。ローカルのコピーが `名前 (conflito YYYY-MM-DD HHMM).ext` になり、
  両方のバージョンが両側に置かれます。
- **`push`** / **`pull`**: 一方が主になります。`--delete` を付けると、保存先が送信元のミラーになります。

ローカルファイルはサイズか日付が変わったときだけ読み直します。同期がリポジトリで置き換えたり削除した
ものは、バージョンとゴミ箱から引き続き利用できます。別のコンピューターで同じコマンドを実行すれば
すべてをダウンロードして同期を続けるので、リポジトリは暗号化されたクラウドフォルダーとして機能します。

### 保存先の変更(移行)

`migrate` はリポジトリを別の場所(別の Telegram チャット、別のフォルダー、別のバックエンド)へ、
ブロックをそのまま(暗号化されたまま、復号は不要)コピーして移します:

```powershell
infinityfs migrate --backend telegram --target=-1001234567890   # 保存済みメッセージ → 非公開チャンネル
infinityfs migrate --backend local --path E:\InfinityBlocks       # Telegram → 外付けディスク
infinityfs migrate --backend s3 --bucket my-bucket --endpoint https://s3.us-west-004.backblazeb2.com --region us-west-004
infinityfs migrate --backend telegram --api-id 123456 --target=-100…  # フォルダー → Telegram(先に `login --api-id …`)
```

- Telegram のチャット間では、ブロックは 100 個ずつ**転送**され、ダウンロードも再アップロードも
  しません。
- インデックスが新しい場所に切り替わるのは最後だけです。移行が中断したらコマンドを繰り返してください。
  中断したところから再開し、それまではリポジトリは古い場所で動き続けます。
- 最後に、新しい場所へインデックスの新しいバックアップが送られます(`restore` はそれを使うように
  なります)。
- `--delete-old` は、正常に完了した後に古い場所のブロックとインデックスのバックアップを削除します。

デスクトップアプリでは、リポジトリのカードにある **保存先を変更…** ボタンを使います。

### マウント

#### Windows(WinFsp)

1. WinFsp をインストール: <https://winfsp.dev/rel/>(または `winget install WinFsp.WinFsp`)。
2. `infinityfs mount T:` でマウント(またはアプリの **マウント** ボタン)。

ドライブはエクスプローラーに 1 PB の容量として表示されます。ファイルのコピー、オープン、編集、名前の
変更、削除が普段どおりにできます。**Ctrl+C** でアンマウントし、アップロードの完了を待ちます。

#### Linux(FUSE)

```bash
sudo apt install fuse3
mkdir -p ~/InfinityFS
infinityfs mount ~/InfinityFS
```

あらゆるプログラム(ファイルマネージャー、`cp`、`rsync`、動画プレーヤー)で動作します。**Ctrl+C**
(または `kill`/SIGTERM、systemd で便利)でアンマウントし、アップロードを待ちます。`--allow-other` は
他のユーザーにもアクセスを許可します(`/etc/fuse.conf` に `user_allow_other` が必要)。

#### macOS(macFUSE)

macOS には FUSE が組み込まれていません。マウントには [macFUSE](https://macfuse.github.io) を使いますが、
これは**任意**です。リリースのパッケージは libfuse を弱リンクしているので macFUSE がなくても開け、
インストールを求めるのは **マウント**(または `infinityfs mount`)だけです。

1. macFUSE をインストール: `brew install --cask macfuse`(またはサイトのインストーラー)。
2. **システム設定 › プライバシーとセキュリティ** でシステム拡張を許可し、再起動します。
   **Apple Silicon** では、先にリカバリーで**低セキュリティ**を有効にする必要があります(Mac を
   システム終了し、電源ボタンを長押し › オプション › 起動セキュリティユーティリティ ›
   *低セキュリティ* › *カーネル機能拡張のユーザ管理を許可*)。macOS 15.4 以降の新しい macFUSE には
   カーネル拡張を使わないモード(FSKit)もあります。ドキュメントを参照してください。
3. アプリ(**マウント**)または `infinityfs mount ~/InfinityFS` でマウントします。

フォルダーは Finder に **InfinityFS** として表示され、Finder の `._*` ファイルは作られません
(`noappledouble`)。

**FUSE-T**([fuse-t.org](https://www.fuse-t.org)): カーネル拡張を使わない代替手段(ローカルの NFS
サーバーを使用)で、libfuse の API と互換性があります。`fuser` は `pkg-config` で `fuse` という名前の
libfuse を探しますが、FUSE-T がインストールするのは `fuse-t.pc` です。`libfuse-t` を指す `fuse.pc` を
`PKG_CONFIG_PATH` に置く必要があります。**未検証です。**

#### 通常のディスクとの違い

- 名前は、どのシステムでも**大文字と小文字を区別しません**(インデックスは共通)。
- アクセス権(NTFS または Unix)、所有者、リンク、手動で設定した日付は保存されません。Linux と macOS
  では、すべてがドライブをマウントしたユーザーの所有になります(`644`/`755`)。
- 大きなファイルを編集するには、アップロードが終わるまで、同じだけの空き容量がローカルディスクに必要です。
- ドライブをマウント中は、インデックスを変更するコマンド(`put`、`rm`、`mv`、`mkdir`、`gc`、`backup`、
  `restore`)に対してリポジトリがロックされます。`ls`、`get`、`info`、`verify` は引き続き使えます。

#### マウント時のキャッシュオプション

| オプション | 既定値 | 内容 |
| --- | --- | --- |
| `--cache-mib` | 256 | 復号済みブロックのメモリキャッシュ |
| `--disk-cache-mib` | 4096 | 暗号化ブロックのディスクキャッシュ(`0` で無効) |
| `--readahead` | 2 | 順次読み込み時に先読みするブロック数(`0` で無効) |

`infinityfs cache` はディスクキャッシュの使用量を表示し、`infinityfs cache --clear` で消去します。

### 別のコンピューターでの復旧

必要なのはバックエンドとパスフレーズだけです:

```powershell
# ローカルバックエンド(例: 外付けディスクが E: として見えている場合)
infinityfs restore --backend local --path E:\InfinityBlocks

# S3 / WebDAV: init と同じオプション
infinityfs restore --backend s3 --bucket my-bucket --region ap-northeast-1
infinityfs restore --backend webdav --url https://cloud.example.com/remote.php/dav/files/ana/InfinityFS --user ana

# Telegram: 最初のコマンドで設定を保存し、ログインしてから繰り返す
infinityfs restore --backend telegram --api-id 123456 --target me
infinityfs login
infinityfs restore
```

最後のバックアップ以降の変更は復元したインデックスには含まれません(それらのブロックはバックエンドに
「孤立」して残り、`gc` が削除します)。復元後は `infinityfs verify` を実行してください。

### コマンドリファレンス

| コマンド | 内容 |
| --- | --- |
| `init` | リポジトリを作成(バックエンド、パスフレーズ、ブロックサイズ、圧縮) |
| `login [--phone +…]` | Telegram にログイン(QR コードまたはコード)してセッションを保存 |
| `telegram-chats` | チャンネルとグループを一覧表示(非公開チャンネルを保存先に選ぶため) |
| `migrate --backend … [--delete-old]` | すべてをコピーしてブロックの保存場所を変更(再開可能) |
| `put <ソース…> --dest /フォルダー` | ファイル/フォルダーをアップロード(重複ブロックは再送しない) |
| `get <パス> [保存先]` | ハッシュを検証しながらファイルやフォルダーをダウンロード |
| `ls [プレフィックス] [-l]` | ファイルの一覧 |
| `mv <元> <先>` | 名前の変更/移動(メタデータのみ) |
| `mkdir <パス>` | フォルダーを作成 |
| `rm <パス…>` | インデックスから削除(ゴミ箱へ) |
| `sync <フォルダー> [/フォルダー] [--mode two-way\|push\|pull] [--delete] [--dry-run] [--every s]` | ローカルフォルダーとリポジトリのフォルダーを同期 |
| `versions list\|get\|restore\|rm\|policy` | ファイルの以前のバージョンと保持期間 |
| `trash [プレフィックス] [--empty]` | 復元できる削除済みファイル |
| `gc` | どのファイルにもバージョンにも使われなくなったブロックをバックエンドから削除 |
| `verify [プレフィックス]` | すべてのブロックをダウンロードして検証 |
| `info` | 統計と、重複排除/圧縮による節約 |
| `mount [T: \| フォルダー] [キャッシュオプション]` | Windows のドライブまたは Linux/macOS のフォルダーとしてマウント |
| `cache [--clear]` | ディスク上のブロックキャッシュを表示または消去 |
| `backup [--force]` | インデックスの暗号化バックアップを送信(変更後に自動実行) |
| `restore [--backend …] [--force]` | バックエンドからインデックスを復元 |

グローバルオプション `--no-backup` は 1 回のコマンドで自動バックアップを無効にし、`--repo <フォルダー>` は
リポジトリを選びます。

環境変数: `INFINITYFS_REPO`(リポジトリのフォルダー)、`INFINITYFS_PASSPHRASE`(パスフレーズを尋ねない。
共有コンピューターでは注意)、`TG_API_ID`、`TG_API_HASH`、`AWS_ACCESS_KEY_ID`、`AWS_SECRET_ACCESS_KEY`、
`AWS_REGION`、`INFINITYFS_WEBDAV_USER`、`INFINITYFS_WEBDAV_PASSWORD`。

## ビルド

共通の要件: [Rust](https://rustup.rs) 1.89 以上。デスクトップアプリには [Node.js](https://nodejs.org)
20 以上も必要です。

**Windows**: Visual Studio Build Tools(C++)と、WinFsp へのバインディング生成に必要な **libclang**。
Build Tools には libclang が含まれているので、パスを指定するだけです:

```powershell
$env:LIBCLANG_PATH = "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\Llvm\x64\bin"
cargo build --release      # プログラムは target\release\infinityfs.exe
```

プログラムは WinFsp がインストールされていなくても起動します(DLL は必要時に読み込まれます)。
WinFsp が必要なのは `mount` だけです。

**Linux**: C コンパイラーと、マウント用に `fuse3` パッケージ(`libfuse-dev` は不要):

```bash
sudo apt install build-essential fuse3
cargo build --release      # プログラムは target/release/infinityfs
```

**macOS**(11 Big Sur 以降): Xcode コマンドラインツール(`xcode-select --install`):

```bash
cargo build --release                       # マウントなし。macFUSE は不要
cargo build --release --features macfuse    # マウントあり。ビルドに macFUSE が必要
```

`--features macfuse` を付けると、リリースと同じく libfuse を弱リンクしない限り
(`RUSTFLAGS="-C link-arg=-Wl,-weak-lfuse"`)、macFUSE がインストールされているときしか起動しません。

CLI の *features*: `telegram`、`http`(S3 と WebDAV)、`mount`、macOS では `macfuse`。仮想ドライブなしの
例(libclang 不要):
`cargo build --release -p infinityfs-cli --no-default-features --features telegram,http`。

**デスクトップアプリ**: Linux では先に WebView のライブラリをインストールします
(`sudo apt install libwebkit2gtk-4.1-dev libxdo-dev libssl-dev librsvg2-dev`)。Windows と macOS では
WebView はシステムに含まれています。

```bash
cd crates/infinityfs-gui
npm install
npm run tauri dev                              # 開発、自動リロード付き
npm run tauri build                            # Windows では NSIS、Linux では .deb/AppImage
npm run tauri build -- --bundles dmg           # macOS(マウントには --features macfuse を追加)
```

## ⚠️ 注意事項

- **パスフレーズがなければデータは復元できません。** 「パスワードを忘れた」機能はありません。
- **インデックスは最後のバックアップの時点までバックエンドから復元できます。** その時刻は
  `infinityfs info` で確認できます。仮想ドライブのアップロード待ちのファイルは、送信されるまで
  ローカルディスク(`staging`)にしか存在しません。
- マニフェストのヘッダーは、scrypt のソルトとリポジトリのパラメーター(秘密ではありません)、
  インデックスのおおよそのサイズをプロバイダーに明かします。
- **`telegram.session` は Telegram アカウントへの完全なアクセス権を与えます。** このフォルダーを
  保護してください。同じ理由で、S3/WebDAV ではバケット/フォルダーに**限定した**キーやアプリパスワードを
  使ってください。これらはローカルインデックスに保存されます(インデックスのバックアップには含まれません)。
- バージョンは以前のファイル内容を保持します。ファイルを削除しても、バージョンが保持期間を過ぎる
  (または `trash --empty`)までと `gc` を実行するまで、そのデータは**削除されません**。
- ローカルインデックスと `staging` フォルダーはディスク上に**平文**で置かれます。バックエンドと
  ディスクキャッシュのブロックは暗号化されています。コンピューターを複数人で使う場合は BitLocker、
  LUKS、FileVault を使ってください。
- 自動オープンを有効にすると、リポジトリのパスフレーズはシステムの保管庫(Windows 資格情報マネージャー
  または macOS キーチェーン)に保存されます。あなたのユーザーアカウントを使える人は誰でも、
  パスフレーズを入力せずにリポジトリを開けます。共有コンピューターではこのオプションを無効にしてください。
- Telegram には SLA も保存の保証もなく、アカウントが制限・停止されることがあります。
  **重要なものの唯一のコピーとして使わないでください。**
- 利用は Telegram の[利用規約](https://telegram.org/tos)と API の規約に従う必要があります。

## ロードマップ

| バージョン | 内容 | 状態 |
| --- | --- | --- |
| v0.1 | ストレージエンジン: ブロック、暗号化、重複排除、SQLite、CLI、ローカルと Telegram のバックエンド | ✅ |
| v0.2 | Windows の仮想ドライブ(WinFsp)、フォルダー、メモリキャッシュ付きの部分読み込み、バックグラウンドアップロード | ✅ |
| v0.3 | バックエンドへのインデックスの暗号化バックアップ(自動、3 スナップショット)とそこからの復元 | ✅ |
| v0.4 | ディスクキャッシュ(暗号化)、ストリーミング向けの先読み、Linux の FUSE | ✅ |
| v0.5 | デスクトップアプリ(Tauri + React)と転送モニター | ✅ |
| v1.0 | 複数のバックエンド(S3、WebDAV)、同期、バージョン | ✅ |
| v1.1 | QR コードでの Telegram ログイン、非公開チャンネルの自動作成、トレイ、自動起動、macOS、3 つのシステム向けパッケージ、9 言語のインターフェース | ✅ |
| v1.2 | 内容で分割するブロック (FastCDC): ファイルを編集しても変更部分だけを再アップロード | ✅ |
| v1.3 | 適応型アップロードとバージョンの一括削除 | ✅ |
| v1.4 | ML-DSA-65 · 署名付き更新と復元 | 🧪 |
| 次 | MacOS での実際のマウントテスト、ネイティブのオンデマンドファイル(Windows の Cloud Files、macOS の File Provider) | 🔜 |

## テストと CI

```bash
cargo test                                                        # CLI とライブラリ
cd crates/infinityfs-gui && npm run build && cargo test -p infinityfs-gui   # アプリ
```

仮想ドライブのロジック(`infinityfs-vfs/tests`)は WinFsp や FUSE なしでテストされます。CI(GitHub
Actions)は Windows、Linux、macOS でテストと clippy を実行し、3 つのシステムすべてでアプリをビルドし
(macOS では macFUSE をインストールしてマウントもビルド)、Linux で**実際の FUSE マウント**
(`scripts/fuse-smoke.sh`)を行います。マウントしたフォルダーでファイルをコピー、編集、名前変更、削除し、
再マウントして内容を確認し、バックエンドに届かない状態でディスクキャッシュだけから読む検証も含みます。
macOS では CI サーバー上で macFUSE の拡張を許可できないため、マウントは実際にはテストされていません。

S3 と WebDAV のバックエンドは、テストに組み込まれた偽のサーバー(SigV4 署名と WebDAV の規則を検証)で
テストされ、CI では実際のサーバー(`rclone serve s3` と `rclone serve webdav`)でもテストされます。
自分のサーバーで試すには:
`INFINITYFS_TEST_S3="https://endpoint|bucket|キー|シークレット"` または
`INFINITYFS_TEST_WEBDAV="https://サーバー/フォルダー|ユーザー|パスワード"` を設定して
`cargo test -p infinityfs-backends --test http_backends`。

`v*` タグごとに `.github/workflows/release.yml` が実行され、Windows(NSIS)、Linux(より新しい
ディストリビューションでも動くよう Ubuntu 22.04 でビルドした .deb と AppImage)、macOS(macFUSE なしでの
起動テスト付きのユニバーサル .dmg)のパッケージ、各システム向けの CLI、`SHA256SUMS.txt` を作成し、
タグのリリースに添付します。

## ライセンス

[MIT](LICENSE)。

[grammers]: https://codeberg.org/Lonami/grammers
