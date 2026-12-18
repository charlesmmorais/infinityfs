# InfinityFS

[![CI](https://github.com/charlesmmorais/infinityfs/actions/workflows/ci.yml/badge.svg)](https://github.com/charlesmmorais/infinityfs/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/charlesmmorais/infinityfs)](https://github.com/charlesmmorais/infinityfs/releases)
[![Licence : MIT](https://img.shields.io/badge/licence-MIT-blue)](LICENSE)
![Windows | Linux | macOS](https://img.shields.io/badge/plateformes-Windows%20%7C%20Linux%20%7C%20macOS-555)

[Português](README.md) · [English](README.en.md) · [Español](README.es.md) · **Français** ·
[Italiano](README.it.md) · [Deutsch](README.de.md) · [Русский](README.ru.md) · [日本語](README.ja.md) ·
[中文](README.zh-CN.md)

Système de fichiers virtuel **chiffré** et **indépendant du fournisseur**, écrit en Rust. Vos
fichiers deviennent des blocs chiffrés qui peuvent être stockés dans un dossier ou un disque externe,
sur **Telegram**, dans n'importe quel **S3** (AWS, Backblaze B2, Cloudflare R2, Wasabi, MinIO…) ou
sur un serveur **WebDAV** (Nextcloud, ownCloud, NAS…), et vous passez de l'un à l'autre quand vous
voulez. Le dépôt apparaît comme un **lecteur sous Windows** ou un **dossier sous Linux et macOS**,
ou s'utilise depuis l'application de bureau et la ligne de commande.

> [!WARNING]
> **N'utilisez Telegram que comme seconde sauvegarde ou pour des fichiers que vous acceptez de
> perdre.** Les blocs sont chiffrés, donc personne ne lit le contenu, mais rien ne garantit qu'ils y
> resteront : Telegram n'est pas un service de stockage, n'offre aucun SLA et peut limiter, bloquer ou
> supprimer le compte (et les blocs avec) à tout moment. Pour la copie principale, préférez un dossier,
> un disque externe, S3 ou WebDAV.

## Fonctionnalités

- **Chiffrement de bout en bout** : AES-256-GCM avec une clé dérivée de votre phrase secrète
  (scrypt). Le fournisseur ne voit que des blocs opaques aux noms aléatoires.
- **Quatre backends**, avec **migration** de l'un à l'autre sans rien déchiffrer : dossier
  local/disque externe, Telegram (canal privé créé automatiquement), S3 et WebDAV.
- **Déduplication et compression** : les blocs sont découpés selon le contenu (FastCDC), donc modifier un gros fichier ne renvoie que la partie changée ; les blocs répétés ne sont envoyés qu'une fois ; zstd avant le
- **[Envois adaptatifs et suppression groupée des versions](docs/uploads.md)** · [v1.3.0](CHANGELOG.md)
- **[Mises à jour signées et restauration](docs/updates.md)** · ML-DSA-65 · Installez manuellement la première version 1.4. Dans la liste des dépôts, ouvrez **Mises à jour** pour préparer automatiquement les versions signées de l’interface.
  chiffrement.
- **Lecteur virtuel** : WinFsp sous Windows, FUSE sous Linux, macFUSE sous macOS. Écriture locale
  immédiate et envoi en arrière-plan, repris si le programme plante.
- **Lecture à la demande** avec cache en mémoire, cache sur disque (chiffré) et lecture anticipée
  pour la vidéo.
- **Versions et corbeille** : les fichiers remplacés ou supprimés restent récupérables.
- **Synchronisation de dossiers** dans les deux sens, avec gestion des conflits.
- **Reprise après sinistre** : l'index est aussi stocké, chiffré, sur le backend ; avec le backend
  et la phrase secrète, vous reconstruisez tout sur un autre ordinateur.
- **Application de bureau** (Tauri + React) avec explorateur de fichiers, moniteur de transferts,
  zone de notification et démarrage automatique ; **CLI** complète.
- **Paquets prêts à l'emploi** pour Windows, Linux et macOS (Intel et Apple Silicon).

## Démarrage rapide

**Application de bureau** : téléchargez le paquet de votre système dans les
[releases](https://github.com/charlesmmorais/infinityfs/releases) (voir [Installation](#installation)),
ouvrez **InfinityFS**, cliquez sur **Nouveau dépôt**, choisissez où stocker les blocs et définissez
la phrase secrète. Ensuite, il suffit de glisser des fichiers dans la fenêtre ou de cliquer sur
**Monter**.

**Ligne de commande** :

```bash
infinityfs init --backend local --path /mnt/disque-externe/blocs   # crée le dépôt (demande la phrase secrète)
infinityfs put ~/Documents --dest /docs                            # envoie un dossier
infinityfs ls /docs                                                # liste
infinityfs get /docs/Documents ~/Restaure                          # télécharge
infinityfs mount ~/InfinityFS                                      # monte comme dossier (T: sous Windows)
```

> Pour l'instant, les messages de la ligne de commande sont en portugais ; l'application de bureau
> suit la langue du système.

## Pourquoi ne pas simplement utiliser un « disque illimité sur Telegram » ?

- **Vos données sont chiffrées avant de quitter votre ordinateur.** Ni le fournisseur ni une
  personne qui pirate le compte ne peut lire le contenu, et les noms des blocs sont des HMAC : on ne
  peut même pas savoir si vous stockez un fichier connu.
- **Intégrité vérifiée** : chaque bloc est authentifié (GCM) et contrôlé par SHA-256 ; remplacer ou
  corrompre un bloc est détecté.
- **Fournisseur interchangeable** : le moteur ne connaît que le trait `StorageBackend`. Si Telegram
  change ses règles, `migrate` copie tout vers un bucket S3, un dossier WebDAV ou un disque.
- **Rien ne se perd par erreur** : les fichiers remplacés ou supprimés deviennent des versions
  précédentes.
- **Open source** : aucun exécutable tiers avec accès à votre compte.

## Architecture

### Vue d'ensemble

```mermaid
flowchart TB
    subgraph Interfaces
        GUI["infinityfs-gui<br/>Tauri + React"]
        CLI["infinityfs-cli<br/>binaire infinityfs"]
    end
    APP["infinityfs-app<br/>dépôts, montage, sauvegarde périodique,<br/>migration, synchronisation"]
    VFS["infinityfs-vfs<br/>Vfs portable + adaptateurs"]
    CORE["infinityfs-core<br/>moteur : codec, clés, index SQLite,<br/>caches, versions, sauvegarde de l'index"]
    BACK["infinityfs-backends<br/>trait StorageBackend"]
    OS["WinFsp · FUSE · macFUSE"]
    STORE[("Dossier/disque · Telegram · S3 · WebDAV")]

    GUI --> APP
    CLI --> APP
    APP --> VFS
    APP --> CORE
    APP --> BACK
    VFS --> CORE
    VFS --> OS
    CORE -->|blocs chiffrés| BACK
    BACK --> STORE
```

| Crate | Rôle |
| --- | --- |
| `infinityfs-core` | Moteur : codec (zstd + AES-GCM), clés (scrypt), index SQLite avec dossiers, déduplication, caches en mémoire et sur disque, versions, vérification, GC, sauvegarde de l'index, verrou du dépôt |
| `infinityfs-backends` | `LocalBackend` (dossier/disque/NAS), `TelegramBackend` (MTProto via [grammers]), `S3Backend` (signature SigV4 maison) et `WebDavBackend` (reqwest + rustls) |
| `infinityfs-vfs` | Couche portable `Vfs` (chemins, lecture aléatoire, écriture via un fichier de préparation, file d'envoi), testable sans le système, et les adaptateurs `winfsp_fs` (Windows) et `fuse_fs` (Linux et macOS) |
| `infinityfs-app` | Logique partagée par la CLI et l'application : créer/ouvrir des dépôts, choisir le backend, cache, montage, sauvegarde périodique, migration et synchronisation |
| `infinityfs-cli` | Binaire `infinityfs` (clap) |
| `infinityfs-gui` | Application de bureau : backend Tauri dans `src-tauri/` (commandes qui appellent `infinityfs-app`), frontend React + TypeScript dans `src/` |
| `infinityfs-macfuse` | Pont vers `fuser` avec la libfuse de macFUSE (uniquement avec la feature `macfuse` sous macOS) |

### Parcours des données

```mermaid
flowchart LR
    F["fichier"] --> C["blocs de 2 à 32 Mio<br/>(découpe par contenu)"]
    C --> H["SHA-256"]
    H -->|déjà dans l'index| D["simple référence<br/>(déduplication)"]
    H -->|nouveau| Z["zstd"] --> E["AES-256-GCM"] --> B[("backend")]
    H --> I[("index SQLite<br/>fichier → blocs")]
```

Les blocs sont découpés selon le contenu (**FastCDC**) : le point de coupure ne dépend que des
64 derniers octets lus, donc insérer ou supprimer des données au milieu d'un fichier ne change que les
blocs de cette zone ; les autres restent identiques et sont dédupliqués. Avec la valeur par défaut de
32 Mio (`init --chunk-mib`), les blocs font de 2 à 32 Mio, environ 8 Mio en moyenne. Les dépôts créés
par des versions antérieures gardent des blocs fixes de 32 Mio, et `init --fixed-chunks` en crée
aussi un ainsi.

![Renvoi d'un fichier de 114 Mio modifié à deux endroits : 114,4 Mio avec des blocs fixes, 18,1 Mio avec FastCDC](docs/img/fastcdc-benchmark.png)

Le moteur adapte les envois à la latence. Les plafonds par défaut sont de 4 pour S3 et WebDAV, 2 pour le disque local et 1 pour Telegram. Définissez `INFINITYFS_UPLOAD_PARALLEL=1` avant le démarrage pour envoyer les blocs un par un. [Configuration et mesures (portugais)](docs/uploads.md)

Chaque bloc sur le backend a le format `"IFS1" | flags | nonce(12) | ciphertext+tag`. Le nom distant
est `HMAC-SHA256(sous-clé, SHA-256 du contenu)`, et ce nom sert aussi d'AAD à GCM : remplacer un bloc
par un autre chez le fournisseur fait échouer le déchiffrement. Sur Telegram, chaque bloc est un
document (jusqu'à 2000 Mio) dans une discussion ; sur S3 et WebDAV, un objet ; sur le backend local,
un fichier.

### Clés et chiffrement

```mermaid
flowchart LR
    P["phrase secrète"] --> S["scrypt<br/>N=2^15, r=8, p=1<br/>sel de 16 octets"]
    S --> K["clé maîtresse<br/>256 bits"]
    K --> A["AES-256-GCM<br/>contenu des blocs<br/>et instantanés de l'index"]
    K --> M["HMAC-SHA256<br/>sous-clé des noms"]
    K --> V["vérificateur<br/>détecte une mauvaise phrase secrète"]
```

La clé maîtresse n'est jamais écrite : elle est dérivée de la phrase secrète à chaque ouverture et
effacée de la mémoire quand elle n'est plus utilisée. Le vérificateur (un texte connu, chiffré)
permet de refuser une mauvaise phrase secrète avant de toucher au moindre bloc. Les dépôts peuvent
être créés sans chiffrement (pour des sauvegardes locales) ; les noms sont alors le SHA-256 brut.

**Ce que voit chaque partie :**

| | Contenu | Noms et dossiers | Tailles | Sel et paramètres |
| --- | --- | --- | --- | --- |
| Fournisseur (Telegram, S3, WebDAV…) | non | non | approximatives (blocs) | oui (en-tête du manifeste) |
| Cache sur disque (`<repo>/cache`) | non (blocs chiffrés) | non | oui | non |
| Index local (`index.db`) et `staging/` | fichiers en cours d'édition | oui | oui | oui |

### Index

L'index est une base SQLite dans `<repo>/index.db` avec les tables `chunks` (blocs uniques,
adressés par le SHA-256 de leur contenu, avec la référence sur le backend), `files` et `file_chunks`
(chaque fichier comme une suite de blocs), `dirs` (dossiers, y compris vides), `versions` et
`version_chunks` (versions précédentes et fichiers supprimés), `pending_uploads` (file d'envoi du
lecteur virtuel) et `meta` (backend, sel, vérificateur, taille des blocs, compression). Les chemins
sont comparés **sans tenir compte de la casse** sur tous les systèmes.

### Écriture via le lecteur virtuel (write-back)

Les blocs sur le backend sont immuables et l'envoi est lent : le lecteur écrit donc d'abord sur le
disque local :

```mermaid
sequenceDiagram
    participant P as Programme
    participant V as Vfs
    participant S as staging/ (local)
    participant Q as file d'envoi
    participant B as backend
    P->>V: ouvre et écrit
    V->>S: copie le fichier à la 1re écriture
    P->>V: lectures et écritures (vitesse du disque)
    P->>V: ferme
    V->>S: devient un instantané
    V->>Q: enregistré dans SQLite (pending_uploads)
    Note over P,V: le fichier affiche déjà la bonne taille
    Q->>B: chiffre et envoie les blocs en arrière-plan
    Q->>S: supprime l'instantané après l'envoi
```

Si le programme plante, la file est **reprise** à l'ouverture suivante.

### Lecture : cache à deux niveaux et lecture anticipée

```mermaid
flowchart LR
    R["lecture"] --> M{"cache en mémoire<br/>blocs déchiffrés<br/>256 Mio"}
    M -->|absent| D{"cache sur disque<br/>blocs chiffrés<br/>4 Gio, LRU"}
    D -->|absent| B[("backend")]
```

- Les lectures ne téléchargent que les blocs nécessaires ; des lectures simultanées du même bloc
  attendent un **seul** téléchargement.
- Le **cache sur disque** conserve les blocs tels qu'ils sont arrivés du backend (**chiffrés**),
  survit aux redémarrages et écarte les copies corrompues.
- **Lecture anticipée** : en lecture séquentielle (vidéo, copie, `cat`), les blocs suivants (2 par
  défaut) sont téléchargés en parallèle. Les sauts (avancer dans une vidéo) ne déclenchent pas de
  téléchargements supplémentaires.

### Sauvegarde de l'index et reprise après sinistre

Sans l'index, les blocs sur le backend ne sont que du bruit chiffré. C'est pourquoi l'index va lui
aussi sur le backend :

- Après chaque commande qui modifie l'index (et toutes les 5 minutes quand le lecteur est monté), un
  **instantané chiffré** de la base SQLite est envoyé, découpé en parties comme n'importe quel
  fichier. Si rien n'a changé, rien n'est envoyé.
- Un unique objet nommé, le **manifeste** (`ifsmanifest`), pointe vers les **3 instantanés les plus
  récents**. Il commence par un en-tête en clair contenant uniquement ce qu'il faut pour dériver la
  clé (sel, vérificateur, paramètres) ; la liste des instantanés est chiffrée.
- `infinityfs restore` trouve le manifeste, vérifie la phrase secrète, télécharge l'instantané
  intact le plus récent (ou le précédent s'il est corrompu) et recrée `index.db`.

### Le dépôt sur le disque

```text
<repo>/                      par défaut : %APPDATA%\InfinityFS\default (Windows),
│                            ~/.local/share/InfinityFS/default (Linux),
│                            ~/Library/Application Support/InfinityFS/default (macOS)
├── index.db                 index SQLite
├── staging/                 fichiers en cours d'édition ou en attente d'envoi
├── cache/                   cache sur disque (blocs chiffrés)
├── sync/                    état des synchronisations de dossiers
├── telegram.session         session Telegram (backend Telegram uniquement)
└── repo.lock                verrou : un programme à la fois
```

## Installation

Les [releases](https://github.com/charlesmmorais/infinityfs/releases) proposent des paquets prêts à
l'emploi :

| Système | Application de bureau | Ligne de commande seule |
| --- | --- | --- |
| Windows (x64) | `InfinityFS_<version>_windows_x64-setup.exe` | `infinityfs-cli_<version>_windows_x64.zip` |
| Linux (x86_64) | `infinityfs_<version>_amd64.deb` ou `InfinityFS_<version>_x86_64.AppImage` | `infinityfs-cli_<version>_linux_x86_64.tar.gz` |
| macOS (Intel et Apple Silicon) | `InfinityFS_<version>_macos_universal.dmg` | `infinityfs-cli_<version>_macos_universal.tar.gz` |

Le fichier `SHA256SUMS.txt` de chaque release permet de vérifier les téléchargements.

Pour monter comme lecteur/dossier, installez aussi [WinFsp](https://winfsp.dev/rel/) (Windows), le
paquet `fuse3` (Linux) ou [macFUSE](https://macfuse.github.io) (macOS). Sans eux, tout le reste
fonctionne ; seul le montage est indisponible.

### macOS : ouvrir l'application non signée

Les paquets macOS **ne sont ni signés ni notarisés par Apple** (cela exige un compte développeur
payant) : Gatekeeper bloque donc la première ouverture. Pour l'ouvrir :

- glissez **InfinityFS** dans Applications, faites **clic droit › Ouvrir** et confirmez avec
  **Ouvrir**. Sous macOS 15 ou plus récent, si l'option n'apparaît pas, essayez de l'ouvrir une fois
  puis utilisez **Réglages Système › Confidentialité et sécurité › Ouvrir quand même** ; ou
- retirez la quarantaine dans le Terminal :

```bash
xattr -dr com.apple.quarantine /Applications/InfinityFS.app
xattr -d com.apple.quarantine ./infinityfs      # la CLI, après extraction du .tar.gz
```

## Utilisation

### Application de bureau

Ouvrez **InfinityFS**. L'écran d'accueil liste les dépôts du dossier par défaut et ceux que vous
ajoutez avec **Ajouter un existant**. Depuis cet écran, vous pouvez :

- **créer des dépôts** (dossier local/disque externe, Telegram, S3 ou WebDAV, avec ou sans
  chiffrement) et **vous connecter à Telegram** (par **QR code** ou téléphone et code, avec le mot
  de passe de la validation en deux étapes) sans passer par le terminal. Sur Telegram, les blocs
  sont stockés par défaut dans un **nouveau canal privé** (« InfinityFS » ou le nom de votre choix),
  créé automatiquement dans votre compte ;
- **ouvrir** un dépôt avec sa phrase secrète et parcourir les fichiers : envoyer des fichiers et des
  dossiers (boutons ou **glisser-déposer** dans la fenêtre), télécharger, créer des dossiers,
  renommer et supprimer ;
- afficher les **versions** d'un fichier (double-clic) pour en télécharger ou en restaurer une, et
  récupérer des fichiers supprimés dans la **corbeille** ;
- **synchroniser un dossier** de l'ordinateur avec un dossier du dépôt (avec simulation possible) ;
- **monter** le dépôt comme lecteur (en choisissant la lettre) ou comme dossier, en un clic ;
- suivre le **moniteur de transferts** : vitesse en temps réel (graphique des 90 dernières
  secondes), envois et téléchargements avec progression et temps restant, file d'envoi,
  déduplication, succès du cache et journal des événements ;
- rester dans la **zone de notification** : fermer la fenêtre ne démonte pas le lecteur. Dans
  **Maintenance › Démarrage et zone de notification**, vous pouvez **démarrer avec le système** et
  ouvrir et monter un dépôt automatiquement (la phrase secrète est conservée dans le Gestionnaire
  d'identification de Windows ou le Trousseau de macOS, jamais dans un fichier ; sous Linux, dans le
  trousseau du noyau, jusqu'au redémarrage) ;
- dans **Maintenance** : vérifier l'intégrité, régler la conservation des versions, libérer de
  l'espace (GC), vider le cache sur disque et envoyer la sauvegarde de l'index.

En quittant (**Quitter** dans le menu de la zone de notification, ou en fermant la fenêtre quand
l'option est désactivée) avec un dépôt ouvert, l'application démonte le lecteur, attend les envois en
cours (ou quitte sans attendre : ils reprennent à la prochaine ouverture) et envoie la sauvegarde de
l'index. Un dépôt ne peut être ouvert que dans un seul programme à la fois (l'application, `mount`
ou une commande qui modifie l'index).

### Ligne de commande : backends

#### Dossier local ou disque externe

```powershell
infinityfs init --backend local --path D:\InfinityBlocks
infinityfs put C:\Users\moi\Documents --dest /backup
infinityfs ls /backup
infinityfs get /backup/Documents C:\Restaure
infinityfs verify
infinityfs info
```

#### Telegram

1. Créez un `api_id` et un `api_hash` sur <https://my.telegram.org> › *API development tools*.
2. Initialisez et connectez-vous (une seule fois) :

```powershell
$env:TG_API_ID = "123456"
$env:TG_API_HASH = "abcdef..."
infinityfs init --backend telegram --target new     # crée le canal privé « InfinityFS »
infinityfs login                                    # QR code dans le terminal ; ou --phone +33600000000
infinityfs put .\Projets --dest /projets
```

`login` affiche un **QR code** : sur le téléphone, ouvrez Telegram › Paramètres › Appareils ›
Associer un appareil et visez avec l'appareil photo (le code se renouvelle tout seul). Sans
appareil photo, utilisez `login --phone +…` pour vous connecter avec le code envoyé dans
l'application. La validation en deux étapes est demandée dans les deux cas.

`--target new` crée dans votre compte un **canal privé** nommé « InfinityFS » (vous comme seul
membre, sans lien public), à la première utilisation après la connexion ; `--target "new:Photos de
famille"` choisit un autre nom. L'id du canal créé est enregistré dans le dépôt : il n'est donc créé
qu'une fois. Autres destinations : `--target me` (*Messages enregistrés*), `--target @canal` ou l'id
d'un canal/groupe existant :

```powershell
infinityfs telegram-chats                          # liste vos canaux et groupes, avec l'id de chacun
infinityfs migrate --backend telegram --target=-1001234567890
infinityfs migrate --backend telegram --target new # déplace vers un nouveau canal privé
```

Les canaux publics (`@nom`) fonctionnent aussi, mais toute personne qui trouve le nom voit et
télécharge les blocs (chiffrés).

#### S3 (AWS, Backblaze B2, Cloudflare R2, Wasabi, MinIO…)

Créez un bucket et une clé d'accès limitée à ce bucket dans la console du fournisseur :

```powershell
$env:AWS_ACCESS_KEY_ID = "..."
$env:AWS_SECRET_ACCESS_KEY = "..."
infinityfs init --backend s3 --bucket mon-bucket --region eu-west-3                     # AWS
infinityfs init --backend s3 --bucket mon-bucket --endpoint https://s3.us-west-004.backblazeb2.com --region us-west-004
infinityfs init --backend s3 --bucket mon-bucket --endpoint https://<compte>.r2.cloudflarestorage.com --region auto
infinityfs init --backend s3 --bucket mon-bucket --endpoint http://nas.local:9000        # MinIO
```

`--prefix dossier` range tout dans un dossier du bucket (plusieurs dépôts dans le même bucket). Avec
`--endpoint`, le bucket est placé dans le chemin de l'URL (`serveur/bucket`), ce qui fonctionne avec
tous les services compatibles ; `--virtual-hosted` utilise `bucket.serveur`. Sans `--secret-key`,
la clé est demandée.

#### WebDAV (Nextcloud, ownCloud, Synology/QNAP, Koofr…)

```powershell
infinityfs init --backend webdav --url https://nuage.exemple.com/remote.php/dav/files/ana/InfinityFS --user ana
```

Le mot de passe est demandé (ou `INFINITYFS_WEBDAV_PASSWORD`) ; sur Nextcloud, préférez un **mot de
passe d'application** (Paramètres › Sécurité). Le dossier et ses parents sont créés s'ils
n'existent pas.

Sur S3 et WebDAV, `init` (et `migrate`) écrit, lit et supprime un objet de test avant de continuer,
pour échouer tôt si la clé, le mot de passe ou les permissions sont incorrects. Les identifiants
sont conservés dans l'index local (comme la session Telegram) et **ne vont pas dans la sauvegarde de
l'index** : lors d'un `restore`, indiquez-les à nouveau.

### Versions et corbeille

Quand un fichier est **remplacé** (par `put`, via le lecteur monté, par la synchronisation…) ou
**supprimé**, la version précédente est conservée. Comme les blocs sont adressés par leur contenu,
elle ne coûte que les blocs qui ont changé. Par défaut, les **10 versions** les plus récentes de
chaque fichier sont conservées (`--keep 0` désactive), éventuellement seulement celles des *N*
derniers jours. Les fichiers vides et les réécritures au contenu identique ne créent pas de version.
L'historique suit les dossiers renommés ; celui d'un fichier renommé seul reste à l'ancien chemin
(des éditeurs comme Word enregistrent en renommant l'original).

```powershell
infinityfs versions list /docs/contrat.docx         # versions précédentes, avec id
infinityfs versions get 42 C:\Temp\                  # télécharge la version 42
infinityfs versions restore 42                       # rétablit le fichier (l'actuel devient une version)
infinityfs versions restore 42 --to "/docs/contrat (ancien).docx"
infinityfs trash                                     # fichiers supprimés récupérables
infinityfs versions policy --keep 20 --max-days 90   # conservation
infinityfs trash --empty; infinityfs gc              # supprime définitivement et libère l'espace
```

**Dans l'application**, le bouton **Corbeille** se trouve dans la barre au-dessus de la liste des
fichiers, à côté de **Versions**. Il affiche les fichiers supprimés du dossier courant (cochez **Tout le
dépôt** pour tous les voir) ; sélectionnez-les et cliquez sur **Récupérer**, ou sur **Supprimer
définitivement**. **En ligne de commande**, `infinityfs trash` liste les fichiers supprimés avec leur
identifiant, et `infinityfs versions restore <id>` en récupère un.

Supprimer sur le lecteur ou le dossier monté fonctionne de la même façon : le fichier va dans la
corbeille d'InfinityFS, pas dans la Corbeille de Windows, de macOS ou de Linux. Sous Windows,
l'Explorateur peut annoncer que la suppression est définitive, mais le fichier reste récupérable dans la
corbeille d'InfinityFS tant que la conservation le permet.

### Synchroniser des dossiers

```powershell
infinityfs sync C:\Users\moi\Documents /Documents              # dans les deux sens
infinityfs sync C:\Users\moi\Documents /Documents --dry-run    # montre seulement ce qui serait fait
infinityfs sync D:\Photos /Photos --mode push --delete         # miroir : l'ordinateur fait foi
infinityfs sync C:\Travail /Travail --every 300                # répète toutes les 5 min jusqu'à Ctrl+C
```

La synchronisation compare les deux côtés avec l'état de la dernière exécution (dans
`<repo>/sync/`) :

- **`two-way`** (par défaut) : les modifications de chaque côté vont vers l'autre, suppressions
  comprises. Si un même fichier a changé des deux côtés, rien ne se perd : la copie locale devient
  `nom (conflito AAAA-MM-JJ HHMM).ext` et les deux versions se retrouvent des deux côtés.
- **`push`** / **`pull`** : un côté fait foi ; avec `--delete`, la destination devient le miroir de
  la source.

Les fichiers locaux ne sont relus que si leur taille ou leur date a changé. Ce que la synchronisation
remplace ou supprime dans le dépôt reste récupérable dans les versions et la corbeille. Sur un autre
ordinateur, la même commande récupère tout et continue de synchroniser : le dépôt fonctionne comme un
dossier dans le nuage, chiffré.

### Changer de destination (migration)

`migrate` déplace le dépôt vers une autre destination (une autre discussion Telegram, un autre
dossier ou un autre backend), en copiant les blocs tels quels (chiffrés ; rien à déchiffrer) :

```powershell
infinityfs migrate --backend telegram --target=-1001234567890   # Messages enregistrés → canal privé
infinityfs migrate --backend local --path E:\InfinityBlocks       # Telegram → disque externe
infinityfs migrate --backend s3 --bucket mon-bucket --endpoint https://s3.us-west-004.backblazeb2.com --region us-west-004
infinityfs migrate --backend telegram --api-id 123456 --target=-100…  # dossier → Telegram (faites d'abord `login --api-id …`)
```

- Entre discussions Telegram, les blocs sont **transférés** par lots de 100, sans téléchargement ni
  nouvel envoi.
- L'index ne bascule vers la nouvelle destination qu'à la fin. Si la migration est interrompue,
  relancez la commande : elle reprend là où elle s'était arrêtée, et en attendant le dépôt continue
  de fonctionner sur l'ancienne destination.
- À la fin, une nouvelle sauvegarde de l'index est envoyée vers la nouvelle destination (`restore`
  l'utilise désormais).
- `--delete-old` supprime de l'ancienne destination les blocs et les sauvegardes de l'index une fois
  que tout s'est bien passé.

Dans l'application de bureau : bouton **Changer de destination…** sur la carte du dépôt.

### Montage

#### Windows (WinFsp)

1. Installez WinFsp : <https://winfsp.dev/rel/> (ou `winget install WinFsp.WinFsp`).
2. Montez avec `infinityfs mount T:` (ou avec le bouton **Monter** de l'application).

Le lecteur apparaît dans l'Explorateur avec 1 Po de capacité annoncée. Copiez, ouvrez, modifiez,
renommez et supprimez des fichiers normalement. **Ctrl+C** démonte et attend la fin des envois en
cours.

#### Linux (FUSE)

```bash
sudo apt install fuse3
mkdir -p ~/InfinityFS
infinityfs mount ~/InfinityFS
```

Fonctionne avec n'importe quel programme (gestionnaire de fichiers, `cp`, `rsync`, lecteurs vidéo).
**Ctrl+C** (ou `kill`/SIGTERM, pratique avec systemd) démonte et attend les envois. `--allow-other`
donne accès aux autres utilisateurs (nécessite `user_allow_other` dans `/etc/fuse.conf`).

#### macOS (macFUSE)

macOS n'a pas de FUSE natif. Le montage utilise [macFUSE](https://macfuse.github.io), qui est
**facultatif** : les paquets des releases lient libfuse de façon faible ; ils s'ouvrent donc
normalement sans macFUSE et seul **Monter** (ou `infinityfs mount`) demande de l'installer.

1. Installez macFUSE : `brew install --cask macfuse` (ou l'installeur de son site).
2. Autorisez l'extension système dans **Réglages Système › Confidentialité et sécurité** et
   redémarrez. Sur **Apple Silicon**, il faut d'abord activer la **sécurité réduite** dans Recovery
   (éteignez le Mac, maintenez le bouton d'alimentation › Options › Utilitaire Sécurité au
   démarrage › *Sécurité réduite* › *Autoriser la gestion des extensions de noyau par
   l'utilisateur*). Les versions récentes de macFUSE sous macOS 15.4+ proposent aussi un mode sans
   extension de noyau (FSKit) ; voir sa documentation.
3. Montez depuis l'application (**Monter**) ou avec `infinityfs mount ~/InfinityFS`.

Le dossier apparaît dans le Finder sous le nom **InfinityFS**, sans les fichiers `._*` du Finder
(`noappledouble`).

**FUSE-T** ([fuse-t.org](https://www.fuse-t.org)) est une alternative sans extension de noyau (elle
utilise un serveur NFS local) compatible avec l'API de libfuse. `fuser` cherche libfuse via
`pkg-config` sous le nom `fuse`, et FUSE-T installe `fuse-t.pc` : il faudrait un `fuse.pc` pointant
vers `libfuse-t` dans `PKG_CONFIG_PATH`. **Non testé.**

#### Différences avec un disque ordinaire

- Les noms **ne tiennent pas compte de la casse**, sur tous les systèmes (l'index est le même).
- Les permissions (NTFS ou Unix), le propriétaire, les liens et les dates définies à la main ne sont
  pas conservés : sous Linux et macOS, tout appartient à l'utilisateur qui a monté (`644`/`755`).
- Modifier un gros fichier exige autant d'espace libre local jusqu'à son envoi.
- Tant que le lecteur est monté, le dépôt est verrouillé pour les commandes qui modifient l'index
  (`put`, `rm`, `mv`, `mkdir`, `gc`, `backup`, `restore`) ; `ls`, `get`, `info` et `verify`
  continuent de fonctionner.

#### Options de cache du montage

| Option | Défaut | Effet |
| --- | --- | --- |
| `--cache-mib` | 256 | Cache en mémoire des blocs déchiffrés |
| `--disk-cache-mib` | 4096 | Cache sur disque des blocs chiffrés (`0` le désactive) |
| `--readahead` | 2 | Blocs téléchargés à l'avance en lecture séquentielle (`0` la désactive) |

`infinityfs cache` affiche l'utilisation du cache sur disque ; `infinityfs cache --clear` le vide.

### Restaurer sur un autre ordinateur

Il suffit du backend et de la phrase secrète :

```powershell
# Backend local (p. ex. un disque externe qui apparaît maintenant en E:)
infinityfs restore --backend local --path E:\InfinityBlocks

# S3 / WebDAV : les mêmes options qu'init
infinityfs restore --backend s3 --bucket mon-bucket --region eu-west-3
infinityfs restore --backend webdav --url https://nuage.exemple.com/remote.php/dav/files/ana/InfinityFS --user ana

# Telegram : la première commande enregistre la configuration ; connectez-vous et recommencez
infinityfs restore --backend telegram --api-id 123456 --target me
infinityfs login
infinityfs restore
```

Les modifications faites après la dernière sauvegarde ne seront pas dans l'index restauré (leurs
blocs restent orphelins sur le backend et `gc` les supprime). Lancez `infinityfs verify` après la
restauration.

### Référence des commandes

| Commande | Effet |
| --- | --- |
| `init` | Crée le dépôt (backend, phrase secrète, taille des blocs, compression) |
| `login [--phone +…]` | Se connecte à Telegram (QR code ou code) et enregistre la session |
| `telegram-chats` | Liste vos canaux et groupes (pour utiliser un canal privé comme destination) |
| `migrate --backend … [--delete-old]` | Change la destination des blocs en copiant tout (reprise possible) |
| `put <sources…> --dest /dossier` | Envoie des fichiers/dossiers (les blocs répétés ne sont pas renvoyés) |
| `get <chemin> [destination]` | Télécharge un fichier ou un dossier en vérifiant le hachage |
| `ls [préfixe] [-l]` | Liste les fichiers |
| `mv <source> <destination>` | Renomme/déplace (métadonnées seulement) |
| `mkdir <chemin>` | Crée un dossier |
| `rm <chemins…>` | Retire de l'index (va à la corbeille) |
| `sync <dossier> [/dossier] [--mode two-way\|push\|pull] [--delete] [--dry-run] [--every s]` | Synchronise un dossier local avec un dossier du dépôt |
| `versions list\|get\|restore\|rm\|policy` | Versions précédentes des fichiers et conservation |
| `trash [préfixe] [--empty]` | Fichiers supprimés récupérables |
| `gc` | Supprime du backend les blocs qu'aucun fichier ni version n'utilise plus |
| `verify [préfixe]` | Télécharge et vérifie tous les blocs |
| `info` | Statistiques et gains de la déduplication/compression |
| `mount [T: \| dossier] [options de cache]` | Monte comme lecteur Windows ou dossier Linux/macOS |
| `cache [--clear]` | Affiche ou vide le cache de blocs sur disque |
| `backup [--force]` | Envoie la sauvegarde chiffrée de l'index (automatique après modification) |
| `restore [--backend …] [--force]` | Reconstruit l'index à partir du backend |

L'option globale `--no-backup` désactive la sauvegarde automatique pour une commande ;
`--repo <dossier>` choisit le dépôt.

Variables d'environnement : `INFINITYFS_REPO` (dossier du dépôt), `INFINITYFS_PASSPHRASE` (évite la
demande de phrase secrète ; prudence sur les machines partagées), `TG_API_ID`, `TG_API_HASH`,
`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_REGION`, `INFINITYFS_WEBDAV_USER`,
`INFINITYFS_WEBDAV_PASSWORD`.

## Compilation

Prérequis communs : [Rust](https://rustup.rs) 1.89+. Pour l'application de bureau, aussi
[Node.js](https://nodejs.org) 20+.

**Windows** : Visual Studio Build Tools (C++) et **libclang**, qui sert à générer les liaisons avec
WinFsp. Les Build Tools incluent déjà libclang ; il suffit de l'indiquer :

```powershell
$env:LIBCLANG_PATH = "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\Llvm\x64\bin"
cargo build --release      # binaire dans target\release\infinityfs.exe
```

Le binaire s'ouvre sans WinFsp installé (la DLL est chargée à la demande) ; seul `mount` en a besoin.

**Linux** : un compilateur C et, pour monter, le paquet `fuse3` (`libfuse-dev` n'est pas nécessaire) :

```bash
sudo apt install build-essential fuse3
cargo build --release      # binaire dans target/release/infinityfs
```

**macOS** (11 Big Sur ou plus récent) : les outils en ligne de commande de Xcode
(`xcode-select --install`) :

```bash
cargo build --release                       # sans montage ; macFUSE inutile
cargo build --release --features macfuse    # avec montage ; macFUSE requis pour compiler
```

Avec `--features macfuse`, le binaire ne s'ouvre qu'avec macFUSE installé, sauf si libfuse est liée
de façon faible, comme le fait la release : `RUSTFLAGS="-C link-arg=-Wl,-weak-lfuse"`.

*Features* de la CLI : `telegram`, `http` (S3 et WebDAV), `mount` et, sous macOS, `macfuse`.
Exemple sans le lecteur virtuel (libclang inutile) :
`cargo build --release -p infinityfs-cli --no-default-features --features telegram,http`.

**Application de bureau** : sous Linux, installez d'abord les bibliothèques du WebView
(`sudo apt install libwebkit2gtk-4.1-dev libxdo-dev libssl-dev librsvg2-dev`) ; sous Windows et
macOS, le WebView est fourni avec le système.

```bash
cd crates/infinityfs-gui
npm install
npm run tauri dev                              # développement, avec rechargement automatique
npm run tauri build                            # NSIS sous Windows ; .deb/AppImage sous Linux
npm run tauri build -- --bundles dmg           # macOS (ajoutez --features macfuse pour monter)
```

## ⚠️ Précautions

- **Sans la phrase secrète, aucune récupération n'est possible.** Il n'existe pas de « mot de passe
  oublié ».
- **L'index est récupérable depuis le backend jusqu'à la dernière sauvegarde.** Vérifiez sa date
  avec `infinityfs info`. Les fichiers encore dans la file d'envoi du lecteur virtuel ne sont que sur
  le disque local (`staging`) jusqu'à leur envoi.
- L'en-tête du manifeste expose au fournisseur le sel de scrypt et les paramètres du dépôt (ce ne
  sont pas des secrets), ainsi que la taille approximative de l'index.
- **`telegram.session` donne un accès complet à votre compte Telegram.** Protégez ce dossier. Pour la
  même raison, sur S3/WebDAV, utilisez une clé ou un mot de passe d'application **limité** au
  bucket/dossier : il est conservé dans l'index local (pas dans la sauvegarde de l'index).
- Les versions conservent le contenu précédent des fichiers : supprimer un fichier **n'efface pas**
  ses données tant que la version n'est pas sortie de la conservation (ou `trash --empty`) et que
  `gc` n'a pas tourné.
- L'index local et le dossier `staging` sont **en clair** sur votre disque ; les blocs du backend et
  du cache sur disque sont chiffrés. Utilisez BitLocker, LUKS ou FileVault si l'ordinateur est
  partagé.
- Avec l'ouverture automatique activée, la phrase secrète du dépôt est conservée dans le coffre du
  système (Gestionnaire d'identification de Windows ou Trousseau de macOS) : quiconque utilise votre
  session ouvre le dépôt sans la saisir. Désactivez l'option sur les ordinateurs partagés.
- Telegram n'offre ni SLA ni garantie de durabilité, et les comptes peuvent subir des limites ou des
  blocages. **Ne l'utilisez pas comme unique copie de quoi que ce soit d'important.**
- L'utilisation doit respecter les [Conditions d'utilisation](https://telegram.org/tos) et les
  conditions de l'API de Telegram.

## Feuille de route

| Version | Livré | État |
| --- | --- | --- |
| v0.1 | Moteur de stockage : blocs, chiffrement, déduplication, SQLite, CLI, backends local et Telegram | ✅ |
| v0.2 | Lecteur virtuel sous Windows (WinFsp), dossiers, lecture partielle avec cache en mémoire, envoi en arrière-plan | ✅ |
| v0.3 | Sauvegarde chiffrée de l'index sur le backend (automatique, 3 instantanés) et reconstruction à partir de celle-ci | ✅ |
| v0.4 | Cache sur disque (chiffré), lecture anticipée pour le streaming, FUSE sous Linux | ✅ |
| v0.5 | Application de bureau (Tauri + React) et moniteur de transferts | ✅ |
| v1.0 | Plusieurs backends (S3, WebDAV), synchronisation et versions | ✅ |
| v1.1 | Connexion à Telegram par QR code, canal privé automatique, zone de notification, démarrage avec le système, macOS, paquets pour les trois systèmes et interface en 9 langues | ✅ |
| v1.2 | Blocs découpés selon le contenu (FastCDC) : modifier un fichier ne renvoie que la partie changée | ✅ |
| v1.3 | Envois adaptatifs et suppression groupée des versions | ✅ |
| v1.4 | ML-DSA-65 · Mises à jour signées et restauration | 🧪 |
| Prochaines | Test de montage réel sous macOS, fichiers à la demande natifs (Cloud Files sous Windows, File Provider sous macOS) | 🔜 |

## Tests et CI

```bash
cargo test                                                        # CLI et bibliothèques
cd crates/infinityfs-gui && npm run build && cargo test -p infinityfs-gui   # application
```

La logique du lecteur virtuel (`infinityfs-vfs/tests`) est testée sans WinFsp ni FUSE. La CI (GitHub
Actions) exécute les tests et clippy sous Windows, Linux et macOS, compile l'application sur les
trois systèmes (et, sous macOS, aussi le montage avec macFUSE installé) et réalise un **vrai montage
FUSE** sous Linux (`scripts/fuse-smoke.sh`) : elle copie, modifie, renomme et supprime des fichiers
dans le dossier monté, remonte et vérifie le contenu, y compris en lisant uniquement depuis le cache
sur disque avec le backend hors service. Sous macOS, le montage n'est pas réellement testé, car
l'extension macFUSE ne peut pas être autorisée sur un serveur de CI.

Les backends S3 et WebDAV sont testés contre un faux serveur intégré aux tests (qui vérifie la
signature SigV4 et les règles WebDAV) et, en CI, contre de vrais serveurs (`rclone serve s3` et
`rclone serve webdav`). Pour tester contre le vôtre :
`INFINITYFS_TEST_S3="https://endpoint|bucket|clé|secret"` ou
`INFINITYFS_TEST_WEBDAV="https://serveur/dossier|utilisateur|mot-de-passe"` et
`cargo test -p infinityfs-backends --test http_backends`.

Chaque tag `v*` déclenche `.github/workflows/release.yml`, qui génère les paquets Windows (NSIS),
Linux (.deb et AppImage, compilés sur Ubuntu 22.04 pour fonctionner sur les distributions plus
récentes) et macOS (.dmg universel, en vérifiant qu'il s'ouvre sans macFUSE), ainsi que la CLI de
chaque système et le `SHA256SUMS.txt`, et les joint à la release du tag.

## Licence

[MIT](LICENSE).

[grammers]: https://codeberg.org/Lonami/grammers
