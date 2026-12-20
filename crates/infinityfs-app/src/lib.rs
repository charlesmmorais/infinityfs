//! Lógica de aplicação do InfinityFS, compartilhada pela linha de comando e
//! pela interface gráfica: onde fica o repositório, como criá-lo e abri-lo,
//! configuração do backend, cache, backup do índice e montagem.
//!
//! Nada aqui fala com o usuário (prompts, impressão): quem chama decide.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use infinityfs_backends::LocalBackend;
use infinityfs_core::{BackupOutcome, DiskCache, Engine, EngineOptions, MetadataStore, StorageBackend};
use infinityfs_vfs::{staging_dir, Vfs, DEFAULT_CAPACITY};

pub mod migrate;
#[cfg(feature = "mount")]
pub mod mount;
pub mod sync;

/// ID público do registro InfinityFS no Microsoft Entra. Nunca inclua segredos.
pub const ONEDRIVE_CLIENT_ID: &str = "fffe2bb0-d55e-40e4-8379-9c84606ef222";

/// Usado apenas na criação ou restauração. Reabrir preserva o registro salvo no índice.
pub fn onedrive_client_id(value: Option<&str>) -> String {
    value.map(str::trim).filter(|s| !s.is_empty()).unwrap_or(ONEDRIVE_CLIENT_ID).to_owned()
}

pub const DB_FILE: &str = "index.db";
pub const SESSION_FILE: &str = "telegram.session";
/// Pasta do cache de blocos em disco, dentro do repositório.
pub const CACHE_DIR: &str = "cache";
/// Intervalo do backup automático do índice com a unidade montada.
pub const BACKUP_INTERVAL: Duration = Duration::from_secs(300);

/// Chaves de configuração que pertencem à máquina, não ao repositório
/// (são preservadas na restauração). As `secret.*` nem vão para o backup.
pub const MACHINE_KEYS: &[&str] = &[
    "backend",
    "local.path",
    "telegram.api_id",
    "telegram.target",
    "s3.endpoint",
    "s3.region",
    "s3.bucket",
    "s3.prefix",
    "s3.path_style",
    "secret.s3.access_key",
    "secret.s3.secret_key",
    "onedrive.client",
    "onedrive.folder",
    "onedrive.id",
    "webdav.url",
    "secret.webdav.username",
    "secret.webdav.password",
];

/// Pasta padrão do repositório: `%APPDATA%\InfinityFS\default` no Windows,
/// `~/.local/share/InfinityFS/default` no Linux e
/// `~/Library/Application Support/InfinityFS/default` no macOS.
pub fn default_repo() -> PathBuf {
    let mac = std::env::var_os("HOME")
        .filter(|_| cfg!(target_os = "macos"))
        .map(|h| PathBuf::from(h).join("Library/Application Support"));
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or(mac)
        .or_else(|| std::env::var_os("XDG_DATA_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("InfinityFS").join("default")
}

/// Pasta onde ficam os repositórios por padrão (`…/InfinityFS`).
pub fn repos_root() -> PathBuf {
    default_repo().parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."))
}

/// Backend escolhido para um repositório.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendConfig {
    Local { path: PathBuf },
    Telegram { api_id: i32, target: String },
    S3(S3Settings),
    OneDrive { client: String, folder: String, id: String },
    WebDav(WebDavSettings),
}

/// Bucket S3 (AWS ou compatível: Backblaze B2, Cloudflare R2, MinIO, Wasabi…).
#[derive(Clone, PartialEq, Eq, Default)]
pub struct S3Settings {
    /// URL do serviço; vazio = AWS.
    pub endpoint: Option<String>,
    pub region: String,
    pub bucket: String,
    /// Pasta dentro do bucket.
    pub prefix: String,
    pub path_style: bool,
    pub access_key: String,
    pub secret_key: String,
}

impl std::fmt::Debug for S3Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Settings")
            .field("endpoint", &self.endpoint)
            .field("region", &self.region)
            .field("bucket", &self.bucket)
            .field("prefix", &self.prefix)
            .field("path_style", &self.path_style)
            .finish_non_exhaustive()
    }
}

impl S3Settings {
    /// `s3://bucket/prefixo`, com o servidor quando não é a AWS.
    pub fn location(&self) -> String {
        let mut s = format!("s3://{}", self.bucket);
        let prefix = self.prefix.trim_matches('/');
        if !prefix.is_empty() {
            s = format!("{s}/{prefix}");
        }
        match self.endpoint.as_deref().filter(|e| !e.trim().is_empty()) {
            Some(e) => format!("{s} ({})", e.trim().trim_end_matches('/')),
            None => s,
        }
    }
}

