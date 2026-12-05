//! Comandos chamados pelo frontend (`invoke`).

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use anyhow::anyhow;
use infinityfs_app::{BackendConfig, CacheSettings, RepoSummary};
use infinityfs_core::{EngineOptions, LogLevel, RepoLock, TransferKind};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};

use crate::error::{CmdError, CmdResult};
use crate::files;
use crate::state::{AppState, Session};

// ---- repositórios ---------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoInfo {
    path: String,
    name: String,
    initialized: bool,
    backend: Option<String>,
    location: Option<String>,
    encrypted: bool,
    files: u64,
    logical_bytes: u64,
    stored_bytes: u64,
    last_backup: Option<i64>,
    telegram_logged_in: Option<bool>,
    /// Problema ao ler o repositório (ex.: em uso por outro programa).
    error: Option<String>,
}

fn repo_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

fn repo_info(path: &Path) -> RepoInfo {
    let base = |error| RepoInfo {
        path: path.display().to_string(),
        name: repo_name(path),
        initialized: false,
        backend: None,
        location: None,
        encrypted: false,
        files: 0,
        logical_bytes: 0,
        stored_bytes: 0,
        last_backup: None,
        telegram_logged_in: None,
        error,
    };
    match infinityfs_app::summarize(path) {
        Ok(RepoSummary {
            initialized,
            backend,
            location,
            encrypted,
            files,
            logical_bytes,
            stored_bytes,
            last_backup,
            telegram_logged_in,
            ..
        }) => RepoInfo {
            initialized,
            backend,
            location,
            encrypted,
            files,
            logical_bytes,
            stored_bytes,
            last_backup,
            telegram_logged_in,
            ..base(None)
        },
        Err(e) => base(Some(format!("{e:#}"))),
    }
}

