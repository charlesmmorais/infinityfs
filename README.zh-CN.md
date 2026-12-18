# InfinityFS

[![CI](https://github.com/charlesmmorais/infinityfs/actions/workflows/ci.yml/badge.svg)](https://github.com/charlesmmorais/infinityfs/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/charlesmmorais/infinityfs)](https://github.com/charlesmmorais/infinityfs/releases)
[![许可证: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
![Windows | Linux | macOS](https://img.shields.io/badge/platforms-Windows%20%7C%20Linux%20%7C%20macOS-555)

[Português](README.md) · [English](README.en.md) · [Español](README.es.md) · [Français](README.fr.md) ·
[Italiano](README.it.md) · [Deutsch](README.de.md) · [Русский](README.ru.md) · [日本語](README.ja.md) ·
**中文**

一个用 Rust 编写的**加密**、**不依赖特定服务商**的虚拟文件系统。
你的文件被转换为加密块,可以存放在文件夹或外部硬盘、**Telegram**、任意 **S3**(AWS、Backblaze B2、
Cloudflare R2、Wasabi、MinIO…)或 **WebDAV** 服务器(Nextcloud、ownCloud、NAS…)上,并且随时可以
从一个迁移到另一个。仓库在 **Windows 中显示为驱动器**,在 **Linux 和 macOS 中显示为文件夹**,也可以
通过桌面应用和命令行使用。

> [!WARNING]
> **只把 Telegram 用作第二份备份,或用于丢失也无妨的文件。** 块是加密的,没有人能读取内容,但不能
> 保证它们会一直在那里:Telegram 不是存储服务,不提供 SLA,随时可能限制、封禁或删除账号(连同其中的
> 块)。主副本请使用文件夹、外部硬盘、S3 或 WebDAV。

## 功能

- **端到端加密**:AES-256-GCM,密钥由你的密码短语通过 scrypt 派生。服务商只能看到随机命名的不透明块。
- **四种后端**,可在它们之间**迁移**而无需解密:本地文件夹/外部硬盘、Telegram(自动创建私有频道)、
  S3 和 WebDAV。
- **去重和压缩**:块边界由内容决定 (FastCDC),因此编辑大文件时只重新上传改动的部分;重复的块只上传一次;加密前先用 zstd 压缩。
- **[自适应上传和批量清理历史版本](docs/uploads.md)** · [v1.3.0](CHANGELOG.md)
- **[签名更新和回滚](docs/updates.md)** · ML-DSA-65 · 首次安装 1.4 需要手动操作。在仓库列表的“更新”中可以开启桌面版签名更新的自动准备功能。
- **虚拟驱动器**:Windows 上用 WinFsp,Linux 上用 FUSE,macOS 上用 macFUSE。写入先落到本地磁盘,
  上传在后台进行,程序崩溃后也会继续。
- **按需读取**:内存缓存、(加密的)磁盘缓存,以及面向视频的预读。
- **版本和回收站**:被替换或删除的文件可以恢复。
- **文件夹同步**:双向同步,并处理冲突。
- **灾难恢复**:索引也会加密保存到后端;只要有后端和密码短语,就能在另一台电脑上恢复一切。
- **桌面应用**(Tauri + React):文件浏览器、传输监视器、系统托盘图标和开机启动;以及完整的 **CLI**。
- 适用于 Windows、Linux 和 macOS(Intel 与 Apple Silicon)的**现成安装包**。

## 快速上手

**桌面应用**:从[发布页](https://github.com/charlesmmorais/infinityfs/releases)下载适合你系统的安装包
(参见[安装](#安装)),打开 **InfinityFS**,点击 **新建仓库**,选择块的存放位置并设置密码短语。
然后把文件拖进窗口,或点击 **挂载** 即可。

**命令行**:

```bash
infinityfs init --backend local --path /mnt/external/blocks   # 创建仓库(会询问密码短语)
infinityfs put ~/Documents --dest /docs                       # 上传文件夹
infinityfs ls /docs                                           # 列出
infinityfs get /docs/Documents ~/Restored                     # 下载
infinityfs mount ~/InfinityFS                                 # 挂载为文件夹(Windows 上为 T:)
```

> 命令行的消息目前是葡萄牙语;桌面应用跟随系统语言。

## 为什么不只是“Telegram 无限网盘”?

- **数据在离开电脑之前就已加密。** 服务商和入侵账号的人都无法读取内容,块名是 HMAC,
  甚至无法判断你是否存放了某个已知文件。
- **完整性校验**:每个块都经过认证(GCM)并用 SHA-256 校验;篡改或损坏都会被发现。
- **可更换的服务商**:引擎只认识 `StorageBackend` trait。如果 Telegram 改变规则,`migrate` 会把
  一切复制到 S3 存储桶、WebDAV 文件夹或硬盘。
- **不会误删丢失**:被替换或删除的文件会变成旧版本。
- **开源**:没有任何第三方程序能访问你的账号。

## 架构

### 概览

```mermaid
flowchart TB
    subgraph 界面
        GUI["infinityfs-gui<br/>Tauri + React"]
        CLI["infinityfs-cli<br/>infinityfs 程序"]
    end
    APP["infinityfs-app<br/>仓库、挂载、定期备份、<br/>迁移、同步"]
    VFS["infinityfs-vfs<br/>可移植的 Vfs + 适配器"]
    CORE["infinityfs-core<br/>引擎:编解码、密钥、SQLite 索引、<br/>缓存、版本、索引备份"]
    BACK["infinityfs-backends<br/>StorageBackend trait"]
    OS["WinFsp · FUSE · macFUSE"]
    STORE[("文件夹/硬盘 · Telegram · S3 · WebDAV")]

    GUI --> APP
    CLI --> APP
    APP --> VFS
    APP --> CORE
    APP --> BACK
    VFS --> CORE
    VFS --> OS
    CORE -->|加密块| BACK
    BACK --> STORE
```

| Crate | 作用 |
| --- | --- |
| `infinityfs-core` | 引擎:编解码(zstd + AES-GCM)、密钥(scrypt)、带文件夹的 SQLite 索引、去重、内存和磁盘缓存、版本、校验、GC、索引备份、仓库锁 |
| `infinityfs-backends` | `LocalBackend`(文件夹/硬盘/NAS)、`TelegramBackend`(通过 [grammers] 的 MTProto)、`S3Backend`(自己实现的 SigV4 签名)和 `WebDavBackend`(reqwest + rustls) |
| `infinityfs-vfs` | 可移植的 `Vfs` 层(路径、随机读取、写入暂存区、上传队列),无需操作系统即可测试;以及适配器 `winfsp_fs`(Windows)和 `fuse_fs`(Linux 和 macOS) |
| `infinityfs-app` | CLI 和应用共享的逻辑:创建/打开仓库、选择后端、缓存、挂载、定期备份、迁移和同步 |
| `infinityfs-cli` | `infinityfs` 程序(clap) |
| `infinityfs-gui` | 桌面应用:`src-tauri/` 中的 Tauri 后端(调用 `infinityfs-app` 的命令)和 `src/` 中的 React + TypeScript 前端 |
| `infinityfs-macfuse` | 连接 `fuser` 与 macFUSE 的 libfuse 的桥接(仅在 macOS 上启用 feature `macfuse` 时) |

### 数据路径

```mermaid
flowchart LR
    F["文件"] --> C["2 到 32 MiB 的块<br/>(按内容切分)"]
    C --> H["SHA-256"]
    H -->|索引中已存在| D["仅引用<br/>(去重)"]
    H -->|新块| Z["zstd"] --> E["AES-256-GCM"] --> B[("后端")]
    H --> I[("SQLite 索引<br/>文件 → 块")]
```

块按内容切分 (**FastCDC**):切分点只取决于最近读到的 64 个字节,因此在文件中间插入或删除数据只会改变
该处附近的块,其余的块保持不变并被去重。使用默认的 32 MiB (`init --chunk-mib`) 时,块大小为 2 到 32 MiB,
平均约 8 MiB。以前版本创建的仓库仍使用 32 MiB 的固定块,`init --fixed-chunks` 也可以创建这样的仓库。

![重新上传在两处编辑过的 114 MiB 文件:固定块 114.4 MiB,FastCDC 18.1 MiB](docs/img/fastcdc-benchmark.png)

引擎会根据延迟调整并发上传数。默认上限为 S3 和 WebDAV 各 4 个，本地磁盘 2 个，Telegram 1 个。如需逐块上传，请在启动前设置 `INFINITYFS_UPLOAD_PARALLEL=1`。 [配置和基准测试（葡萄牙语）](docs/uploads.md)

后端中每个块的格式为 `"IFS1" | flags | nonce(12) | ciphertext+tag`。远程名称为
`HMAC-SHA256(子密钥, 内容的 SHA-256)`,这个名称同时作为 GCM 的 AAD:在服务商处把一个块换成另一个
会导致解密失败。在 Telegram 中每个块是聊天里的一个文档(最大 2000 MiB);在 S3 和 WebDAV 中是一个
对象;在本地后端中是一个文件。

### 密钥与加密

```mermaid
flowchart LR
    P["密码短语"] --> S["scrypt<br/>N=2^15, r=8, p=1<br/>16 字节盐"]
    S --> K["主密钥<br/>256 位"]
    K --> A["AES-256-GCM<br/>块内容与<br/>索引快照"]
    K --> M["HMAC-SHA256<br/>名称子密钥"]
    K --> V["校验值<br/>识别错误的密码短语"]
```

主密钥永远不会写入磁盘:每次打开时由密码短语派生,不再需要时从内存中清除。校验值(一段已知的密文)
可以在不触碰任何块的情况下拒绝错误的密码短语。也可以创建不加密的仓库(用于本地备份),此时名称就是
普通的 SHA-256。

**各方能看到什么:**

| | 内容 | 名称和文件夹 | 大小 | 盐和参数 |
| --- | --- | --- | --- | --- |
| 服务商(Telegram、S3、WebDAV…) | 否 | 否 | 大致(按块) | 是(清单头部) |
| 磁盘缓存(`<repo>/cache`) | 否(加密块) | 否 | 是 | 否 |
| 本地索引(`index.db`)和 `staging/` | 正在编辑的文件 | 是 | 是 | 是 |

### 索引

索引是位于 `<repo>/index.db` 的 SQLite 数据库,包含以下表:`chunks`(按内容 SHA-256 寻址的唯一块,
以及它在后端中的引用)、`files` 和 `file_chunks`(每个文件是一串块)、`dirs`(文件夹,包括空文件夹)、
`versions` 和 `version_chunks`(旧版本和已删除文件)、`pending_uploads`(虚拟驱动器的上传队列)以及
`meta`(后端、盐、校验值、块大小、压缩)。在所有系统上,路径比较都**不区分大小写**。

### 通过虚拟驱动器写入(write-back)

后端中的块不可变,上传也很慢,因此驱动器先写入本地磁盘:

```mermaid
sequenceDiagram
    participant P as 程序
    participant V as Vfs
    participant S as staging/(本地)
    participant Q as 上传队列
    participant B as 后端
    P->>V: 打开并写入
    V->>S: 首次写入时复制文件
    P->>V: 读写(磁盘速度)
    P->>V: 关闭
    V->>S: 变成快照
    V->>Q: 记录到 SQLite(pending_uploads)
    Note over P,V: 文件已显示正确的大小
    Q->>B: 在后台加密并上传块
    Q->>S: 上传后删除快照
```

如果程序崩溃,下次打开时队列会**继续**。

### 读取:两级缓存和预读

```mermaid
flowchart LR
    R["读取"] --> M{"内存缓存<br/>已解密的块<br/>256 MiB"}
    M -->|未命中| D{"磁盘缓存<br/>加密块<br/>4 GiB,LRU"}
    D -->|未命中| B[("后端")]
```

- 读取时只下载需要的块;对同一块的并发读取会等待**同一次**下载。
- **磁盘缓存**按后端传来的原样(**加密**)保存块,重启后仍然保留,并丢弃损坏的副本。
- **预读**:顺序读取(视频、复制、`cat`)时并行下载接下来的块(默认 2 个)。跳转(拖动视频进度)
  不会产生多余的下载。

### 索引备份与灾难恢复

没有索引,后端里的块只是加密的噪声。因此索引也会发送到后端:

- 每次修改索引的命令之后(以及驱动器挂载期间每 5 分钟),SQLite 数据库的**加密快照**会像普通文件
  一样被切块上传。没有变化时不上传任何东西。
- 唯一有名称的对象**清单**(`ifsmanifest`)指向**最近 3 个快照**。它以一个明文头部开始,其中只有
  派生密钥所需的信息(盐、校验值、参数);快照列表是加密的。
- `infinityfs restore` 找到清单,验证密码短语,下载最新的完整快照(如果损坏则下载前一个),
  并重新生成 `index.db`。

### 磁盘上的仓库

```text
<repo>/                      默认:%APPDATA%\InfinityFS\default (Windows)、
│                            ~/.local/share/InfinityFS/default (Linux)、
│                            ~/Library/Application Support/InfinityFS/default (macOS)
├── index.db                 SQLite 索引
├── staging/                 正在编辑和等待上传的文件
├── cache/                   磁盘缓存(加密块)
├── sync/                    文件夹同步的状态
├── telegram.session         Telegram 会话(仅 Telegram 后端)
└── repo.lock                锁:同一时间只允许一个程序
```

## 安装

[发布页](https://github.com/charlesmmorais/infinityfs/releases)提供现成的安装包:

| 系统 | 桌面应用 | 仅命令行 |
| --- | --- | --- |
| Windows (x64) | `InfinityFS_<版本>_windows_x64-setup.exe` | `infinityfs-cli_<版本>_windows_x64.zip` |
| Linux (x86_64) | `infinityfs_<版本>_amd64.deb` 或 `InfinityFS_<版本>_x86_64.AppImage` | `infinityfs-cli_<版本>_linux_x86_64.tar.gz` |
| macOS (Intel 与 Apple Silicon) | `InfinityFS_<版本>_macos_universal.dmg` | `infinityfs-cli_<版本>_macos_universal.tar.gz` |

每个发布中的 `SHA256SUMS.txt` 可用于校验下载。

要把仓库挂载为驱动器或文件夹,还需安装 [WinFsp](https://winfsp.dev/rel/)(Windows)、`fuse3` 软件包
(Linux)或 [macFUSE](https://macfuse.github.io)(macOS)。没有它们其他功能照常可用,只是无法挂载。

### macOS:打开未签名的应用

macOS 安装包**未经 Apple 签名和公证**(这需要付费的开发者账号),因此 Gatekeeper 会阻止首次打开。
打开方法:

- 把 **InfinityFS** 拖到“应用程序”,选择 **右键 › 打开** 并点击 **打开** 确认。在 macOS 15 及更新
  版本中,如果没有这个选项,先尝试打开一次应用,然后使用 **系统设置 › 隐私与安全性 › 仍要打开**;或
- 在终端中移除隔离属性:

```bash
xattr -dr com.apple.quarantine /Applications/InfinityFS.app
xattr -d com.apple.quarantine ./infinityfs      # CLI,解压 .tar.gz 之后
```

## 使用

### 桌面应用

打开 **InfinityFS**。首页列出默认文件夹中的仓库,以及你通过 **添加现有** 添加的仓库。在这里你可以:

- **创建仓库**(本地文件夹/外部硬盘、Telegram、S3 或 WebDAV,加密或不加密),并且无需终端即可
  **登录 Telegram**(通过 **二维码**,或手机号加验证码,支持两步验证密码)。在 Telegram 中,块默认
  存放在你账号中自动创建的**新私有频道**(“InfinityFS”或你选择的名称)里;
- 用密码短语**打开**仓库并管理文件:上传文件和文件夹(通过按钮或**拖放**到窗口)、下载、新建
  文件夹、重命名和删除;
- 查看文件的**版本**(双击)以下载或恢复其中之一,并从**回收站**找回已删除的文件;
- 将电脑上的文件夹与仓库中的文件夹**同步**(可以先试运行);
- 一键把仓库**挂载**为驱动器(可选盘符)或文件夹;
- 查看**传输监视器**:实时速度(最近 90 秒的图表)、带进度和剩余时间的上传与下载、上传队列、去重、
  缓存命中和事件日志;
- 常驻**系统托盘**:关闭窗口不会卸载驱动器。在 **维护 › 启动与托盘** 中可以开启**随系统启动**、
  自动打开和自动挂载仓库(密码短语保存在 Windows 凭据管理器或 macOS 钥匙串中,绝不写入文件;
  在 Linux 上保存在内核密钥环中,直到重启);
- 在 **维护** 中:校验完整性、设置版本保留、释放空间(GC)、清空磁盘缓存并发送索引备份。

在仓库打开时退出(托盘菜单中的 **退出**,或在托盘选项关闭时关闭窗口),应用会卸载驱动器、等待上传
完成(也可以不等待直接退出:下次打开时会继续),并发送索引备份。一个仓库同一时间只能被一个程序打开
(应用、`mount` 或修改索引的命令)。

### 命令行:后端

#### 本地文件夹或外部硬盘

```powershell
infinityfs init --backend local --path D:\InfinityBlocks
infinityfs put C:\Users\me\Documents --dest /backup
infinityfs ls /backup
infinityfs get /backup/Documents C:\Restored
infinityfs verify
infinityfs info
```

#### Telegram

1. 在 <https://my.telegram.org> › *API development tools* 创建 `api_id` 和 `api_hash`。
2. 初始化仓库并登录(只需一次):

```powershell
$env:TG_API_ID = "123456"
$env:TG_API_HASH = "abcdef..."
infinityfs init --backend telegram --target new     # 创建私有频道“InfinityFS”
infinityfs login                                    # 终端中显示二维码;或 --phone +8613800000000
infinityfs put .\Projects --dest /projects
```

`login` 会显示一个**二维码**:在手机上打开 Telegram › 设置 › 设备 › 连接桌面设备 并扫描(二维码会
自动刷新)。没有摄像头时,用 `login --phone +…` 通过发送到应用的验证码登录。两种方式都会询问两步验证。

`--target new` 会在登录后首次使用时,在你的账号中创建**私有频道**“InfinityFS”(只有你一个成员,没有
公开链接);`--target "new:家庭照片"` 可指定其他名称。创建的频道 id 会保存在仓库中,因此只会创建一次。
其他目标:`--target me`(*收藏夹*)、`--target @频道` 或现有频道/群组的 id:

```powershell
infinityfs telegram-chats                          # 列出你的频道和群组及其 id
infinityfs migrate --backend telegram --target=-1001234567890
infinityfs migrate --backend telegram --target new # 迁移到新的私有频道
```

公开频道(`@名称`)也可以使用,但任何找到这个名称的人都能看到并下载(加密的)块。

#### S3(AWS、Backblaze B2、Cloudflare R2、Wasabi、MinIO…)

在服务商的控制台中创建一个存储桶,以及仅限该存储桶的访问密钥:

```powershell
$env:AWS_ACCESS_KEY_ID = "..."
$env:AWS_SECRET_ACCESS_KEY = "..."
infinityfs init --backend s3 --bucket my-bucket --region ap-east-1                      # AWS
infinityfs init --backend s3 --bucket my-bucket --endpoint https://s3.us-west-004.backblazeb2.com --region us-west-004
infinityfs init --backend s3 --bucket my-bucket --endpoint https://<account>.r2.cloudflarestorage.com --region auto
infinityfs init --backend s3 --bucket my-bucket --endpoint http://nas.local:9000         # MinIO
```

`--prefix 文件夹` 把所有内容存放在存储桶中的某个文件夹里(一个存储桶存放多个仓库)。使用 `--endpoint`
时,存储桶位于 URL 路径中(`服务器/存储桶`),适用于所有兼容服务;`--virtual-hosted` 则使用
`存储桶.服务器`。不提供 `--secret-key` 时会询问。

#### WebDAV(Nextcloud、ownCloud、Synology/QNAP、Koofr…)

```powershell
infinityfs init --backend webdav --url https://cloud.example.com/remote.php/dav/files/ana/InfinityFS --user ana
```

密码会被询问(或使用 `INFINITYFS_WEBDAV_PASSWORD`);在 Nextcloud 中最好使用**应用密码**(设置 › 安全)。
文件夹及其上级文件夹不存在时会自动创建。

在 S3 和 WebDAV 中,`init`(以及 `migrate`)会先写入、读取并删除一个测试对象,以便在密钥、密码或权限
有误时立即报错。凭据保存在本地索引中(与 Telegram 会话相同),**不会进入索引备份**:`restore` 时需要
再次提供。

### 版本和回收站

当文件被**替换**(通过 `put`、已挂载的驱动器、同步…)或被**删除**时,旧版本会被保留。由于块按内容
寻址,它只占用发生变化的块。默认保留每个文件的**最近 10 个版本**(`--keep 0` 关闭),也可以只保留最近
*N* 天的版本。空文件和用相同内容覆盖不会产生版本。历史会跟随重命名的文件夹;单独重命名的文件,其历史
留在旧路径下(Word 等编辑器保存时会重命名原文件)。

```powershell
infinityfs versions list /docs/contract.docx        # 带 id 的旧版本
infinityfs versions get 42 C:\Temp\                  # 下载版本 42
infinityfs versions restore 42                       # 把文件恢复到该版本(当前内容变成一个版本)
infinityfs versions restore 42 --to "/docs/contract (old).docx"
infinityfs trash                                     # 可以恢复的已删除文件
infinityfs versions policy --keep 20 --max-days 90   # 保留策略
infinityfs trash --empty; infinityfs gc              # 永久删除并释放空间
```

**在应用中**,**回收站** 按钮位于文件列表上方的工具栏,在 **版本** 旁边。它显示从当前文件夹删除的文件
(勾选 **整个仓库** 可查看全部);选中后点击 **恢复** 或 **永久删除**。**在命令行中**,`infinityfs trash`
列出已删除的文件及其 id,`infinityfs versions restore <id>` 可恢复其中一个。

在挂载的驱动器或文件夹中删除也是一样:文件进入 InfinityFS 的回收站,而不是 Windows、macOS 或 Linux 的
回收站。在 Windows 上,资源管理器可能提示删除是永久性的,但只要仍在保留期内,文件仍可从 InfinityFS 的回收站
恢复。

### 文件夹同步

```powershell
infinityfs sync C:\Users\me\Documents /Documents              # 双向
infinityfs sync C:\Users\me\Documents /Documents --dry-run    # 只显示将要做什么
infinityfs sync D:\Photos /Photos --mode push --delete        # 镜像:主电脑
infinityfs sync C:\Work /Work --every 300                     # 每 5 分钟重复一次,直到 Ctrl+C
```

同步会把两边与上次运行后的状态(保存在 `<repo>/sync/`)进行比较:

- **`two-way`**(默认):每一边的修改(包括删除)都会同步到另一边。如果同一个文件在两边都被修改,
  不会丢失任何东西:本地副本会变成 `名称 (conflito YYYY-MM-DD HHMM).ext`,两个版本都会出现在两边。
- **`push`** / **`pull`**:以一边为主;加上 `--delete` 时,目标会成为源的镜像。

只有大小或日期变化时才会重新读取本地文件。同步在仓库中替换或删除的内容仍可在版本和回收站中找到。
在另一台电脑上执行同样的命令会下载全部内容并继续同步:仓库就像一个加密的云文件夹。

### 更改目标(迁移)

`migrate` 把仓库移到另一个位置(另一个 Telegram 聊天、另一个文件夹或另一种后端),按原样复制块
(保持加密;无需解密):

```powershell
infinityfs migrate --backend telegram --target=-1001234567890   # 收藏夹 → 私有频道
infinityfs migrate --backend local --path E:\InfinityBlocks       # Telegram → 外部硬盘
infinityfs migrate --backend s3 --bucket my-bucket --endpoint https://s3.us-west-004.backblazeb2.com --region us-west-004
infinityfs migrate --backend telegram --api-id 123456 --target=-100…  # 文件夹 → Telegram(先执行 `login --api-id …`)
```

- 在 Telegram 聊天之间,块以每批 100 个的方式**转发**,无需下载和重新上传。
- 索引只在最后才切换到新位置。如果迁移中断,重新执行命令即可:它会从中断处继续,在此之前仓库仍使用
  旧位置。
- 最后,一份新的索引备份会发送到新位置(`restore` 会开始使用它)。
- `--delete-old` 会在成功完成后删除旧位置中的块和索引备份。

在桌面应用中:仓库卡片上的 **更改目标…** 按钮。

### 挂载

#### Windows(WinFsp)

1. 安装 WinFsp:<https://winfsp.dev/rel/>(或 `winget install WinFsp.WinFsp`)。
2. 用 `infinityfs mount T:` 挂载(或应用中的 **挂载** 按钮)。

驱动器在资源管理器中显示,容量为 1 PB。可以像平常一样复制、打开、编辑、重命名和删除文件。
**Ctrl+C** 卸载驱动器并等待上传完成。

#### Linux(FUSE)

```bash
sudo apt install fuse3
mkdir -p ~/InfinityFS
infinityfs mount ~/InfinityFS
```

适用于任何程序(文件管理器、`cp`、`rsync`、视频播放器)。**Ctrl+C**(或 `kill`/SIGTERM,便于配合
systemd)卸载并等待上传。`--allow-other` 允许其他用户访问(需要在 `/etc/fuse.conf` 中设置
`user_allow_other`)。

#### macOS(macFUSE)

macOS 没有内置 FUSE。挂载使用 [macFUSE](https://macfuse.github.io),而且它是**可选的**:发布的安装包
以弱链接方式链接 libfuse,因此没有 macFUSE 也能打开,只有 **挂载**(或 `infinityfs mount`)会要求安装它。

1. 安装 macFUSE:`brew install --cask macfuse`(或使用官网的安装程序)。
2. 在 **系统设置 › 隐私与安全性** 中允许系统扩展并重启。在 **Apple Silicon** 上,需要先在恢复模式中
   启用**降低安全性**(关机,按住电源键 › 选项 › 启动安全性实用工具 › *降低安全性* ›
   *允许用户管理来自已知开发者的内核扩展*)。macOS 15.4 及更新版本上的新版 macFUSE 还提供不使用内核
   扩展的模式(FSKit);请参阅其文档。
3. 在应用中(**挂载**)或用 `infinityfs mount ~/InfinityFS` 挂载。

文件夹会在访达中显示为 **InfinityFS**,不会产生访达的 `._*` 文件(`noappledouble`)。

**FUSE-T**([fuse-t.org](https://www.fuse-t.org)):一个不使用内核扩展的替代方案(使用本地 NFS 服务器),
兼容 libfuse 的 API。`fuser` 通过 `pkg-config` 以 `fuse` 为名查找 libfuse,而 FUSE-T 安装的是
`fuse-t.pc`:你需要在 `PKG_CONFIG_PATH` 中放一个指向 `libfuse-t` 的 `fuse.pc`。**未经测试。**

#### 与普通磁盘的区别

- 在所有系统上,名称都**不区分大小写**(索引是共用的)。
- 不保存权限(NTFS 或 Unix)、所有者、链接和手动设置的日期:在 Linux 和 macOS 上,一切都属于挂载驱动器
  的用户(`644`/`755`)。
- 编辑大文件时,在上传完成之前,本地磁盘需要有同样大小的可用空间。
- 驱动器挂载期间,仓库对修改索引的命令(`put`、`rm`、`mv`、`mkdir`、`gc`、`backup`、`restore`)加锁;
  `ls`、`get`、`info` 和 `verify` 仍然可用。

#### 挂载时的缓存选项

| 选项 | 默认值 | 作用 |
| --- | --- | --- |
| `--cache-mib` | 256 | 已解密块的内存缓存 |
| `--disk-cache-mib` | 4096 | 加密块的磁盘缓存(`0` 关闭) |
| `--readahead` | 2 | 顺序读取时预先下载的块数(`0` 关闭) |

`infinityfs cache` 显示磁盘缓存的占用;`infinityfs cache --clear` 清空它。

### 在另一台电脑上恢复

只需要后端和密码短语:

```powershell
# 本地后端(例如外部硬盘现在显示为 E:)
infinityfs restore --backend local --path E:\InfinityBlocks

# S3 / WebDAV:与 init 相同的选项
infinityfs restore --backend s3 --bucket my-bucket --region ap-east-1
infinityfs restore --backend webdav --url https://cloud.example.com/remote.php/dav/files/ana/InfinityFS --user ana

# Telegram:第一条命令保存设置;登录后再执行一次
infinityfs restore --backend telegram --api-id 123456 --target me
infinityfs login
infinityfs restore
```

上次备份之后的修改不会出现在恢复的索引中(它们的块作为“孤儿”留在后端,`gc` 会删除它们)。恢复后请运行
`infinityfs verify`。

### 命令参考

| 命令 | 作用 |
| --- | --- |
| `init` | 创建仓库(后端、密码短语、块大小、压缩) |
| `login [--phone +…]` | 登录 Telegram(二维码或验证码)并保存会话 |
| `telegram-chats` | 列出你的频道和群组(用于选择私有频道作为目标) |
| `migrate --backend … [--delete-old]` | 复制全部内容以更改块的存放位置(可续传) |
| `put <源…> --dest /文件夹` | 上传文件/文件夹(重复的块不会再次上传) |
| `get <路径> [目标]` | 下载文件或文件夹并校验哈希 |
| `ls [前缀] [-l]` | 列出文件 |
| `mv <源> <目标>` | 重命名/移动(仅元数据) |
| `mkdir <路径>` | 新建文件夹 |
| `rm <路径…>` | 从索引中删除(进入回收站) |
| `sync <文件夹> [/文件夹] [--mode two-way\|push\|pull] [--delete] [--dry-run] [--every s]` | 将本地文件夹与仓库文件夹同步 |
| `versions list\|get\|restore\|rm\|policy` | 文件的旧版本和保留策略 |
| `trash [前缀] [--empty]` | 可以恢复的已删除文件 |
| `gc` | 从后端删除不再被任何文件或版本使用的块 |
| `verify [前缀]` | 下载并校验所有块 |
| `info` | 统计信息,以及去重/压缩节省的空间 |
| `mount [T: \| 文件夹] [缓存选项]` | 挂载为 Windows 驱动器或 Linux/macOS 文件夹 |
| `cache [--clear]` | 显示或清空磁盘上的块缓存 |
| `backup [--force]` | 发送加密的索引备份(修改后自动进行) |
| `restore [--backend …] [--force]` | 从后端恢复索引 |

全局选项 `--no-backup` 对单条命令关闭自动备份;`--repo <文件夹>` 选择仓库。

环境变量:`INFINITYFS_REPO`(仓库文件夹)、`INFINITYFS_PASSPHRASE`(不询问密码短语;在共用电脑上要
小心)、`TG_API_ID`、`TG_API_HASH`、`AWS_ACCESS_KEY_ID`、`AWS_SECRET_ACCESS_KEY`、`AWS_REGION`、
`INFINITYFS_WEBDAV_USER`、`INFINITYFS_WEBDAV_PASSWORD`。

## 编译

通用要求:[Rust](https://rustup.rs) 1.89 及以上。桌面应用还需要 [Node.js](https://nodejs.org) 20 及以上。

**Windows**:Visual Studio Build Tools(C++)和 **libclang**,后者用于生成 WinFsp 的绑定。Build Tools
已自带 libclang;只需指定它的路径:

```powershell
$env:LIBCLANG_PATH = "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\Llvm\x64\bin"
cargo build --release      # 程序位于 target\release\infinityfs.exe
```

即使没有安装 WinFsp,程序也能运行(DLL 按需加载);只有 `mount` 需要它。

**Linux**:C 编译器,以及用于挂载的 `fuse3` 软件包(不需要 `libfuse-dev`):

```bash
sudo apt install build-essential fuse3
cargo build --release      # 程序位于 target/release/infinityfs
```

**macOS**(11 Big Sur 或更新版本):Xcode 命令行工具(`xcode-select --install`):

```bash
cargo build --release                       # 不含挂载;不需要 macFUSE
cargo build --release --features macfuse    # 含挂载;编译时需要 macFUSE
```

使用 `--features macfuse` 时,除非像发布版那样以弱链接方式链接 libfuse
(`RUSTFLAGS="-C link-arg=-Wl,-weak-lfuse"`),否则程序只有在安装了 macFUSE 时才能运行。

CLI 的 *features*:`telegram`、`http`(S3 和 WebDAV)、`mount`,以及 macOS 上的 `macfuse`。不含虚拟驱动器
的示例(不需要 libclang):
`cargo build --release -p infinityfs-cli --no-default-features --features telegram,http`。

**桌面应用**:在 Linux 上先安装 WebView 库
(`sudo apt install libwebkit2gtk-4.1-dev libxdo-dev libssl-dev librsvg2-dev`);Windows 和 macOS 系统
已自带 WebView。

```bash
cd crates/infinityfs-gui
npm install
npm run tauri dev                              # 开发模式,自动重新加载
npm run tauri build                            # Windows 上为 NSIS;Linux 上为 .deb/AppImage
npm run tauri build -- --bundles dmg           # macOS(挂载需加 --features macfuse)
```

## ⚠️ 注意事项

- **没有密码短语就无法恢复数据。** 没有“忘记密码”功能。
- **索引可以从后端恢复到最后一次备份的时间点。** `infinityfs info` 会显示备份时间。仍在虚拟驱动器
  上传队列中的文件,在发送之前只存在于本地磁盘(`staging`)上。
- 清单头部会向服务商暴露 scrypt 盐和仓库参数(它们不是秘密),以及索引的大致大小。
- **`telegram.session` 拥有你 Telegram 账号的完全访问权限。** 请保护好这个文件夹。出于同样的原因,
  在 S3/WebDAV 中请使用**仅限**该存储桶/文件夹的密钥或应用密码:它们保存在本地索引中(不在索引备份里)。
- 版本保留着文件以前的内容:删除文件**不会**删除其数据,直到版本超出保留期(或 `trash --empty`)
  并运行 `gc`。
- 本地索引和 `staging` 文件夹在你的磁盘上是**明文**;后端和磁盘缓存中的块是加密的。如果电脑由多人
  共用,请使用 BitLocker、LUKS 或 FileVault。
- 启用自动打开后,仓库的密码短语会保存在系统保管库中(Windows 凭据管理器或 macOS 钥匙串):任何能使用
  你的用户账户的人都可以不输入密码短语就打开仓库。在共用电脑上请关闭此选项。
- Telegram 不提供 SLA 或存储保证,账号也可能被限制或封禁。**不要把它作为任何重要内容的唯一副本。**
- 使用时必须遵守 Telegram 的[服务条款](https://telegram.org/tos)和 API 条款。

## 路线图

| 版本 | 内容 | 状态 |
| --- | --- | --- |
| v0.1 | 存储引擎:块、加密、去重、SQLite、CLI、本地和 Telegram 后端 | ✅ |
| v0.2 | Windows 虚拟驱动器(WinFsp)、文件夹、带内存缓存的部分读取、后台上传 | ✅ |
| v0.3 | 索引加密备份到后端(自动,3 个快照)并可从中恢复 | ✅ |
| v0.4 | 磁盘缓存(加密)、面向流媒体的预读、Linux 上的 FUSE | ✅ |
| v0.5 | 桌面应用(Tauri + React)和传输监视器 | ✅ |
| v1.0 | 多种后端(S3、WebDAV)、同步和版本 | ✅ |
| v1.1 | 二维码登录 Telegram、自动创建私有频道、托盘、开机启动、macOS、三个系统的安装包以及 9 种语言的界面 | ✅ |
| v1.2 | 按内容切分的块 (FastCDC):编辑文件时只重新上传改动的部分 | ✅ |
| v1.3 | 自适应上传和批量清理历史版本 | ✅ |
| v1.4 | ML-DSA-65 · 签名更新和回滚 | 🧪 |
| 下一步 | 在 macOS 上真实测试挂载、原生按需文件(Windows 的 Cloud Files、macOS 的 File Provider) | 🔜 |

## 测试与 CI

```bash
cargo test                                                        # CLI 和库
cd crates/infinityfs-gui && npm run build && cargo test -p infinityfs-gui   # 应用
```

虚拟驱动器的逻辑(`infinityfs-vfs/tests`)无需 WinFsp 或 FUSE 即可测试。CI(GitHub Actions)在 Windows、
Linux 和 macOS 上运行测试和 clippy,在三个系统上构建应用(在 macOS 上还会安装 macFUSE 构建挂载功能),
并在 Linux 上进行**真实的 FUSE 挂载**(`scripts/fuse-smoke.sh`):在挂载的文件夹中复制、编辑、重命名和
删除文件,重新挂载并检查内容,包括在后端不可达时只从磁盘缓存读取。在 macOS 上没有真正测试挂载,因为
CI 服务器上无法允许 macFUSE 扩展。

S3 和 WebDAV 后端通过测试中内置的模拟服务器(会校验 SigV4 签名和 WebDAV 规则)进行测试,在 CI 中还会用
真实服务器(`rclone serve s3` 和 `rclone serve webdav`)测试。要用你自己的服务器测试:
`INFINITYFS_TEST_S3="https://endpoint|bucket|密钥|秘密"` 或
`INFINITYFS_TEST_WEBDAV="https://服务器/文件夹|用户|密码"`,然后运行
`cargo test -p infinityfs-backends --test http_backends`。

每个 `v*` 标签都会运行 `.github/workflows/release.yml`,它会构建 Windows(NSIS)、Linux(在 Ubuntu 22.04
上构建的 .deb 和 AppImage,以便在较新的发行版上运行)和 macOS(通用 .dmg,并测试无 macFUSE 时能否启动)
的安装包,以及各系统的 CLI 和 `SHA256SUMS.txt`,并附加到该标签的发布中。

## 许可证

[MIT](LICENSE)。

[grammers]: https://codeberg.org/Lonami/grammers