/// Pasta WebDAV (Nextcloud, ownCloud, NAS…).
#[derive(Clone, PartialEq, Eq, Default)]
pub struct WebDavSettings {
    pub url: String,
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for WebDavSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebDavSettings").field("url", &self.url).field("username", &self.username).finish_non_exhaustive()
    }
}

impl BackendConfig {
    /// Onde ficam os blocos, para exibição (pasta, destino do Telegram, bucket ou URL).
    pub fn location(&self) -> String {
        match self {
            BackendConfig::Local { path } => path.display().to_string(),
            BackendConfig::Telegram { target, .. } => match new_channel_name(target) {
                Some(name) => format!("canal novo “{name}” (criado no primeiro uso)"),
                None => target.clone(),
            },
            BackendConfig::S3(s) => s.location(),
            BackendConfig::OneDrive { folder, .. } => format!("OneDrive / {folder}"),
            BackendConfig::WebDav(w) => w.url.clone(),
        }
    }

    /// Nome curto do backend ("local", "telegram", "s3", "webdav").
    pub fn kind(&self) -> &'static str {
        match self {
            BackendConfig::Local { .. } => "local",
            BackendConfig::Telegram { .. } => "telegram",
            BackendConfig::S3(_) => "s3",
            BackendConfig::OneDrive { .. } => "onedrive",
            BackendConfig::WebDav(_) => "webdav",
        }
    }
}

/// Sessão do Telegram ainda não autorizada (é preciso fazer login).
#[derive(Debug)]
pub struct TelegramNotAuthorized;

impl std::fmt::Display for TelegramNotAuthorized {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("sessão do Telegram não autorizada")
    }
}

impl std::error::Error for TelegramNotAuthorized {}

/// Resumo de um repositório, legível sem a senha.
#[derive(Debug, Clone)]
pub struct RepoSummary {
    pub path: PathBuf,
    pub initialized: bool,
    pub backend: Option<String>,
    /// Pasta (local) ou destino (Telegram).
    pub location: Option<String>,
    pub encrypted: bool,
    pub files: u64,
    pub logical_bytes: u64,
    pub stored_bytes: u64,
    pub last_backup: Option<i64>,
    pub telegram_logged_in: Option<bool>,
}

pub fn open_meta(repo: &Path) -> Result<MetadataStore> {
    let db = repo.join(DB_FILE);
    if !db.exists() {
        bail!("nenhum repositório em {}", repo.display());
    }
    Ok(MetadataStore::open(&db)?)
}

/// Lê informações básicas sem abrir o backend nem pedir senha.
pub fn summarize(repo: &Path) -> Result<RepoSummary> {
    let meta = open_meta(repo)?;
    let initialized = meta.get_meta_str("format_version")?.is_some();
    let backend = meta.get_meta_str("backend")?;
    let location = read_backend_config(&meta).ok().map(|c| c.location());
    let st = meta.stats()?;
    let telegram_logged_in = (backend.as_deref() == Some("telegram")).then(|| repo.join(SESSION_FILE).exists());
    Ok(RepoSummary {
        path: repo.to_path_buf(),
        initialized,
        backend,
        location,
        encrypted: Engine::is_encrypted(&meta)?,
        files: st.files,
        logical_bytes: st.logical_bytes,
        stored_bytes: st.stored_bytes,
        last_backup: meta.get_meta_str("backup.last_created")?.and_then(|s| s.parse().ok()),
        telegram_logged_in,
    })
}