/// Repositórios na pasta padrão mais os caminhos extras lembrados pela interface.
#[tauri::command]
pub async fn list_repos(extra: Vec<String>) -> CmdResult<Vec<RepoInfo>> {
    tokio::task::spawn_blocking(move || {
        let mut paths: Vec<PathBuf> = Vec::new();
        if let Ok(dir) = std::fs::read_dir(infinityfs_app::repos_root()) {
            for e in dir.flatten() {
                if e.path().join(infinityfs_app::DB_FILE).exists() {
                    paths.push(e.path());
                }
            }
        }
        paths.sort();
        for p in extra.into_iter().map(PathBuf::from) {
            if !paths.contains(&p) && p.join(infinityfs_app::DB_FILE).exists() {
                paths.push(p);
            }
        }
        paths.iter().map(|p| repo_info(p)).collect()
    })
    .await
    .map_err(|e| CmdError::new("error", e.to_string()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewRepo {
    /// Nome (pasta dentro da pasta padrão) ou caminho completo.
    name: String,
    /// `local` ou `telegram`.
    backend: String,
    blocks_path: Option<String>,
    api_id: Option<i32>,
    target: Option<String>,
    /// `None` = sem criptografia.
    passphrase: Option<String>,
}

#[tauri::command]
pub async fn create_repo(req: NewRepo) -> CmdResult<RepoInfo> {
    let name = req.name.trim();
    if name.is_empty() {
        return Err(CmdError::new("error", "informe o nome do repositório"));
    }
    let path = if Path::new(name).is_absolute() {
        PathBuf::from(name)
    } else {
        if name.contains(['/', '\\', ':']) || name == "." || name == ".." {
            return Err(CmdError::new("error", "nome inválido (use letras, números, - e _)"));
        }
        infinityfs_app::repos_root().join(name)
    };
    let cfg = match req.backend.as_str() {
        "local" => {
            let blocks = req.blocks_path.filter(|p| !p.trim().is_empty());
            BackendConfig::Local { path: blocks.ok_or_else(|| CmdError::new("error", "escolha a pasta dos blocos"))?.into() }
        }
        "telegram" => BackendConfig::Telegram {
            api_id: req.api_id.ok_or_else(|| CmdError::new("error", "informe o api_id do Telegram"))?,
            target: req.target.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| "me".into()),
        },
        other => return Err(CmdError::new("error", format!("backend desconhecido: {other}"))),
    };
    if let Some(p) = &req.passphrase {
        if p.chars().count() < 12 {
            return Err(CmdError::new("error", "use uma senha com pelo menos 12 caracteres"));
        }
    }
    let engine = infinityfs_app::create_repo(&path, &cfg, req.passphrase.as_deref(), EngineOptions::default()).await?;
    drop(engine);
    Ok(repo_info(&path))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CacheArgs {
    memory_mib: Option<usize>,
    disk_mib: Option<u64>,
    readahead: Option<usize>,
}

#[tauri::command]
pub async fn open_repo(state: State<'_, AppState>, path: String, passphrase: Option<String>, cache: Option<CacheArgs>) -> CmdResult<()> {
    if state.has_session() {
        return Err(CmdError::new("error", "feche o repositório atual antes de abrir outro"));
    }
    let repo = PathBuf::from(&path);
    let lock = RepoLock::acquire(&repo)?;
    let engine = infinityfs_app::open_engine(&repo, || {
        passphrase.filter(|p| !p.is_empty()).ok_or_else(|| anyhow!(CmdErrorMarker::PassphraseRequired))
    })
    .await
    .map_err(|e| {
        if e.is::<CmdErrorMarker>() {
            CmdError::new("passphraseRequired", "este repositório é cifrado: informe a senha")
        } else {
            e.into()
        }
    })?;
    let defaults = CacheSettings::default();
    let cache = cache.unwrap_or_default();
    let cache = CacheSettings {
        memory_mib: cache.memory_mib.unwrap_or(defaults.memory_mib),
        disk_mib: cache.disk_mib.unwrap_or(defaults.disk_mib),
        readahead: cache.readahead.unwrap_or(defaults.readahead),
    };
    let engine = Arc::new(infinityfs_app::apply_cache(engine, &repo, &cache)?);
    let vfs = infinityfs_app::start_vfs(engine, &repo, &cache, tokio::runtime::Handle::current())?;
    let resumed = vfs.pending_uploads();
    let activity = Arc::clone(vfs.engine().activity());
    state.install(Session::new(repo.clone(), vfs, cache, lock))?;
    activity.info(format!("Repositório {} aberto.", repo_name(&repo)));
    if resumed > 0 {
        activity.info(format!("Retomando {resumed} envio(s) pendente(s) da última sessão."));
    }
    Ok(())
}

#[derive(Debug)]
enum CmdErrorMarker {
    PassphraseRequired,
}

impl std::fmt::Display for CmdErrorMarker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("senha necessária")
    }
}

impl std::error::Error for CmdErrorMarker {}

/// Fecha o repositório: desmonta, espera os envios (a menos que `force`; eles
/// seriam retomados na próxima abertura) e faz o backup do índice.
#[tauri::command]
pub async fn close_repo(state: State<'_, AppState>, force: bool) -> CmdResult<()> {
    let Some(s) = state.peek() else { return Ok(()) };
    s.closing.store(true, Ordering::Release);
    let activity = Arc::clone(s.vfs.engine().activity());
    unmount_session(&s)?;
    if !force {
        while s.vfs.pending_uploads() > 0 {
            // Outro pedido (fechar sem esperar) já fechou a sessão.
            if state.peek().is_none_or(|cur| !Arc::ptr_eq(&cur, &s)) {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
    if s.vfs.pending_uploads() == 0 {
        let _ = infinityfs_app::backup(s.vfs.engine(), false).await;
    } else {
        activity.warn(format!("{} envio(s) serão retomados na próxima abertura.", s.vfs.pending_uploads()));
    }
    drop(s);
    // Solta o motor, a camada virtual e a trava do repositório.
    state.take();
    Ok(())
}

#[tauri::command]
pub fn exit_app(app: AppHandle) {
    app.exit(0);
}

// ---- login do Telegram -------------------------------------------------------------

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LoginEvent {
    /// `code`, `password`, `done` ou `error`.
    stage: &'static str,
    /// Dica da senha, nome da conta ou mensagem de erro.
    detail: Option<String>,
}

/// Inicia o login; o progresso chega pelo evento `telegram-login` e as
/// respostas (código, senha) vão por [`telegram_login_answer`].
#[tauri::command]
pub async fn telegram_login_start(
    app: AppHandle,
    state: State<'_, AppState>,
    repo: String,
    phone: String,
    api_hash: String,
    api_id: Option<i32>,
) -> CmdResult<()> {
    #[cfg(feature = "telegram")]
    {
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        *state.login.lock().unwrap() = Some(tx);
        let rx = std::sync::Mutex::new(rx);
        tauri::async_runtime::spawn(async move {
            let emit = |stage, detail| {
                let _ = app.emit("telegram-login", LoginEvent { stage, detail });
            };
            let ask = |stage, detail| -> String {
                emit(stage, detail);
                tokio::task::block_in_place(|| rx.lock().unwrap().recv().unwrap_or_default())
            };
            let r: anyhow::Result<String> = async {
                let tg = infinityfs_app::telegram_for(Path::new(&repo), api_id).await?;
                if tg.is_authorized().await? {
                    return Ok("(sessão já ativa)".into());
                }
                Ok(tg.login(&phone, &api_hash, || ask("code", None), |hint| ask("password", hint.map(str::to_owned))).await?)
            }
            .await;
            match r {
                Ok(who) => emit("done", Some(who)),
                Err(e) => emit("error", Some(format!("{e:#}"))),
            }
        });
        Ok(())
    }
    #[cfg(not(feature = "telegram"))]
    {
        let _ = (app, state, repo, phone, api_hash, api_id);
        Err(CmdError::new("error", "esta compilação não inclui o backend Telegram"))
    }
}

#[tauri::command]
pub fn telegram_login_answer(state: State<'_, AppState>, value: String) -> CmdResult<()> {
    let tx = state.login.lock().unwrap();
    let tx = tx.as_ref().ok_or_else(|| CmdError::new("error", "nenhum login em andamento"))?;
    tx.send(value).map_err(|_| CmdError::new("error", "o login já terminou"))
}

#[tauri::command]
pub fn telegram_login_cancel(state: State<'_, AppState>) {
    state.login.lock().unwrap().take();
}

// ---- canais do Telegram e migração ------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatDto {
    id: i64,
    title: String,
    kind: &'static str,
    username: Option<String>,
    can_post: bool,
}

/// Canais e grupos da conta logada na sessão do repositório.
#[tauri::command]
pub async fn telegram_chats(repo: String, api_id: Option<i32>) -> CmdResult<Vec<ChatDto>> {
    #[cfg(feature = "telegram")]
    {
        let tg = infinityfs_app::telegram_for(Path::new(&repo), api_id).await?;
        if !tg.is_authorized().await? {
            return Err(anyhow::Error::from(infinityfs_app::TelegramNotAuthorized).into());
        }
        Ok(tg
            .list_chats()
            .await?
            .into_iter()
            .map(|c| ChatDto { id: c.id, title: c.title, kind: c.kind, username: c.username, can_post: c.can_post })
            .collect())
    }
    #[cfg(not(feature = "telegram"))]
    {
        let _ = (repo, api_id);
        Err(CmdError::new("error", "esta compilação não inclui o backend Telegram"))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrateReq {
    /// `local` ou `telegram`.
    backend: String,
    path: Option<String>,
    api_id: Option<i32>,
    target: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct MigrateEvent {
    done: u64,
    total: u64,
    bytes: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrateResult {
    copied: u64,
    total: u64,
    forwarded: bool,
    deleted_old: u64,
    delete_failures: u64,
}

/// Muda o destino dos blocos de um repositório fechado; o progresso chega
/// pelo evento `migrate-progress`.
#[tauri::command]
pub async fn migrate_repo(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    req: MigrateReq,
    passphrase: Option<String>,
    delete_old: bool,
) -> CmdResult<MigrateResult> {
    let repo = PathBuf::from(&path);
    if state.peek().is_some_and(|s| s.repo == repo) {
        return Err(CmdError::new("error", "feche o repositório antes de mudar o destino"));
    }
    let current = infinityfs_app::read_backend_config(&infinityfs_app::open_meta(&repo)?)?;
    let cfg = match req.backend.as_str() {
        "local" => BackendConfig::Local {
            path: req.path.filter(|p| !p.trim().is_empty()).ok_or_else(|| CmdError::new("error", "escolha a nova pasta"))?.into(),
        },
        "telegram" => BackendConfig::Telegram {
            api_id: req
                .api_id
                .or(match &current {
                    BackendConfig::Telegram { api_id, .. } => Some(*api_id),
                    _ => None,
                })
                .ok_or_else(|| CmdError::new("error", "informe o api_id do Telegram"))?,
            target: req.target.filter(|t| !t.trim().is_empty()).ok_or_else(|| CmdError::new("error", "escolha o chat"))?,
        },
        other => return Err(CmdError::new("error", format!("backend desconhecido: {other}"))),
    };
    let _lock = RepoLock::acquire(&repo)?;
    let r = infinityfs_app::migrate::migrate(
        &repo,
        &cfg,
        || passphrase.filter(|p| !p.is_empty()).ok_or_else(|| anyhow!(CmdErrorMarker::PassphraseRequired)),
        delete_old,
        |p| {
            let _ = app.emit("migrate-progress", MigrateEvent { done: p.done, total: p.total, bytes: p.bytes });
        },
    )
    .await
    .map_err(|e| {
        if e.is::<CmdErrorMarker>() {
            CmdError::new("passphraseRequired", "este repositório é cifrado: informe a senha")
        } else {
            e.into()
        }
    })?;
    Ok(MigrateResult {
        copied: r.copied,
        total: r.total,
        forwarded: r.forwarded,
        deleted_old: r.deleted_old,
        delete_failures: r.delete_failures,
    })
}

// ---- monitor ---------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenRepo {
    path: String,
    name: String,
    backend: String,
    encrypted: bool,
    mount_point: Option<String>,
    closing: bool,
    files: u64,
    logical_bytes: u64,
    stored_bytes: u64,
    unique_chunks: u64,
    last_backup: Option<i64>,
    disk_cache_bytes: u64,
    disk_cache_blocks: u64,
    disk_cache_limit: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferDto {
    id: u64,
    /// `upload` ou `download`.
    kind: &'static str,
    label: String,
    total: u64,
    done: u64,
    started: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogDto {
    seq: u64,
    time: i64,
    /// `info`, `warning` ou `error`.
    level: &'static str,
    message: String,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CountersDto {
    bytes_up: u64,
    bytes_down: u64,
    chunks_up: u64,
    chunks_dedup: u64,
    chunks_down: u64,
    hits_memory: u64,
    hits_disk: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueItem {
    path: String,
    size: u64,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    repo: Option<OpenRepo>,
    transfers: Vec<TransferDto>,
    queue: Vec<QueueItem>,
    counters: CountersDto,
    log: Vec<LogDto>,
}

/// Estado atual para o monitor. `log_after`: último `seq` já exibido.
#[tauri::command]
pub async fn status(state: State<'_, AppState>, log_after: u64) -> CmdResult<Status> {
    let Some(s) = state.peek() else { return Ok(Status::default()) };
    let engine = s.vfs.engine();
    let snap = engine.activity().snapshot(log_after);
    let (files, logical_bytes, stored_bytes, unique_chunks, last_backup) = {
        let meta = engine.meta();
        let st = meta.stats()?;
        let last = meta.get_meta_str("backup.last_created")?.and_then(|v| v.parse().ok());
        (st.files, st.logical_bytes, st.stored_bytes, st.chunks, last)
    };
    let (disk_cache_bytes, disk_cache_blocks) =
        engine.disk_cache().map(|c| (c.used(), c.len() as u64)).unwrap_or_default();
    let c = snap.counters;
    Ok(Status {
        repo: Some(OpenRepo {
            path: s.repo.display().to_string(),
            name: repo_name(&s.repo),
            backend: engine.backend_name().to_owned(),
            encrypted: engine.encrypted(),
            mount_point: s.mount_point(),
            closing: s.closing.load(Ordering::Acquire),
            files,
            logical_bytes,
            stored_bytes,
            unique_chunks,
            last_backup,
            disk_cache_bytes,
            disk_cache_blocks,
            disk_cache_limit: s.cache.disk_mib * 1024 * 1024,
        }),
        transfers: snap
            .transfers
            .into_iter()
            .map(|t| TransferDto {
                id: t.id,
                kind: match t.kind {
                    TransferKind::Upload => "upload",
                    TransferKind::Download => "download",
                },
                label: t.label,
                total: t.total,
                done: t.done,
                started: t.started,
            })
            .collect(),
        queue: s.vfs.upload_queue().into_iter().map(|(path, size)| QueueItem { path, size }).collect(),
        counters: CountersDto {
            bytes_up: c.bytes_up,
            bytes_down: c.bytes_down,
            chunks_up: c.chunks_up,
            chunks_dedup: c.chunks_dedup,
            chunks_down: c.chunks_down,
            hits_memory: c.hits_memory,
            hits_disk: c.hits_disk,
        },
        log: snap
            .log
            .into_iter()
            .map(|e| LogDto {
                seq: e.seq,
                time: e.time,
                level: match e.level {
                    LogLevel::Info => "info",
                    LogLevel::Warning => "warning",
                    LogLevel::Error => "error",
                },
                message: e.message,
            })
            .collect(),
    })
}

// ---- arquivos ------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    name: String,
    path: String,
    is_dir: bool,
    size: u64,
    modified: i64,
    /// Aguardando ou em envio ao backend.
    uploading: bool,
}

#[tauri::command]
pub async fn list_dir(state: State<'_, AppState>, path: String) -> CmdResult<Vec<Entry>> {
    let s = state.current()?;
    tokio::task::spawn_blocking(move || {
        let queue: std::collections::HashSet<String> =
            s.vfs.upload_queue().into_iter().map(|(p, _)| p.to_ascii_lowercase()).collect();
        let mut out: Vec<Entry> = s
            .vfs
            .list(&path)?
            .into_iter()
            .map(|(name, a)| {
                let full = files::join(&path, &name);
                Entry {
                    uploading: queue.contains(&full.to_ascii_lowercase()),
                    path: full,
                    name,
                    is_dir: a.is_dir,
                    size: a.size,
                    modified: a.modified,
                }
            })
            .collect();
        out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        Ok(out)
    })
    .await
    .map_err(|e| CmdError::new("error", e.to_string()))?
}

/// Roda `f` numa thread de bloqueio com a sessão atual.
async fn blocking<T: Send + 'static>(
    state: &State<'_, AppState>,
    f: impl FnOnce(&Session) -> anyhow::Result<T> + Send + 'static,
) -> CmdResult<T> {
    let s = state.current()?;
    tokio::task::spawn_blocking(move || f(&s))
        .await
        .map_err(|e| CmdError::new("error", e.to_string()))?
        .map_err(Into::into)
}

#[tauri::command]
pub async fn mkdir(state: State<'_, AppState>, path: String) -> CmdResult<()> {
    blocking(&state, move |s| files::ensure_dir(&s.vfs, &path)).await
}

#[tauri::command]
pub async fn rename(state: State<'_, AppState>, src: String, dst: String) -> CmdResult<()> {
    blocking(&state, move |s| files::rename(&s.vfs, &src, &dst)).await
}

#[tauri::command]
pub async fn delete(state: State<'_, AppState>, paths: Vec<String>) -> CmdResult<()> {
    blocking(&state, move |s| {
        for p in &paths {
            files::delete(&s.vfs, p)?;
        }
        s.vfs.engine().activity().info(match paths.as_slice() {
            [one] => format!("Apagado: {one}"),
            many => format!("{} itens apagados.", many.len()),
        });
        Ok(())
    })
    .await
}

/// Envia arquivos/pastas locais para `dest` em segundo plano; o progresso
/// aparece no monitor.
#[tauri::command]
pub async fn upload(state: State<'_, AppState>, sources: Vec<String>, dest: String) -> CmdResult<()> {
    let s = state.current()?;
    tokio::task::spawn_blocking(move || {
        for src in sources {
            if let Err(e) = files::upload(&s.vfs, Path::new(&src), &dest) {
                s.vfs.engine().activity().error(format!("Falha ao enviar {src}: {e:#}"));
            }
        }
    });
    Ok(())
}

/// Baixa arquivos/pastas para a pasta local `dest` em segundo plano.
#[tauri::command]
pub async fn download(state: State<'_, AppState>, paths: Vec<String>, dest: String) -> CmdResult<()> {
    let s = state.current()?;
    tokio::task::spawn_blocking(move || {
        let activity = Arc::clone(s.vfs.engine().activity());
        for p in paths {
            match files::download(&s.vfs, &p, Path::new(&dest)) {
                Ok(()) => activity.info(format!("Baixado: {p} → {dest}")),
                Err(e) => activity.error(format!("Falha ao baixar {p}: {e:#}")),
            }
        }
    });
    Ok(())
}

// ---- montagem ------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MountPoints {
    supported: bool,
    /// Letras livres (Windows).
    free: Vec<String>,
    default: String,
}

#[tauri::command]
pub fn mount_points() -> MountPoints {
    #[cfg(feature = "mount")]
    {
        use infinityfs_app::mount;
        MountPoints {
            supported: cfg!(any(windows, target_os = "linux")),
            free: mount::free_drive_letters(),
            default: mount::default_mount_point(),
        }
    }
    #[cfg(not(feature = "mount"))]
    MountPoints { supported: false, free: Vec::new(), default: String::new() }
}

#[tauri::command]
pub async fn mount(state: State<'_, AppState>, mount_point: String) -> CmdResult<String> {
    #[cfg(feature = "mount")]
    {
        let s = state.current()?;
        if s.is_mounted() {
            return Err(CmdError::new("error", "o repositório já está montado"));
        }
        let target = infinityfs_app::mount::MountTarget::new(mount_point);
        let vfs = Arc::clone(&s.vfs);
        let mounted = tokio::task::block_in_place(|| infinityfs_app::mount::mount(vfs, &target))?;
        let point = mounted.mount_point().to_owned();
        *s.mounted.lock().unwrap() = Some(mounted);
        s.vfs.engine().activity().info(format!("Montado em {point}."));
        Ok(point)
    }
    #[cfg(not(feature = "mount"))]
    {
        let _ = (state, mount_point);
        Err(CmdError::new("error", "esta compilação não inclui montagem"))
    }
}

fn unmount_session(s: &Session) -> CmdResult<()> {
    let mounted = s.mounted.lock().unwrap().take();
    #[cfg(feature = "mount")]
    if let Some(m) = mounted {
        let point = m.mount_point().to_owned();
        tokio::task::block_in_place(|| m.unmount());
        s.vfs.engine().activity().info(format!("{point} desmontado."));
    }
    #[cfg(not(feature = "mount"))]
    let _ = mounted;
    Ok(())
}

#[tauri::command]
pub async fn unmount(state: State<'_, AppState>) -> CmdResult<()> {
    let s = state.current()?;
    unmount_session(&s)
}

// ---- manutenção ----------------------------------------------------------------

#[tauri::command]
pub async fn backup_now(state: State<'_, AppState>) -> CmdResult<()> {
    let s = state.current()?;
    infinityfs_app::backup(s.vfs.engine(), true).await?;
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyResult {
    files: u64,
    chunks: u64,
    bytes: u64,
    failures: Vec<(String, String)>,
}

#[tauri::command]
pub async fn verify(state: State<'_, AppState>) -> CmdResult<VerifyResult> {
    let s = state.current()?;
    let _busy = s.exclusive()?;
    let activity = Arc::clone(s.vfs.engine().activity());
    activity.info("Verificação de integridade iniciada.");
    let r = s.vfs.engine().verify("/").await?;
    if r.ok() {
        activity.info(format!("Verificação concluída: {} arquivo(s), tudo íntegro.", r.files_checked));
    } else {
        activity.error(format!("Verificação: {} arquivo(s) com problema.", r.failures.len()));
    }
    Ok(VerifyResult {
        files: r.files_checked as u64,
        chunks: r.chunks_checked as u64,
        bytes: r.bytes_checked,
        failures: r.failures.into_iter().map(|(p, e)| (p, e.to_string())).collect(),
    })
}

/// Apaga do backend os blocos sem uso. Só sem envios pendentes e desmontado,
/// para não apagar blocos de um arquivo que ainda está sendo registrado.
#[tauri::command]
pub async fn gc(state: State<'_, AppState>) -> CmdResult<(u64, u64)> {
    let s = state.current()?;
    if s.is_mounted() {
        return Err(CmdError::new("error", "desmonte a unidade antes de liberar espaço"));
    }
    if s.vfs.pending_uploads() > 0 {
        return Err(CmdError::new("error", "espere os envios terminarem antes de liberar espaço"));
    }
    let _busy = s.exclusive()?;
    let (n, bytes) = s.vfs.engine().gc().await?;
    s.vfs.engine().activity().info(format!("{n} bloco(s) sem uso removido(s), {} liberados.", infinityfs_app::human(bytes)));
    let _ = infinityfs_app::backup(s.vfs.engine(), false).await;
    Ok((n, bytes))
}

#[tauri::command]
pub async fn clear_cache(state: State<'_, AppState>) -> CmdResult<()> {
    let s = state.current()?;
    if let Some(c) = s.vfs.engine().disk_cache() {
        c.clear()?;
        s.vfs.engine().activity().info("Cache em disco esvaziado.");
    }
    Ok(())
}
