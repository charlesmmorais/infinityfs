# InfinityFS

[![CI](https://github.com/charlesmmorais/infinityfs/actions/workflows/ci.yml/badge.svg)](https://github.com/charlesmmorais/infinityfs/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/charlesmmorais/infinityfs)](https://github.com/charlesmmorais/infinityfs/releases)
[![Licencia: MIT](https://img.shields.io/badge/licencia-MIT-blue)](LICENSE)
![Windows | Linux | macOS](https://img.shields.io/badge/plataformas-Windows%20%7C%20Linux%20%7C%20macOS-555)

[Português](README.md) · [English](README.en.md) · **Español** · [Français](README.fr.md) ·
[Italiano](README.it.md) · [Deutsch](README.de.md) · [Русский](README.ru.md) · [日本語](README.ja.md) ·
[中文](README.zh-CN.md)

Sistema de archivos virtual, **cifrado** e **independiente del proveedor**, escrito en Rust. Tus
archivos se convierten en bloques cifrados que pueden estar en una carpeta o disco externo, en
**Telegram**, en cualquier **S3** (AWS, Backblaze B2, Cloudflare R2, Wasabi, MinIO…) o en un
servidor **WebDAV** (Nextcloud, ownCloud, NAS…), y puedes pasar de uno a otro cuando quieras. El
repositorio aparece como una **unidad en Windows** o una **carpeta en Linux y macOS**, o se usa
desde la aplicación de escritorio y la línea de comandos.

> [!WARNING]
> **Usa Telegram solo como segunda copia de seguridad o para archivos que aceptas perder.** Los
> bloques van cifrados, así que nadie lee el contenido, pero no hay garantía de que sigan ahí: Telegram
> no es un servicio de almacenamiento, no ofrece SLA y puede limitar, bloquear o eliminar la cuenta (y
> con ella los bloques) en cualquier momento. Para la copia principal, prefiere una carpeta, un disco
> externo, S3 o WebDAV.

## Funciones

- **Cifrado de extremo a extremo**: AES-256-GCM con una clave derivada de tu contraseña (scrypt).
  El proveedor solo ve bloques opacos con nombres aleatorios.
- **Cuatro backends**, con **migración** entre ellos sin descifrar nada: carpeta local/disco
  externo, Telegram (canal privado creado automáticamente), S3 y WebDAV.
- **Deduplicación y compresión**: los bloques se cortan según el contenido (FastCDC), así que editar un archivo grande solo vuelve a subir la parte modificada; los bloques repetidos se suben una sola vez; zstd antes de cifrar.
- **[Envíos adaptativos y limpieza de versiones por lotes](docs/uploads.md)** · [v1.3.0](CHANGELOG.md)
- **[Actualizaciones firmadas y reversión](docs/updates.md)** · ML-DSA-65 · Instala manualmente la primera versión 1.4. En la pantalla de repositorios abre **Actualizaciones** para preparar automáticamente las versiones firmadas de la interfaz.
- **Unidad virtual**: WinFsp en Windows, FUSE en Linux, macFUSE en macOS. Escritura local inmediata
  y subida en segundo plano, que se reanuda si el programa se cierra inesperadamente.
- **Lectura bajo demanda** con caché en memoria, caché en disco (cifrada) y lectura anticipada para
  vídeo.
- **Versiones y papelera**: los archivos sustituidos o borrados siguen siendo recuperables.
- **Sincronización de carpetas** en ambos sentidos, con gestión de conflictos.
- **Recuperación ante desastres**: el índice también se guarda cifrado en el backend; con el backend
  y la contraseña reconstruyes todo en otro ordenador.
- **Aplicación de escritorio** (Tauri + React) con explorador de archivos, monitor de
  transferencias, bandeja del sistema e inicio automático; **CLI** completa.
- **Paquetes listos** para Windows, Linux y macOS (Intel y Apple Silicon).

## Inicio rápido

**Aplicación de escritorio**: descarga el paquete de tu sistema en las
[releases](https://github.com/charlesmmorais/infinityfs/releases) (consulta [Instalación](#instalación)),
abre **InfinityFS**, haz clic en **Nuevo repositorio**, elige dónde guardar los bloques y define la
contraseña. Después solo tienes que arrastrar archivos a la ventana o hacer clic en **Montar**.

**Línea de comandos**:

```bash
infinityfs init --backend local --path /mnt/disco-externo/bloques   # crea el repositorio (pide la contraseña)
infinityfs put ~/Documentos --dest /docs                            # sube una carpeta
infinityfs ls /docs                                                 # lista
infinityfs get /docs/Documentos ~/Restaurado                        # descarga
infinityfs mount ~/InfinityFS                                       # monta como carpeta (T: en Windows)
```

> Por ahora los mensajes de la línea de comandos están en portugués; la aplicación de escritorio
> sigue el idioma del sistema.

## ¿Por qué no usar simplemente un "disco ilimitado en Telegram"?

- **Tus datos se cifran antes de salir del ordenador.** Ni el proveedor ni quien entre en la cuenta
  puede leer el contenido, y los nombres de los bloques son HMAC, así que tampoco se puede saber si
  guardas un archivo conocido.
- **Integridad verificada**: cada bloque se autentica (GCM) y se comprueba con SHA-256; cambiar o
  corromper un bloque se detecta.
- **Proveedor intercambiable**: el motor solo conoce el trait `StorageBackend`. Si Telegram cambia
  sus reglas, `migrate` copia todo a un bucket S3, una carpeta WebDAV o un disco.
- **Nada se pierde por error**: los archivos sustituidos o borrados pasan a ser versiones anteriores.
- **Código abierto**: ningún ejecutable de terceros con acceso a tu cuenta.

## Arquitectura

### Visión general

```mermaid
flowchart TB
    subgraph Interfaces
        GUI["infinityfs-gui<br/>Tauri + React"]
        CLI["infinityfs-cli<br/>binario infinityfs"]
    end
    APP["infinityfs-app<br/>repositorios, montaje, copia periódica,<br/>migración, sincronización"]
    VFS["infinityfs-vfs<br/>Vfs portable + adaptadores"]
    CORE["infinityfs-core<br/>motor: códec, claves, índice SQLite,<br/>cachés, versiones, copia del índice"]
    BACK["infinityfs-backends<br/>trait StorageBackend"]
    OS["WinFsp · FUSE · macFUSE"]
    STORE[("Carpeta/disco · Telegram · S3 · WebDAV")]

    GUI --> APP
    CLI --> APP
    APP --> VFS
    APP --> CORE
    APP --> BACK
    VFS --> CORE
    VFS --> OS
    CORE -->|bloques cifrados| BACK
    BACK --> STORE
```

| Crate | Responsabilidad |
| --- | --- |
| `infinityfs-core` | Motor: códec (zstd + AES-GCM), claves (scrypt), índice SQLite con carpetas, deduplicación, cachés en memoria y en disco, versiones, verificación, GC, copia del índice, bloqueo del repositorio |
| `infinityfs-backends` | `LocalBackend` (carpeta/disco/NAS), `TelegramBackend` (MTProto mediante [grammers]), `S3Backend` (firma SigV4 propia) y `WebDavBackend` (reqwest + rustls) |
| `infinityfs-vfs` | Capa portable `Vfs` (rutas, lectura aleatoria, escritura con archivo de preparación, cola de subida), comprobable sin el sistema operativo, y los adaptadores `winfsp_fs` (Windows) y `fuse_fs` (Linux y macOS) |
| `infinityfs-app` | Lógica compartida por la CLI y la aplicación: crear/abrir repositorios, elegir backend, caché, montaje, copia periódica, migración y sincronización |
| `infinityfs-cli` | Binario `infinityfs` (clap) |
| `infinityfs-gui` | Aplicación de escritorio: backend Tauri en `src-tauri/` (comandos que llaman a `infinityfs-app`), frontend React + TypeScript en `src/` |
| `infinityfs-macfuse` | Puente hacia `fuser` con la libfuse de macFUSE (solo con la feature `macfuse` en macOS) |

### Recorrido de los datos

```mermaid
flowchart LR
    F["archivo"] --> C["bloques de 2 a 32 MiB<br/>(corte por contenido)"]
    C --> H["SHA-256"]
    H -->|ya está en el índice| D["solo referencia<br/>(deduplicación)"]
    H -->|nuevo| Z["zstd"] --> E["AES-256-GCM"] --> B[("backend")]
    H --> I[("índice SQLite<br/>archivo → bloques")]
```

Los bloques se cortan según el contenido (**FastCDC**): el punto de corte depende solo de los
últimos 64 bytes leídos, así que insertar o borrar datos en medio de un archivo solo cambia los
bloques de esa zona, y el resto sigue igual y se deduplica. Con el valor predeterminado de 32 MiB
(`init --chunk-mib`), los bloques miden de 2 a 32 MiB, unos 8 MiB de media. Los repositorios creados
con versiones anteriores siguen con bloques fijos de 32 MiB, y `init --fixed-chunks` también crea uno
así.

![Volver a subir un archivo de 114 MiB editado en dos lugares: 114,4 MiB con bloques fijos, 18,1 MiB con FastCDC](docs/img/fastcdc-benchmark.png)

El motor ajusta la concurrencia según la latencia. Los límites predeterminados son 4 para S3 y WebDAV, 2 para el disco local y 1 para Telegram. Define `INFINITYFS_UPLOAD_PARALLEL=1` antes de iniciar el programa para enviar un bloque a la vez. [Configuración y pruebas (portugués)](docs/uploads.md)

Cada bloque en el backend tiene el formato `"IFS1" | flags | nonce(12) | ciphertext+tag`. El nombre
remoto es `HMAC-SHA256(subclave, SHA-256 del contenido)`, y ese nombre es también el AAD de GCM:
cambiar un bloque por otro en el proveedor hace fallar el descifrado. En Telegram cada bloque es un
documento (hasta 2000 MiB) en un chat; en S3 y WebDAV, un objeto; en el backend local, un archivo.

### Claves y cifrado

```mermaid
flowchart LR
    P["contraseña"] --> S["scrypt<br/>N=2^15, r=8, p=1<br/>sal de 16 bytes"]
    S --> K["clave maestra<br/>256 bits"]
    K --> A["AES-256-GCM<br/>contenido de los bloques<br/>y copias del índice"]
    K --> M["HMAC-SHA256<br/>subclave de nombres"]
    K --> V["verificador<br/>detecta contraseña incorrecta"]
```

La clave maestra nunca se guarda: se deriva de la contraseña en cada apertura y se borra de la
memoria al descartarse. El verificador (un texto conocido cifrado) permite rechazar una contraseña
incorrecta antes de tocar ningún bloque. Los repositorios pueden crearse sin cifrado (para copias
locales), y entonces los nombres son el propio SHA-256.

**Qué ve cada parte:**

| | Contenido | Nombres y carpetas | Tamaños | Sal y parámetros |
| --- | --- | --- | --- | --- |
| Proveedor (Telegram, S3, WebDAV…) | no | no | aproximados (bloques) | sí (cabecera del manifiesto) |
| Caché en disco (`<repo>/cache`) | no (bloques cifrados) | no | sí | no |
| Índice local (`index.db`) y `staging/` | archivos en edición | sí | sí | sí |

### Índice

El índice es una base SQLite en `<repo>/index.db` con las tablas `chunks` (bloques únicos,
identificados por el SHA-256 de su contenido, con la referencia en el backend), `files` y
`file_chunks` (cada archivo como una secuencia de bloques), `dirs` (carpetas, incluidas las vacías),
`versions` y `version_chunks` (versiones anteriores y archivos borrados), `pending_uploads` (cola de
subida de la unidad virtual) y `meta` (backend, sal, verificador, tamaño de bloque, compresión). Las
rutas se comparan **sin distinguir mayúsculas y minúsculas** en todos los sistemas.

### Escritura a través de la unidad virtual (write-back)

Los bloques en el backend son inmutables y la subida es lenta, así que la unidad escribe primero en
el disco local:

```mermaid
sequenceDiagram
    participant P as Programa
    participant V as Vfs
    participant S as staging/ (local)
    participant Q as cola de subida
    participant B as backend
    P->>V: abre y escribe
    V->>S: copia el archivo en la 1.ª escritura
    P->>V: lecturas y escrituras (velocidad de disco)
    P->>V: cierra
    V->>S: se convierte en instantánea
    V->>Q: se registra en SQLite (pending_uploads)
    Note over P,V: el archivo ya muestra el tamaño correcto
    Q->>B: cifra y sube los bloques en segundo plano
    Q->>S: borra la instantánea tras la subida
```

Si el programa se cierra inesperadamente, la cola **se reanuda** en la siguiente apertura.

### Lectura: caché en dos niveles y lectura anticipada

```mermaid
flowchart LR
    R["lectura"] --> M{"caché en memoria<br/>bloques descifrados<br/>256 MiB"}
    M -->|falta| D{"caché en disco<br/>bloques cifrados<br/>4 GiB, LRU"}
    D -->|falta| B[("backend")]
```

- Las lecturas descargan solo los bloques necesarios; lecturas simultáneas del mismo bloque esperan
  una **única** descarga.
- La **caché en disco** guarda los bloques tal como llegaron del backend (**cifrados**), sobrevive a
  reinicios y descarta copias corruptas.
- **Lectura anticipada**: en lectura secuencial (vídeo, copia, `cat`), los siguientes bloques (2 por
  defecto) se descargan en paralelo. Los saltos (avanzar en un vídeo) no generan descargas extra.

### Copia del índice y recuperación ante desastres

Sin el índice, los bloques en el backend son solo ruido cifrado. Por eso el índice también va al
backend:

- Tras cada comando que modifica el índice (y cada 5 minutos con la unidad montada), se sube una
  **instantánea cifrada** de la base SQLite, dividida en partes como cualquier archivo. Si nada
  cambió, no se sube nada.
- Un único objeto con nombre, el **manifiesto** (`ifsmanifest`), apunta a las **3 instantáneas más
  recientes**. Empieza con una cabecera en texto claro con solo lo necesario para derivar la clave
  (sal, verificador, parámetros); la lista de instantáneas va cifrada.
- `infinityfs restore` encuentra el manifiesto, comprueba la contraseña, descarga la instantánea
  íntegra más reciente (o la anterior, si está corrupta) y recrea `index.db`.

### Repositorio en el disco

```text
<repo>/                      por defecto: %APPDATA%\InfinityFS\default (Windows),
│                            ~/.local/share/InfinityFS/default (Linux),
│                            ~/Library/Application Support/InfinityFS/default (macOS)
├── index.db                 índice SQLite
├── staging/                 archivos en edición o pendientes de subir
├── cache/                   caché en disco (bloques cifrados)
├── sync/                    estado de las sincronizaciones de carpetas
├── telegram.session         sesión de Telegram (solo con el backend Telegram)
└── repo.lock                bloqueo: un programa a la vez
```

## Instalación

Las [releases](https://github.com/charlesmmorais/infinityfs/releases) incluyen paquetes listos:

| Sistema | Aplicación de escritorio | Solo línea de comandos |
| --- | --- | --- |
| Windows (x64) | `InfinityFS_<versión>_windows_x64-setup.exe` | `infinityfs-cli_<versión>_windows_x64.zip` |
| Linux (x86_64) | `infinityfs_<versión>_amd64.deb` o `InfinityFS_<versión>_x86_64.AppImage` | `infinityfs-cli_<versión>_linux_x86_64.tar.gz` |
| macOS (Intel y Apple Silicon) | `InfinityFS_<versión>_macos_universal.dmg` | `infinityfs-cli_<versión>_macos_universal.tar.gz` |

El archivo `SHA256SUMS.txt` de cada release permite comprobar las descargas.

Para montar como unidad/carpeta, instala también [WinFsp](https://winfsp.dev/rel/) (Windows), el
paquete `fuse3` (Linux) o [macFUSE](https://macfuse.github.io) (macOS). Sin ellos todo lo demás
funciona; solo el montaje queda deshabilitado.

### macOS: abrir la aplicación sin firmar

Los paquetes de macOS **no están firmados ni notarizados por Apple** (requiere una cuenta de
desarrollador de pago), así que Gatekeeper bloquea la primera apertura. Para abrirla:

- arrastra **InfinityFS** a Aplicaciones, haz **clic derecho › Abrir** y confirma con **Abrir**. En
  macOS 15 o posterior, si no aparece la opción, intenta abrirla una vez y luego usa **Ajustes del
  Sistema › Privacidad y seguridad › Abrir igualmente**; o
- quita la cuarentena desde Terminal:

```bash
xattr -dr com.apple.quarantine /Applications/InfinityFS.app
xattr -d com.apple.quarantine ./infinityfs      # la CLI, tras extraer el .tar.gz
```

## Uso

### Aplicación de escritorio

Abre **InfinityFS**. La pantalla inicial muestra los repositorios de la carpeta por defecto y los
que añadas con **Añadir existente**. Desde ella puedes:

- **crear repositorios** (carpeta local/disco externo, Telegram, S3 o WebDAV, con o sin cifrado) e
  **iniciar sesión en Telegram** (con **código QR** o teléfono y código, con la contraseña de
  verificación en dos pasos) sin usar la terminal. En Telegram, por defecto los bloques se guardan
  en un **canal privado nuevo** ("InfinityFS" o el nombre que elijas), creado automáticamente en tu
  cuenta;
- **abrir** un repositorio con su contraseña y navegar por los archivos: subir archivos y carpetas
  (botones o **arrastrando** a la ventana), descargar, crear carpetas, renombrar y borrar;
- ver las **versiones** de un archivo (doble clic) para descargar o restaurar una de ellas, y
  recuperar archivos borrados de la **papelera**;
- **sincronizar una carpeta** del ordenador con una carpeta del repositorio (puedes simular antes);
- **montar** el repositorio como unidad (eligiendo la letra) o como carpeta, con un clic;
- seguir el **monitor de transferencias**: velocidad en tiempo real (gráfico de los últimos 90 s),
  subidas y descargas con progreso y tiempo restante, cola de subida, deduplicación, aciertos de
  caché y el registro de eventos;
- quedarse en la **bandeja del sistema**: cerrar la ventana no desmonta la unidad. En
  **Mantenimiento › Inicio y bandeja** puedes **iniciar con el sistema** y abrir y montar un
  repositorio automáticamente (la contraseña se guarda en el Administrador de credenciales de
  Windows o en el Llavero de macOS, nunca en un archivo; en Linux, en el keyring del kernel, hasta
  reiniciar);
- en **Mantenimiento**: verificar la integridad, ajustar la retención de versiones, liberar espacio
  (GC), vaciar la caché en disco y subir la copia del índice.

Al salir (**Salir** en el menú de la bandeja, o cerrando la ventana con la opción de bandeja
desactivada) con un repositorio abierto, la aplicación desmonta la unidad, espera las subidas
pendientes (o sale sin esperar: se reanudan en la siguiente apertura) y sube la copia del índice. Un
repositorio solo puede estar abierto en un programa a la vez (la aplicación, `mount` o un comando
que modifique el índice).

### Línea de comandos: backends

#### Carpeta local o disco externo

```powershell
infinityfs init --backend local --path D:\InfinityBlocks
infinityfs put C:\Users\yo\Documentos --dest /backup
infinityfs ls /backup
infinityfs get /backup/Documentos C:\Restaurado
infinityfs verify
infinityfs info
```

#### Telegram

1. Crea un `api_id` y un `api_hash` en <https://my.telegram.org> › *API development tools*.
2. Inicializa e inicia sesión (una vez):

```powershell
$env:TG_API_ID = "123456"
$env:TG_API_HASH = "abcdef..."
infinityfs init --backend telegram --target new     # crea el canal privado "InfinityFS"
infinityfs login                                    # código QR en la terminal; o --phone +34600000000
infinityfs put .\Proyectos --dest /proyectos
```

`login` muestra un **código QR**: en el móvil, abre Telegram › Ajustes › Dispositivos › Vincular un
dispositivo y apunta la cámara (el código se renueva solo). Sin cámara, usa `login --phone +…` para
entrar con el código enviado a la aplicación. La verificación en dos pasos se pide en ambos casos.

`--target new` crea en tu cuenta un **canal privado** llamado "InfinityFS" (tú como único miembro,
sin enlace público), en el primer uso tras iniciar sesión; `--target "new:Fotos familiares"` elige
otro nombre. El id del canal creado queda guardado en el repositorio, así que se crea una sola vez.
Otros destinos: `--target me` (*Mensajes guardados*), `--target @canal` o el id de un canal/grupo
existente:

```powershell
infinityfs telegram-chats                          # lista tus canales y grupos, con el id de cada uno
infinityfs migrate --backend telegram --target=-1001234567890
infinityfs migrate --backend telegram --target new # mueve a un canal privado nuevo
```

Los canales públicos (`@nombre`) también funcionan, pero cualquiera que encuentre el nombre ve y
descarga los bloques (cifrados).

#### S3 (AWS, Backblaze B2, Cloudflare R2, Wasabi, MinIO…)

Crea un bucket y una clave de acceso restringida a él en el panel del proveedor:

```powershell
$env:AWS_ACCESS_KEY_ID = "..."
$env:AWS_SECRET_ACCESS_KEY = "..."
infinityfs init --backend s3 --bucket mi-bucket --region eu-south-2                     # AWS
infinityfs init --backend s3 --bucket mi-bucket --endpoint https://s3.us-west-004.backblazeb2.com --region us-west-004
infinityfs init --backend s3 --bucket mi-bucket --endpoint https://<cuenta>.r2.cloudflarestorage.com --region auto
infinityfs init --backend s3 --bucket mi-bucket --endpoint http://nas.local:9000        # MinIO
```

`--prefix carpeta` guarda todo en una carpeta del bucket (varios repositorios en el mismo bucket).
Con `--endpoint`, el bucket va en la ruta de la URL (`servidor/bucket`), lo que funciona en todos los
compatibles; `--virtual-hosted` usa `bucket.servidor`. Sin `--secret-key`, se pide la clave.

#### WebDAV (Nextcloud, ownCloud, Synology/QNAP, Koofr…)

```powershell
infinityfs init --backend webdav --url https://nube.ejemplo.com/remote.php/dav/files/ana/InfinityFS --user ana
```

Se pide la contraseña (o `INFINITYFS_WEBDAV_PASSWORD`); en Nextcloud es preferible una **contraseña
de aplicación** (Configuración › Seguridad). La carpeta y las superiores se crean si no existen.

En S3 y WebDAV, `init` (y `migrate`) escribe, lee y borra un objeto de prueba antes de continuar,
para fallar pronto si la clave, la contraseña o los permisos son incorrectos. Las credenciales se
guardan en el índice local (como la sesión de Telegram) y **no van a la copia del índice**: en un
`restore`, vuelve a indicarlas.

### Versiones y papelera

Cuando un archivo se **sustituye** (con `put`, desde la unidad montada, por la sincronización…) o se
**borra**, la versión anterior se conserva. Como los bloques se identifican por su contenido, solo
cuesta los bloques que cambiaron. Por defecto se conservan las **10 versiones** más recientes de
cada archivo (`--keep 0` lo desactiva), opcionalmente solo las de los últimos *N* días. Los archivos
vacíos y las reescrituras con el mismo contenido no generan versión. El historial sigue a las
carpetas renombradas; el de un archivo renombrado por sí solo se queda en la ruta antigua (editores
como Word guardan renombrando el original).

```powershell
infinityfs versions list /docs/contrato.docx        # versiones anteriores, con id
infinityfs versions get 42 C:\Temp\                  # descarga la versión 42
infinityfs versions restore 42                       # vuelve el archivo a ella (la actual pasa a ser versión)
infinityfs versions restore 42 --to "/docs/contrato (antiguo).docx"
infinityfs trash                                     # archivos borrados recuperables
infinityfs versions policy --keep 20 --max-days 90   # retención
infinityfs trash --empty; infinityfs gc              # borra definitivamente y libera espacio
```

**En la app**, el botón **Papelera** está en la barra sobre la lista de archivos, junto a
**Versiones**. Muestra los archivos borrados de la carpeta actual (marca **Todo el repositorio** para
verlos todos); selecciónalos y haz clic en **Recuperar**, o en **Eliminar definitivamente**. **En la
línea de comandos**, `infinityfs trash` lista los archivos borrados con su id, e
`infinityfs versions restore <id>` recupera uno.

Borrar en la unidad o carpeta montada funciona igual: el archivo va a la papelera de InfinityFS, no a la
Papelera de reciclaje de Windows ni a la papelera de macOS o Linux. En Windows, el Explorador puede
avisar de que el borrado es permanente, pero el archivo sigue siendo recuperable en la papelera de
InfinityFS mientras la retención lo permita.

### Sincronizar carpetas

```powershell
infinityfs sync C:\Users\yo\Documentos /Documentos              # en ambos sentidos
infinityfs sync C:\Users\yo\Documentos /Documentos --dry-run    # solo muestra lo que haría
infinityfs sync D:\Fotos /Fotos --mode push --delete            # espejo: manda el ordenador
infinityfs sync C:\Trabajo /Trabajo --every 300                 # repite cada 5 min hasta Ctrl+C
```

La sincronización compara ambos lados con el estado de la última ejecución (en `<repo>/sync/`):

- **`two-way`** (por defecto): los cambios de cada lado van al otro, incluidas las eliminaciones. Si
  el mismo archivo cambió en ambos lados, no se pierde nada: la copia local pasa a llamarse
  `nombre (conflito AAAA-MM-DD HHMM).ext` y ambas versiones quedan en ambos lados.
- **`push`** / **`pull`**: manda un lado; con `--delete`, el destino se convierte en espejo del
  origen.

Los archivos locales solo se vuelven a leer si cambió su tamaño o fecha. Lo que la sincronización
sustituye o borra en el repositorio sigue siendo recuperable en versiones y en la papelera. En otro
ordenador, el mismo comando lo trae todo y sigue sincronizando: el repositorio funciona como una
carpeta en la nube, cifrada.

### Cambiar el destino (migración)

`migrate` mueve el repositorio a otro destino (otro chat de Telegram, otra carpeta u otro backend),
copiando los bloques tal como están (cifrados; no hace falta descifrar nada):

```powershell
infinityfs migrate --backend telegram --target=-1001234567890   # Mensajes guardados → canal privado
infinityfs migrate --backend local --path E:\InfinityBlocks       # Telegram → disco externo
infinityfs migrate --backend s3 --bucket mi-bucket --endpoint https://s3.us-west-004.backblazeb2.com --region us-west-004
infinityfs migrate --backend telegram --api-id 123456 --target=-100…  # carpeta → Telegram (antes, `login --api-id …`)
```

- Entre chats de Telegram los bloques se **reenvían** en lotes de 100, sin descargar ni volver a
  subir.
- El índice solo pasa a usar el nuevo destino al final. Si la migración se interrumpe, repite el
  comando: continúa donde se quedó, y mientras tanto el repositorio sigue funcionando en el destino
  antiguo.
- Al final se sube una copia nueva del índice al nuevo destino (`restore` pasa a usarla).
- `--delete-old` borra del destino antiguo los bloques y las copias del índice cuando todo salió
  bien.

En la aplicación de escritorio: botón **Cambiar destino…** en la tarjeta del repositorio.

### Montaje

#### Windows (WinFsp)

1. Instala WinFsp: <https://winfsp.dev/rel/> (o `winget install WinFsp.WinFsp`).
2. Monta con `infinityfs mount T:` (o con el botón **Montar** de la aplicación).

La unidad aparece en el Explorador con 1 PB de capacidad anunciada. Copia, abre, edita, renombra y
borra archivos con normalidad. **Ctrl+C** desmonta y espera a que terminen las subidas pendientes.

#### Linux (FUSE)

```bash
sudo apt install fuse3
mkdir -p ~/InfinityFS
infinityfs mount ~/InfinityFS
```

Funciona con cualquier programa (gestor de archivos, `cp`, `rsync`, reproductores de vídeo).
**Ctrl+C** (o `kill`/SIGTERM, útil con systemd) desmonta y espera las subidas. `--allow-other` da
acceso a otros usuarios (requiere `user_allow_other` en `/etc/fuse.conf`).

#### macOS (macFUSE)

macOS no tiene FUSE nativo. El montaje usa [macFUSE](https://macfuse.github.io), que es
**opcional**: los paquetes de las releases enlazan libfuse de forma débil, así que se abren con
normalidad sin macFUSE y solo **Montar** (o `infinityfs mount`) pide instalarlo.

1. Instala macFUSE: `brew install --cask macfuse` (o el instalador de su web).
2. Permite la extensión del sistema en **Ajustes del Sistema › Privacidad y seguridad** y reinicia.
   En **Apple Silicon**, antes hay que activar la **seguridad reducida** en Recovery (apaga el Mac,
   mantén pulsado el botón de encendido › Opciones › Utilidad de Seguridad de Arranque ›
   *Seguridad reducida* › *Permitir la gestión de extensiones del kernel por parte del usuario*).
   Las versiones recientes de macFUSE en macOS 15.4+ también ofrecen un modo sin extensión del
   kernel (FSKit); consulta su documentación.
3. Monta desde la aplicación (**Montar**) o con `infinityfs mount ~/InfinityFS`.

La carpeta aparece en el Finder como **InfinityFS**, sin los archivos `._*` del Finder
(`noappledouble`).

**FUSE-T** ([fuse-t.org](https://www.fuse-t.org)) es una alternativa sin extensión del kernel (usa un
servidor NFS local) compatible con la API de libfuse. `fuser` busca libfuse mediante `pkg-config` con
el nombre `fuse`, y FUSE-T instala `fuse-t.pc`: haría falta un `fuse.pc` que apunte a `libfuse-t` en
`PKG_CONFIG_PATH`. **No probado.**

#### Diferencias con un disco normal

- Los nombres **no distinguen mayúsculas y minúsculas** en ningún sistema (el índice es el mismo).
- Los permisos (NTFS o Unix), el propietario, los enlaces y las fechas definidas a mano no se
  guardan: en Linux y macOS todo aparece como del usuario que montó (`644`/`755`).
- Editar un archivo grande requiere un espacio libre local equivalente hasta que se suba.
- Mientras la unidad está montada, el repositorio queda bloqueado para los comandos que modifican el
  índice (`put`, `rm`, `mv`, `mkdir`, `gc`, `backup`, `restore`); `ls`, `get`, `info` y `verify`
  siguen funcionando.

#### Opciones de caché del montaje

| Opción | Por defecto | Qué hace |
| --- | --- | --- |
| `--cache-mib` | 256 | Caché en memoria de bloques descifrados |
| `--disk-cache-mib` | 4096 | Caché en disco de bloques cifrados (`0` la desactiva) |
| `--readahead` | 2 | Bloques descargados por adelantado en lectura secuencial (`0` la desactiva) |

`infinityfs cache` muestra el uso de la caché en disco; `infinityfs cache --clear` la vacía.

### Recuperar en otro ordenador

Solo necesitas el backend y la contraseña:

```powershell
# Backend local (p. ej., un disco externo que ahora aparece como E:)
infinityfs restore --backend local --path E:\InfinityBlocks

# S3 / WebDAV: las mismas opciones que init
infinityfs restore --backend s3 --bucket mi-bucket --region eu-south-2
infinityfs restore --backend webdav --url https://nube.ejemplo.com/remote.php/dav/files/ana/InfinityFS --user ana

# Telegram: el primer comando guarda la configuración; inicia sesión y repite
infinityfs restore --backend telegram --api-id 123456 --target me
infinityfs login
infinityfs restore
```

Los cambios hechos después de la última copia no estarán en el índice restaurado (sus bloques quedan
huérfanos en el backend y `gc` los elimina). Ejecuta `infinityfs verify` después de restaurar.

### Referencia de comandos

| Comando | Qué hace |
| --- | --- |
| `init` | Crea el repositorio (backend, contraseña, tamaño de bloque, compresión) |
| `login [--phone +…]` | Inicia sesión en Telegram (código QR o código) y guarda la sesión |
| `telegram-chats` | Lista tus canales y grupos (para usar un canal privado como destino) |
| `migrate --backend … [--delete-old]` | Cambia el destino de los bloques copiándolo todo (reanudable) |
| `put <orígenes…> --dest /carpeta` | Sube archivos/carpetas (los bloques repetidos no se vuelven a subir) |
| `get <ruta> [destino]` | Descarga un archivo o carpeta, comprobando el hash |
| `ls [prefijo] [-l]` | Lista archivos |
| `mv <origen> <destino>` | Renombra/mueve (solo metadatos) |
| `mkdir <ruta>` | Crea una carpeta |
| `rm <rutas…>` | Quita del índice (va a la papelera) |
| `sync <carpeta> [/carpeta] [--mode two-way\|push\|pull] [--delete] [--dry-run] [--every s]` | Sincroniza una carpeta local con una del repositorio |
| `versions list\|get\|restore\|rm\|policy` | Versiones anteriores de archivos y retención |
| `trash [prefijo] [--empty]` | Archivos borrados recuperables |
| `gc` | Borra del backend los bloques que ya no usa ningún archivo ni versión |
| `verify [prefijo]` | Descarga y comprueba todos los bloques |
| `info` | Estadísticas y ahorro por deduplicación/compresión |
| `mount [T: \| carpeta] [opciones de caché]` | Monta como unidad de Windows o carpeta en Linux/macOS |
| `cache [--clear]` | Muestra o vacía la caché de bloques en disco |
| `backup [--force]` | Sube la copia cifrada del índice (automática tras cambios) |
| `restore [--backend …] [--force]` | Reconstruye el índice a partir del backend |

La opción global `--no-backup` desactiva la copia automática en un comando; `--repo <carpeta>` elige
el repositorio.

Variables de entorno: `INFINITYFS_REPO` (carpeta del repositorio), `INFINITYFS_PASSPHRASE` (evita
pedir la contraseña; cuidado en equipos compartidos), `TG_API_ID`, `TG_API_HASH`,
`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_REGION`, `INFINITYFS_WEBDAV_USER`,
`INFINITYFS_WEBDAV_PASSWORD`.

## Compilación

Requisitos comunes: [Rust](https://rustup.rs) 1.89+. Para la aplicación de escritorio, también
[Node.js](https://nodejs.org) 20+.

**Windows**: Visual Studio Build Tools (C++) y **libclang**, que se usa para generar los enlaces con
WinFsp. Build Tools ya incluye libclang; basta con indicarla:

```powershell
$env:LIBCLANG_PATH = "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\Llvm\x64\bin"
cargo build --release      # binario en target\release\infinityfs.exe
```

El binario se abre sin WinFsp instalado (la DLL se carga bajo demanda); solo `mount` lo necesita.

**Linux**: un compilador de C y, para montar, el paquete `fuse3` (no hace falta `libfuse-dev`):

```bash
sudo apt install build-essential fuse3
cargo build --release      # binario en target/release/infinityfs
```

**macOS** (11 Big Sur o posterior): las herramientas de línea de comandos de Xcode
(`xcode-select --install`):

```bash
cargo build --release                       # sin montaje; no necesita macFUSE
cargo build --release --features macfuse    # con montaje; necesita macFUSE para compilar
```

Con `--features macfuse`, el binario solo se abre con macFUSE instalado, salvo que libfuse se
enlace de forma débil, como hace la release: `RUSTFLAGS="-C link-arg=-Wl,-weak-lfuse"`.

*Features* de la CLI: `telegram`, `http` (S3 y WebDAV), `mount` y, en macOS, `macfuse`. Ejemplo sin
la unidad virtual (no necesita libclang):
`cargo build --release -p infinityfs-cli --no-default-features --features telegram,http`.

**Aplicación de escritorio**: en Linux, instala antes las bibliotecas del WebView
(`sudo apt install libwebkit2gtk-4.1-dev libxdo-dev libssl-dev librsvg2-dev`); en Windows y macOS el
WebView viene con el sistema.

```bash
cd crates/infinityfs-gui
npm install
npm run tauri dev                              # desarrollo, con recarga automática
npm run tauri build                            # NSIS en Windows; .deb/AppImage en Linux
npm run tauri build -- --bundles dmg           # macOS (añade --features macfuse para montar)
```

## ⚠️ Precauciones

- **Sin la contraseña no hay recuperación.** No existe "olvidé mi contraseña".
- **El índice se puede recuperar desde el backend hasta la última copia.** Consulta cuándo fue con
  `infinityfs info`. Los archivos que siguen en la cola de subida de la unidad virtual solo están en
  el disco local (`staging`) hasta que se suben.
- La cabecera del manifiesto expone al proveedor la sal de scrypt y los parámetros del repositorio
  (no son secretos), además del tamaño aproximado del índice.
- **`telegram.session` da acceso total a tu cuenta de Telegram.** Protege esa carpeta. Por el mismo
  motivo, en S3/WebDAV usa una clave o contraseña de aplicación **restringida** al bucket/carpeta:
  se guarda en el índice local (no va a la copia del índice).
- Las versiones guardan el contenido anterior de los archivos: borrar un archivo **no** borra sus
  datos hasta que la versión sale de la retención (o `trash --empty`) y se ejecuta `gc`.
- El índice local y la carpeta `staging` están **sin cifrar** en tu disco; los bloques del backend y
  de la caché en disco están cifrados. Usa BitLocker, LUKS o FileVault si el ordenador es compartido.
- Con la apertura automática activada, la contraseña del repositorio se guarda en el almacén del
  sistema (Administrador de credenciales de Windows o Llavero de macOS): quien use tu cuenta del
  ordenador abre el repositorio sin escribirla. Desactiva la opción en equipos compartidos.
- Telegram no ofrece SLA ni garantía de durabilidad, y las cuentas pueden sufrir límites o bloqueos.
  **No lo uses como copia única de nada importante.**
- El uso debe respetar las [Condiciones del servicio](https://telegram.org/tos) y las condiciones de
  la API de Telegram.

## Hoja de ruta

| Versión | Entrega | Estado |
| --- | --- | --- |
| v0.1 | Motor de almacenamiento: bloques, cifrado, deduplicación, SQLite, CLI, backends local y Telegram | ✅ |
| v0.2 | Unidad virtual en Windows (WinFsp), carpetas, lectura parcial con caché en memoria, subida en segundo plano | ✅ |
| v0.3 | Copia cifrada del índice en el backend (automática, 3 instantáneas) y reconstrucción a partir de ella | ✅ |
| v0.4 | Caché en disco (cifrada), lectura anticipada para streaming, FUSE en Linux | ✅ |
| v0.5 | Aplicación de escritorio (Tauri + React) y monitor de transferencias | ✅ |
| v1.0 | Varios backends (S3, WebDAV), sincronización y versiones | ✅ |
| v1.1 | Inicio de sesión en Telegram con código QR, canal privado automático, bandeja, inicio con el sistema, macOS, paquetes para los tres sistemas e interfaz en 9 idiomas | ✅ |
| v1.2 | Bloques cortados según el contenido (FastCDC): editar un archivo solo vuelve a subir la parte modificada | ✅ |
| v1.3 | Envíos adaptativos y limpieza de versiones por lotes | ✅ |
| v1.4 | ML-DSA-65 · Actualizaciones firmadas y reversión | 🧪 |
| Próximas | Prueba de montaje real en macOS, archivos bajo demanda nativos (Cloud Files en Windows, File Provider en macOS) | 🔜 |

## Pruebas y CI

```bash
cargo test                                                        # CLI y bibliotecas
cd crates/infinityfs-gui && npm run build && cargo test -p infinityfs-gui   # aplicación
```

La lógica de la unidad virtual (`infinityfs-vfs/tests`) se prueba sin WinFsp ni FUSE. La CI (GitHub
Actions) ejecuta las pruebas y clippy en Windows, Linux y macOS, compila la aplicación en los tres
sistemas (y, en macOS, también el montaje con macFUSE instalado) y hace un **montaje FUSE real** en
Linux (`scripts/fuse-smoke.sh`): copia, edita, renombra y borra archivos en la carpeta montada,
vuelve a montar y comprueba el contenido, incluso leyendo solo de la caché en disco con el backend
caído. En macOS el montaje no se prueba de verdad, porque la extensión de macFUSE no se puede aprobar
en un servidor de CI.

Los backends S3 y WebDAV se prueban contra un servidor falso integrado en las pruebas (que comprueba
la firma SigV4 y las reglas de WebDAV) y, en la CI, contra servidores reales (`rclone serve s3` y
`rclone serve webdav`). Para probar contra el tuyo:
`INFINITYFS_TEST_S3="https://endpoint|bucket|clave|secreto"` o
`INFINITYFS_TEST_WEBDAV="https://servidor/carpeta|usuario|contraseña"` y
`cargo test -p infinityfs-backends --test http_backends`.

Cada etiqueta `v*` lanza `.github/workflows/release.yml`, que genera los paquetes de Windows (NSIS),
Linux (.deb y AppImage, compilados en Ubuntu 22.04 para funcionar en distribuciones más nuevas) y
macOS (.dmg universal, comprobando que se abre sin macFUSE), además de la CLI de cada sistema y del
`SHA256SUMS.txt`, y los adjunta a la release de la etiqueta.

## Licencia

[MIT](LICENSE).

[grammers]: https://codeberg.org/Lonami/grammers