/// Grava no índice a configuração do backend (específica desta máquina).
pub fn write_backend_config(meta: &MetadataStore, cfg: &BackendConfig) -> Result<()> {
    match cfg {
        BackendConfig::Local { path } => {
            let path = std::path::absolute(path)?;
            meta.set_meta("backend", "local")?;
            meta.set_meta("local.path", path.to_string_lossy().as_bytes())?;
        }
        BackendConfig::Telegram { api_id, target } => {
            #[cfg(feature = "telegram")]
            {
                meta.set_meta("backend", "telegram")?;
                meta.set_meta("telegram.api_id", api_id.to_string())?;
                meta.set_meta("telegram.target", infinityfs_backends::TelegramTarget::parse(target).as_config())?;
            }
            #[cfg(not(feature = "telegram"))]
            {
                let _ = (api_id, target);
                bail!("esta compilação não inclui o backend Telegram");
            }
        }
        BackendConfig::S3(c) => {
            meta.set_meta("backend", "s3")?;
            meta.set_meta("s3.endpoint", c.endpoint.as_deref().unwrap_or("").trim())?;
            meta.set_meta("s3.region", c.region.trim())?;
            meta.set_meta("s3.bucket", c.bucket.trim())?;
            meta.set_meta("s3.prefix", c.prefix.trim_matches('/'))?;
            meta.set_meta("s3.path_style", if c.path_style { "1" } else { "0" })?;
            meta.set_meta("secret.s3.access_key", &c.access_key)?;
            meta.set_meta("secret.s3.secret_key", &c.secret_key)?;
        }
        BackendConfig::OneDrive { client, folder, id } => {
            meta.set_meta("backend", "onedrive")?;
            meta.set_meta("onedrive.client", client)?;
            meta.set_meta("onedrive.folder", folder)?;
            meta.set_meta("onedrive.id", id)?;
        }
        BackendConfig::WebDav(c) => {
            meta.set_meta("backend", "webdav")?;
            meta.set_meta("webdav.url", c.url.trim())?;
            meta.set_meta("secret.webdav.username", &c.username)?;
            meta.set_meta("secret.webdav.password", &c.password)?;
        }
    }
    Ok(())
}

/// Lê do índice a configuração do backend.
pub fn read_backend_config(meta: &MetadataStore) -> Result<BackendConfig> {
    Ok(match meta.get_meta_str("backend")?.as_deref() {
        Some("local") => {
            BackendConfig::Local { path: meta.get_meta_str("local.path")?.ok_or_else(|| anyhow!("local.path ausente"))?.into() }
        }
        Some("telegram") => BackendConfig::Telegram {
            api_id: meta.get_meta_str("telegram.api_id")?.ok_or_else(|| anyhow!("telegram.api_id ausente"))?.parse()?,
            target: meta.get_meta_str("telegram.target")?.unwrap_or_default(),
        },
        Some("s3") => {
            let get = |k: &str| -> Result<String> { Ok(meta.get_meta_str(k)?.unwrap_or_default()) };
            BackendConfig::S3(S3Settings {
                endpoint: Some(get("s3.endpoint")?).filter(|e| !e.is_empty()),
                region: get("s3.region")?,
                bucket: get("s3.bucket")?,
                prefix: get("s3.prefix")?,
                path_style: get("s3.path_style")? == "1",
                access_key: get("secret.s3.access_key")?,
                secret_key: get("secret.s3.secret_key")?,
            })
        }
        Some("onedrive") => BackendConfig::OneDrive {
            client: meta.get_meta_str("onedrive.client")?.ok_or_else(|| anyhow!("onedrive.client ausente"))?,
            folder: meta.get_meta_str("onedrive.folder")?.ok_or_else(|| anyhow!("onedrive.folder ausente"))?,
            id: meta.get_meta_str("onedrive.id")?.ok_or_else(|| anyhow!("onedrive.id ausente"))?,
        },
        Some("webdav") => BackendConfig::WebDav(WebDavSettings {
            url: meta.get_meta_str("webdav.url")?.ok_or_else(|| anyhow!("webdav.url ausente"))?,
            username: meta.get_meta_str("secret.webdav.username")?.unwrap_or_default(),
            password: meta.get_meta_str("secret.webdav.password")?.unwrap_or_default(),
        }),
        other => bail!("backend desconhecido no índice: {other:?}"),
    })
}

/// Constrói o backend descrito no índice. Com `connect`, o Telegram precisa
/// estar logado ([`TelegramNotAuthorized`] caso contrário) e o destino é resolvido.
pub async fn backend_from_meta(repo: &Path, meta: &MetadataStore, connect: bool) -> Result<Box<dyn StorageBackend>> {
    let cfg = read_backend_config(meta)?;
    build_backend(repo, &cfg, connect).await
}

