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

pub const DB_FILE: &str = "index.db";
pub const SESSION_FILE: &str = "telegram.session";
/// Pasta do cache de blocos em disco, dentro do repositório.
pub const CACHE_DIR: &str = "cache";
/// Intervalo do backup automático do índice com a unidade montada.
pub const BACKUP_INTERVAL: Duration = Duration::from_secs(300);

/// Chaves de configuração que pertencem à máquina, não ao repositório
/// (não vêm no backup do índice; são preservadas na restauração).
pub const MACHINE_KEYS: [&str; 4] = ["backend", "local.path", "telegram.api_id", "telegram.target"];

/// Pasta padrão do repositório: `%APPDATA%\InfinityFS\default` no Windows,
/// `~/.local/share/InfinityFS/default` no Linux.
pub fn default_repo() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("XDG_DATA_HOME"))
        .map(PathBuf::from)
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
    let location = match backend.as_deref() {
        Some("local") => meta.get_meta_str("local.path")?,
        Some("telegram") => meta.get_meta_str("telegram.target")?,
        _ => None,
    };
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
            }
            Box::new(tg)
        }
        #[cfg(not(feature = "telegram"))]
        BackendConfig::Telegram { .. } => bail!("esta compilação não inclui o backend Telegram"),
    })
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

    #[tokio::test(flavor = "multi_thread")]
    async fn create_open_and_summarize_local_repo() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let cfg = BackendConfig::Local { path: dir.path().join("blocks") };
        let e = create_repo(&repo, &cfg, Some("senha de teste longa"), EngineOptions { chunk_size: 1000, compression_level: Some(1) })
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
    fn human_sizes() {
        assert_eq!(human(0), "0 B");
        assert_eq!(human(1536), "1.5 KiB");
        assert_eq!(human(5 * 1024 * 1024 * 1024), "5.0 GiB");
    }
}