/// Como [`backend_from_meta`], a partir da configuração já lida (o futuro é
/// `Send`, o que a interface gráfica exige).
pub async fn build_backend(repo: &Path, cfg: &BackendConfig, connect: bool) -> Result<Box<dyn StorageBackend>> {
    let _ = (repo, connect);
    Ok(match cfg {
        BackendConfig::Local { path } => Box::new(LocalBackend::new(path)?),
        #[cfg(feature = "telegram")]
        BackendConfig::Telegram { api_id, target } => {
            let mut tg = telegram_backend(repo, *api_id, target).await?;
            if connect {
                if !tg.is_authorized().await? {
                    return Err(TelegramNotAuthorized.into());
                }
                tg.resolve_target().await?;
                // Destino `new`: o canal acabou de ser criado; grava o id para
                // não criar outro na próxima vez.
                let resolved = tg.target().as_config();
                if &resolved != target {
                    let cfg = BackendConfig::Telegram { api_id: *api_id, target: resolved };
                    write_backend_config(&open_meta(repo)?, &cfg)?;
                }
            }
            Box::new(tg)
        }
        #[cfg(not(feature = "telegram"))]
        BackendConfig::Telegram { .. } => bail!("esta compilação não inclui o backend Telegram"),
        #[cfg(feature = "http")]
        BackendConfig::S3(c) => Box::new(infinityfs_backends::S3Backend::new(infinityfs_backends::S3Config {
            endpoint: c.endpoint.clone(),
            region: c.region.clone(),
            bucket: c.bucket.clone(),
            prefix: c.prefix.clone(),
            path_style: c.path_style,
            access_key: c.access_key.clone(),
            secret_key: c.secret_key.clone(),
        })?),
        #[cfg(feature = "http")]
        BackendConfig::WebDav(c) => Box::new(infinityfs_backends::WebDavBackend::new(infinityfs_backends::WebDavConfig {
            url: c.url.clone(),
            username: c.username.clone(),
            password: c.password.clone(),
        })?),
        #[cfg(feature = "http")]
        BackendConfig::OneDrive { client, folder, id } => Box::new(infinityfs_backends::onedrive::OneDriveBackend::new(client, folder, id)?),
        #[cfg(not(feature = "http"))]
        BackendConfig::OneDrive { .. } => bail!("esta compilação não inclui OneDrive"),
        #[cfg(not(feature = "http"))]
        BackendConfig::S3(_) | BackendConfig::WebDav(_) => bail!("esta compilação não inclui os backends S3 e WebDAV"),
    })
}

/// Confere que o backend aceita gravar, ler e apagar (credenciais, permissões,
/// bucket/pasta existentes), com um objeto de teste. Só para S3 e WebDAV: no
/// Telegram isso deixaria mensagens no histórico.
pub async fn probe_backend(cfg: &BackendConfig, backend: &dyn StorageBackend) -> Result<()> {
    if !matches!(cfg, BackendConfig::OneDrive { .. } | BackendConfig::S3(_) | BackendConfig::WebDav(_)) {
        return Ok(());
    }
    let r = backend.put("ifsprobe", b"InfinityFS".to_vec()).await?;
    if backend.get(&r).await? != b"InfinityFS" {
        bail!("o backend devolveu um conteúdo diferente do gravado");
    }
    backend.delete(&r).await?;
    Ok(())
}

/// QR Code do login do Telegram em SVG (para a interface gráfica).
#[cfg(feature = "telegram")]
pub fn qr_svg(url: &str) -> Result<String> {
    use qrcode::render::svg;
    let code = qrcode::QrCode::new(url.as_bytes())?;
    Ok(code.render::<svg::Color>().min_dimensions(220, 220).quiet_zone(true).build())
}

/// QR Code do login do Telegram para o terminal (meio bloco por módulo).
/// Pensado para fundo escuro, o padrão do Windows Terminal: os módulos escuros
/// são o próprio fundo e a margem é desenhada em branco.
#[cfg(feature = "telegram")]
pub fn qr_text(url: &str) -> Result<String> {
    use qrcode::render::unicode::Dense1x2;
    let code = qrcode::QrCode::new(url.as_bytes())?;
    Ok(code.render::<Dense1x2>().dark_color(Dense1x2::Light).light_color(Dense1x2::Dark).quiet_zone(true).build())
}

/// Nome do canal a criar, se o destino do Telegram for `new`/`new:Nome`.
fn new_channel_name(target: &str) -> Option<String> {
    #[cfg(feature = "telegram")]
    if let infinityfs_backends::TelegramTarget::New(name) = infinityfs_backends::TelegramTarget::parse(target) {
        return Some(name);
    }
    let _ = target;
    None
}

/// Cria um canal privado com a sessão do repositório (que precisa estar
/// logada) e devolve o id dele (`-100…`), para usar como destino.
#[cfg(feature = "telegram")]
pub async fn create_telegram_channel(repo: &Path, api_id: Option<i32>, name: &str) -> Result<i64> {
    let tg = telegram_for(repo, api_id).await?;
    if !tg.is_authorized().await? {
        return Err(TelegramNotAuthorized.into());
    }
    Ok(tg.create_channel(name).await?)
}

/// Conecta ao Telegram com a sessão do repositório (sem exigir login).
#[cfg(feature = "telegram")]
pub async fn connect_telegram(repo: &Path, meta: &MetadataStore) -> Result<infinityfs_backends::TelegramBackend> {
    match read_backend_config(meta)? {
        BackendConfig::Telegram { api_id, target } => telegram_backend(repo, api_id, &target).await,
        _ => bail!("este repositório não usa o backend telegram"),
    }
}

/// Conexão ao Telegram com a sessão do repositório: com o `api_id` do índice
/// ou, se o repositório ainda não usa o Telegram (para migrar para ele), com
/// o informado. Não exige login.
#[cfg(feature = "telegram")]
pub async fn telegram_for(repo: &Path, api_id: Option<i32>) -> Result<infinityfs_backends::TelegramBackend> {
    let cfg = read_backend_config(&open_meta(repo)?)?;
    let (id, target) = match (cfg, api_id) {
        (BackendConfig::Telegram { api_id, target }, None) => (api_id, target),
        (BackendConfig::Telegram { target, .. }, Some(id)) => (id, target),
        (_, Some(id)) => (id, "me".into()),
        (_, None) => bail!("este repositório não usa o Telegram: informe o api_id (na linha de comando: --api-id ou TG_API_ID)"),
    };
    telegram_backend(repo, id, &target).await
}

#[cfg(feature = "telegram")]
pub async fn telegram_backend(repo: &Path, api_id: i32, target: &str) -> Result<infinityfs_backends::TelegramBackend> {
    use infinityfs_backends::{TelegramBackend, TelegramTarget};
    Ok(TelegramBackend::connect(&repo.join(SESSION_FILE), api_id, TelegramTarget::parse(target)).await?)
}

/// Cria um repositório. `passphrase = None` desativa a criptografia.
pub async fn create_repo(repo: &Path, cfg: &BackendConfig, passphrase: Option<&str>, opts: EngineOptions) -> Result<Engine> {
    std::fs::create_dir_all(repo)?;
    let meta = MetadataStore::open(&repo.join(DB_FILE))?;
    if meta.get_meta_str("format_version")?.is_some() {
        bail!("já existe um repositório em {}", repo.display());
    }
    write_backend_config(&meta, cfg)?;
    let cfg = read_backend_config(&meta)?; // caminho já absoluto
    let backend = build_backend(repo, &cfg, false).await?;
    if let Err(e) = probe_backend(&cfg, backend.as_ref()).await {
        drop(meta);
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(repo.join(format!("{DB_FILE}{ext}")));
        }
        return Err(e.context(format!("o backend {} não aceitou gravar", cfg.kind())));
    }
    Ok(Engine::init(meta, backend, passphrase, opts)?)
}

/// Abre um repositório. `passphrase` só é chamada se o repositório for cifrado.
pub async fn open_engine(repo: &Path, passphrase: impl FnOnce() -> Result<String>) -> Result<Engine> {
    let meta = open_meta(repo)?;
    if meta.get_meta_str("format_version")?.is_none() {
        bail!("o repositório em {} não foi inicializado (init ou restore incompleto)", repo.display());
    }
    let cfg = read_backend_config(&meta)?;
    let backend = build_backend(repo, &cfg, true).await?;
    let pass = if Engine::is_encrypted(&meta)? { Some(passphrase()?) } else { None };
    Ok(Engine::open(meta, backend, pass.as_deref())?)
}

/// O repositório é cifrado (pede senha para abrir)?
pub fn is_encrypted(repo: &Path) -> Result<bool> {
    Ok(Engine::is_encrypted(&open_meta(repo)?)?)
}

/// Confere a senha do repositório sem abri-lo nem conectar ao backend.
pub fn check_passphrase(repo: &Path, passphrase: &str) -> Result<()> {
    Ok(Engine::check_passphrase(&open_meta(repo)?, passphrase)?)
}

/// Ajustes de cache e pré-busca.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheSettings {
    /// Cache de blocos decifrados em memória, em MiB.
    pub memory_mib: usize,
    /// Cache em disco de blocos cifrados, em MiB (0 desliga).
    pub disk_mib: u64,
    /// Blocos baixados adiantado em leitura sequencial (0 desliga).
    pub readahead: usize,
}

impl Default for CacheSettings {
    fn default() -> Self {
        Self { memory_mib: 256, disk_mib: 4096, readahead: 2 }
    }
}

/// Aplica os ajustes de cache ao motor (antes de compartilhá-lo).
pub fn apply_cache(engine: Engine, repo: &Path, cache: &CacheSettings) -> Result<Engine> {
    let mut engine = engine.with_cache_bytes(cache.memory_mib * 1024 * 1024).with_prefetch_parallel(cache.readahead.max(1));
    if cache.disk_mib > 0 {
        engine = engine.with_disk_cache(DiskCache::open(repo.join(CACHE_DIR), cache.disk_mib * 1024 * 1024)?);
    }
    Ok(engine)
}

/// Cria a camada virtual (arquivos em edição e fila de envio) sobre o motor.
/// Envios pendentes de uma execução anterior são retomados.
pub fn start_vfs(engine: Arc<Engine>, repo: &Path, cache: &CacheSettings, rt: tokio::runtime::Handle) -> Result<Arc<Vfs>> {
    let vfs = Vfs::new(engine, rt, staging_dir(repo), DEFAULT_CAPACITY)?;
    vfs.set_readahead(cache.readahead);
    Ok(vfs)
}

/// Envia o backup do índice (só se mudou, a menos que `force`) e registra o
/// resultado no monitor de atividade.
pub async fn backup(engine: &Engine, force: bool) -> Result<BackupOutcome> {
    let r = engine.backup_index(force).await;
    match &r {
        Ok(BackupOutcome::Uploaded(s)) => engine.activity().info(format!("Backup do índice enviado ({}).", human(s.size))),
        Ok(BackupOutcome::Unchanged) => {}
        Err(e) => engine.activity().error(format!("Falha no backup do índice: {e}")),
    }
    Ok(r?)
}

/// Tarefa que faz backup do índice a cada [`BACKUP_INTERVAL`] quando não há
/// envios pendentes. Aborte o `JoinHandle` para parar.
pub fn spawn_periodic_backup(vfs: Arc<Vfs>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut waited = Duration::ZERO;
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            waited += Duration::from_secs(5);
            if waited >= BACKUP_INTERVAL && vfs.pending_uploads() == 0 {
                waited = Duration::ZERO;
                let _ = backup(vfs.engine(), false).await;
            }
        }
    })
}

/// Data e hora em UTC, "AAAA-MM-DD HH:MM", sem depender de crates de data.
pub fn fmt_time(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (h, m) = (rem / 3600, (rem % 3600) / 60);
    // Algoritmo de Howard Hinnant (civil_from_days).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if mo <= 2 { 1 } else { 0 };
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{m:02}")
}

/// Tamanho legível ("1.5 GiB").
pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "telegram")]
    #[test]
    fn qr_code_rendering() {
        let url = infinityfs_backends::qr_login_url(&[7u8; 32]);
        let svg = qr_svg(&url).unwrap();
        assert!(svg.contains("<svg") && svg.contains("</svg>"));
        let text = qr_text(&url).unwrap();
        // Código de 32 bytes em base64 cabe num QR versão 4+ (33+ módulos): meia
        // linha por módulo, mais a margem.
        assert!(text.lines().count() >= 18, "{text}");
        if std::env::var_os("SHOW_QR").is_some() {
            println!("{url}
{text}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn create_open_and_summarize_local_repo() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let cfg = BackendConfig::Local { path: dir.path().join("blocks") };
        let opts = EngineOptions { chunk_size: 1000, chunker: infinityfs_core::Chunker::Fixed, compression_level: Some(1) };
        let e = create_repo(&repo, &cfg, Some("senha de teste longa"), opts)
            .await
            .unwrap();
        e.put_bytes(b"oi", "/a.txt").await.unwrap();
        drop(e);
        assert!(create_repo(&repo, &cfg, None, EngineOptions::default()).await.is_err());

        let s = summarize(&repo).unwrap();
        assert!(s.initialized && s.encrypted);
        assert_eq!(s.backend.as_deref(), Some("local"));
        assert_eq!(s.files, 1);

        assert!(open_engine(&repo, || Ok("errada".into())).await.is_err());
        let e = open_engine(&repo, || Ok("senha de teste longa".into())).await.unwrap();
        assert_eq!(e.get_bytes("/a.txt").await.unwrap(), b"oi");
    }

    #[test]
    fn open_engine_future_is_send() {
        fn send<T: Send>(_: T) {}
        let repo = PathBuf::from("x");
        send(open_engine(&repo, || Ok(String::new())));
        send(create_repo(&repo, &BackendConfig::Local { path: "y".into() }, None, EngineOptions::default()));
    }

    #[test]
    fn onedrive_default_and_override() {
        assert_eq!(onedrive_client_id(None), ONEDRIVE_CLIENT_ID);
        assert_eq!(onedrive_client_id(Some("   ")), ONEDRIVE_CLIENT_ID);
        assert_eq!(onedrive_client_id(Some("  custom  ")), "custom");
        let dir = tempfile::tempdir().unwrap();
        let meta = MetadataStore::open(&dir.path().join("i.db")).unwrap();
        let cfg = BackendConfig::OneDrive { client: "custom".into(), folder: "lab".into(), id: "abc".into() };
        write_backend_config(&meta, &cfg).unwrap();
        assert_eq!(read_backend_config(&meta).unwrap(), cfg);
    }

    #[test]
    fn remote_configs_roundtrip_and_secrets_stay_out_of_backups() {
        let dir = tempfile::tempdir().unwrap();
        let meta = MetadataStore::open(&dir.path().join("i.db")).unwrap();
        let s3 = BackendConfig::S3(S3Settings {
            endpoint: Some("https://s3.us-west-004.backblazeb2.com".into()),
            region: "us-west-004".into(),
            bucket: "balde".into(),
            prefix: "/infinity/".into(),
            path_style: true,
            access_key: "AK-SECRETO".into(),
            secret_key: "SK-SECRETO".into(),
        });
        write_backend_config(&meta, &s3).unwrap();
        let BackendConfig::S3(back) = read_backend_config(&meta).unwrap() else { panic!() };
        assert_eq!(back.prefix, "infinity");
        assert_eq!(back.location(), "s3://balde/infinity (https://s3.us-west-004.backblazeb2.com)");
        assert_eq!(BackendConfig::S3(S3Settings { prefix: "/infinity/".into(), ..back }), s3);
        assert!(!format!("{s3:?}").contains("SECRETO"));

        let dav = BackendConfig::WebDav(WebDavSettings {
            url: "https://nuvem.exemplo.com/dav/".into(),
            username: "ana".into(),
            password: "SENHA-SECRETA".into(),
        });
        write_backend_config(&meta, &dav).unwrap();
        assert_eq!(read_backend_config(&meta).unwrap(), dav);
        assert!(!format!("{dav:?}").contains("SECRETA"));

        // O snapshot que vai para o backup não leva credenciais.
        let snap = dir.path().join("snap.db");
        meta.snapshot_to(&snap).unwrap();
        let copy = MetadataStore::open(&snap).unwrap();
        assert_eq!(copy.get_meta_str("webdav.url").unwrap().as_deref(), Some("https://nuvem.exemplo.com/dav/"));
        for k in ["secret.webdav.password", "secret.s3.secret_key", "secret.s3.access_key"] {
            assert_eq!(copy.get_meta(k).unwrap(), None, "{k}");
        }
        assert!(MACHINE_KEYS.contains(&"secret.webdav.password"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn create_repo_fails_cleanly_when_backend_rejects_writes() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        // Nada escuta nessa porta: o teste de gravação falha e o índice não fica pela metade.
        let cfg = BackendConfig::WebDav(WebDavSettings { url: "http://127.0.0.1:9/dav".into(), ..Default::default() });
        let err = create_repo(&repo, &cfg, None, EngineOptions::default()).await.err().unwrap();
        assert!(format!("{err:#}").contains("webdav"), "{err:#}");
        assert!(!repo.join(DB_FILE).exists());
    }

    #[test]
    fn human_sizes() {
        assert_eq!(human(0), "0 B");
        assert_eq!(human(1536), "1.5 KiB");
        assert_eq!(human(5 * 1024 * 1024 * 1024), "5.0 GiB");
    }
}
