//! Comandos chamados pelo frontend (`invoke`).

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use anyhow::anyhow;
use infinityfs_app::sync::{SyncAction, SyncMode, SyncOptions};
use infinityfs_app::{BackendConfig, CacheSettings, RepoSummary, S3Settings, WebDavSettings};
use infinityfs_core::{EngineOptions, LogLevel, RepoLock, TransferKind, VersionEntry, VersionPolicy};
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
    /// `local`, `telegram`, `s3` ou `webdav`.
    backend: String,
    client_id: Option<String>,
    folder: Option<String>,
    blocks_path: Option<String>,
    api_id: Option<i32>,
    target: Option<String>,
    s3: Option<S3Spec>,
    webdav: Option<WebDavSpec>,
    /// `None` = sem criptografia.
    passphrase: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct S3Spec {
    endpoint: Option<String>,
    region: Option<String>,
    bucket: String,
    prefix: Option<String>,
    path_style: bool,
    access_key: String,
    secret_key: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebDavSpec {
    url: String,
    username: String,
    password: String,
}

/// Configuração S3/WebDAV vinda do formulário (`None` para os outros backends).
fn remote_config(backend: &str, s3: Option<S3Spec>, webdav: Option<WebDavSpec>) -> CmdResult<Option<BackendConfig>> {
    let missing = |what: &str| CmdError::new("error", format!("informe {what}"));
    Ok(match backend {
        "s3" => {
            let s = s3.ok_or_else(|| missing("os dados do bucket"))?;
            let endpoint = s.endpoint.map(|e| e.trim().to_owned()).filter(|e| !e.is_empty());
            if s.bucket.trim().is_empty() {
                return Err(missing("o nome do bucket"));
            }
            if s.access_key.trim().is_empty() || s.secret_key.is_empty() {
                return Err(missing("a chave de acesso e a chave secreta"));
            }
            Some(BackendConfig::S3(S3Settings {
                path_style: s.path_style && endpoint.is_some(),
                endpoint,
                region: s.region.unwrap_or_default().trim().to_owned(),
                bucket: s.bucket.trim().to_owned(),
                prefix: s.prefix.unwrap_or_default().trim().to_owned(),
                access_key: s.access_key.trim().to_owned(),
                secret_key: s.secret_key,
            }))
        }
        "webdav" => {
            let w = webdav.ok_or_else(|| missing("a URL do WebDAV"))?;
            if w.url.trim().is_empty() {
                return Err(missing("a URL do WebDAV"));
            }
            Some(BackendConfig::WebDav(WebDavSettings { url: w.url.trim().to_owned(), username: w.username.trim().to_owned(), password: w.password }))
        }
        _ => None,
    })
}

async fn microsoft(client: &str, folder: &str, expected: Option<&str>, channel: tauri::ipc::Channel<String>) -> CmdResult<String> {
    #[cfg(feature = "http")]
    {
        Ok(infinityfs_backends::onedrive::authorize(client, folder, expected, |code| {
            channel.send(code.to_owned()).map_err(|_| infinityfs_core::Error::Backend("janela de login fechada".into()))
        }).await?)
    }
    #[cfg(not(feature = "http"))]
    {
        let _ = (client, folder, expected, channel);
        Err(CmdError::new("error", "esta compilação não inclui OneDrive"))
    }
}

#[tauri::command]
pub async fn onedrive_login(path: String, channel: tauri::ipc::Channel<String>) -> CmdResult<()> {
    let repo = PathBuf::from(path);
    let _lock = RepoLock::acquire(&repo)?;
    let cfg = infinityfs_app::read_backend_config(&infinityfs_app::open_meta(&repo)?)?;
    let BackendConfig::OneDrive { client, folder, id } = cfg else {
        return Err(CmdError::new("error", "o repositório não usa OneDrive"));
    };
    microsoft(&client, &folder, Some(&id), channel).await?;
    Ok(())
}

#[tauri::command]
pub async fn create_repo(req: NewRepo, channel: tauri::ipc::Channel<String>) -> CmdResult<RepoInfo> {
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
        "onedrive" => {
            if path.join(infinityfs_app::DB_FILE).exists() {
                return Err(CmdError::new("error", "já existe um índice local com esse nome"));
            }
            if req.passphrase.as_ref().is_some_and(|s| s.chars().count() < 12) {
                return Err(CmdError::new("error", "use uma senha com pelo menos 12 caracteres"));
            }
            let client = infinityfs_app::onedrive_client_id(req.client_id.as_deref());
            let folder = req.folder.unwrap_or_default();
            let id = microsoft(&client, &folder, None, channel).await?;
            BackendConfig::OneDrive { client, folder, id }
        }
        "local" => {
            let blocks = req.blocks_path.filter(|p| !p.trim().is_empty());
            BackendConfig::Local { path: blocks.ok_or_else(|| CmdError::new("error", "escolha a pasta dos blocos"))?.into() }
        }
        "telegram" => BackendConfig::Telegram {
            api_id: req.api_id.ok_or_else(|| CmdError::new("error", "informe o api_id do Telegram"))?,
            target: req.target.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| "me".into()),
        },
        other => match remote_config(other, req.s3, req.webdav)? {
            Some(cfg) => cfg,
            None => return Err(CmdError::new("error", format!("backend desconhecido: {other}"))),
        },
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
pub async fn open_repo(state: State<'_, AppState>, path: String, passphrase: Option<String>, cache: Option<CacheArgs>) -> CmdResult<usize> {
    open_inner(&state, path, passphrase, cache).await
}

/// Abre o repositório (comando da interface e início automático).
pub async fn open_inner(state: &AppState, path: String, passphrase: Option<String>, cache: Option<CacheArgs>) -> CmdResult<usize> {
    let _opening = state.opening.lock().await;
    if state.exiting.load(Ordering::Acquire) {
        return Err(CmdError::new("busy", "aplicativo em encerramento"));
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
    let id = state.install(Session::new(repo.clone(), vfs, cache, lock))?;
    activity.info(format!("Repositório {} aberto.", repo_name(&repo)));
    if resumed > 0 {
        activity.info(format!("Retomando {resumed} envio(s) pendente(s) da última sessão."));
    }
    Ok(id)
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    id: usize,
    path: String,
    name: String,
    backend: String,
    mount_point: Option<String>,
    pending: usize,
    closing: bool,
}

#[tauri::command]
pub fn sessions(state: State<'_, AppState>) -> Vec<SessionInfo> {
    state.all().into_iter().map(|(id,s)| SessionInfo {
        id, path: s.repo.display().to_string(), name: repo_name(&s.repo),
        backend: s.vfs.engine().backend_name().to_owned(), mount_point: s.mount_point(),
        pending: s.vfs.pending_uploads(), closing: s.closing.load(Ordering::Acquire),
    }).collect()
}

#[tauri::command]
pub async fn close_repo(state: State<'_, AppState>, session_id: usize, force: bool) -> CmdResult<()> {
    close_inner(&state, session_id, force).await
}

async fn close_inner(state: &AppState, id: usize, force: bool) -> CmdResult<()> {
    let Some(s) = state.begin_close(id, force) else { return Ok(()) };
    let _closing = s.close_lock.lock().await;
    if state.peek(id).is_none() { return Ok(()) }
    // Não abandone cópias locais que ainda não entraram na fila persistente.
    while s.operations.load(Ordering::Acquire) != 0 {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    {
        let _gate = state.mounting.lock().unwrap();
        unmount_session(&s)?;
    }
    while s.vfs.pending_uploads() > 0 && !s.skip_queue.load(Ordering::Acquire) {
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    if s.vfs.pending_uploads() == 0 {
        let _ = infinityfs_app::backup(s.vfs.engine(), false).await;
    } else {
        s.vfs.engine().activity().warn(format!("{} envio(s) serão retomados na próxima abertura.", s.vfs.pending_uploads()));
    }
    state.remove(id);
    Ok(())
}

#[tauri::command]
pub async fn close_all(app: AppHandle, state: State<'_, AppState>, force: bool) -> CmdResult<()> {
    let ids = {
        let _opening = state.opening.lock().await;
        state.exiting.store(true, Ordering::Release);
        state.all().into_iter().map(|(id,_)| id).collect::<Vec<_>>()
    };
    let mut jobs = tokio::task::JoinSet::new();
    for id in ids {
        let handle = app.clone();
        jobs.spawn(async move {
            use tauri::Manager;
            close_inner(&handle.state::<AppState>(), id, force).await
        });
    }
    while let Some(result) = jobs.join_next().await {
        result.map_err(|e| CmdError::new("error", e.to_string()))??;
    }
    app.exit(0);
    Ok(())
}

// ---- login do Telegram -------------------------------------------------------------

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LoginEvent {
    /// `qr`, `code`, `password`, `done` ou `error`.
    stage: &'static str,
    /// QR Code (SVG), dica da senha, nome da conta ou mensagem de erro.
    detail: Option<String>,
    /// Quando o QR Code expira (segundos Unix).
    expires: Option<i64>,
}

/// Inicia o login (por QR Code se `phone` vier vazio); o progresso chega pelo
/// evento `telegram-login` e as respostas (código, senha) vão por
/// [`telegram_login_answer`]. [`telegram_login_cancel`] interrompe o QR Code.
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
            let emit = |stage, detail, expires| {
                let _ = app.emit("telegram-login", LoginEvent { stage, detail, expires });
            };
            let ask = |stage, detail| -> String {
                emit(stage, detail, None);
                tokio::task::block_in_place(|| rx.lock().unwrap().recv().unwrap_or_default())
            };
            // O login foi cancelado (ou outro começou) quando o remetente some.
            let cancelled = || matches!(rx.lock().unwrap().try_recv(), Err(std::sync::mpsc::TryRecvError::Disconnected));
            let r: anyhow::Result<String> = async {
                let tg = infinityfs_app::telegram_for(Path::new(&repo), api_id).await?;
                if tg.is_authorized().await? {
                    return Ok("(sessão já ativa)".into());
                }
                let ask_password = |hint: Option<&str>| ask("password", hint.map(str::to_owned));
                if phone.trim().is_empty() {
                    let show = |url: &str, expires: i64| match infinityfs_app::qr_svg(url) {
                        Ok(svg) => emit("qr", Some(svg), Some(expires)),
                        Err(e) => emit("error", Some(format!("não foi possível gerar o QR Code: {e}")), None),
                    };
                    Ok(tg.login_qr(&api_hash, show, ask_password, cancelled).await?)
                } else {
                    Ok(tg.login(&phone, &api_hash, || ask("code", None), ask_password).await?)
                }
            }
            .await;
            if cancelled() {
                return;
            }
            match r {
                Ok(who) => emit("done", Some(who), None),
                Err(e) => emit("error", Some(format!("{e:#}")), None),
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
    /// `local`, `telegram`, `s3` ou `webdav`.
    backend: String,
    path: Option<String>,
    api_id: Option<i32>,
    target: Option<String>,
    s3: Option<S3Spec>,
    webdav: Option<WebDavSpec>,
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
    if state.all().iter().any(|(_, s)| s.repo == repo) {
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
        other => match remote_config(other, req.s3, req.webdav)? {
            Some(cfg) => cfg,
            None => return Err(CmdError::new("error", format!("backend desconhecido: {other}"))),
        },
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
    /// Pasta, destino do Telegram, bucket ou URL.
    location: String,
    encrypted: bool,
    mount_point: Option<String>,
    closing: bool,
    files: u64,
    versions: u64,
    version_bytes: u64,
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
pub async fn status(state: State<'_, AppState>, session_id: usize, log_after: u64) -> CmdResult<Status> {
    let Some(s) = state.peek(session_id) else { return Ok(Status::default()) };
    let engine = s.vfs.engine();
    let snap = engine.activity().snapshot(log_after);
    let (st, last_backup, location) = {
        let meta = engine.meta();
        let st = meta.stats()?;
        let last = meta.get_meta_str("backup.last_created")?.and_then(|v| v.parse().ok());
        let location = infinityfs_app::read_backend_config(&meta).map(|c| c.location()).unwrap_or_default();
        (st, last, location)
    };
    let (disk_cache_bytes, disk_cache_blocks) =
        engine.disk_cache().map(|c| (c.used(), c.len() as u64)).unwrap_or_default();
    let c = snap.counters;
    Ok(Status {
        repo: Some(OpenRepo {
            path: s.repo.display().to_string(),
            name: repo_name(&s.repo),
            backend: engine.backend_name().to_owned(),
            location,
            encrypted: engine.encrypted(),
            mount_point: s.mount_point(),
            closing: s.closing.load(Ordering::Acquire),
            files: st.files,
            versions: st.versions,
            version_bytes: st.version_bytes,
            logical_bytes: st.logical_bytes,
            stored_bytes: st.stored_bytes,
            unique_chunks: st.chunks,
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
pub async fn list_dir(state: State<'_, AppState>, session_id: usize, path: String) -> CmdResult<Vec<Entry>> {
    let s = state.current(session_id)?;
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
    state: &State<'_, AppState>, session_id: usize,
    f: impl FnOnce(&Session) -> anyhow::Result<T> + Send + 'static,
) -> CmdResult<T> {
    let s = state.current(session_id)?;
    tokio::task::spawn_blocking(move || f(&s))
        .await
        .map_err(|e| CmdError::new("error", e.to_string()))?
        .map_err(Into::into)
}

#[tauri::command]
pub async fn mkdir(state: State<'_, AppState>, session_id: usize, path: String) -> CmdResult<()> {
    blocking(&state, session_id, move |s| files::ensure_dir(&s.vfs, &path)).await
}

#[tauri::command]
pub async fn rename(state: State<'_, AppState>, session_id: usize, src: String, dst: String) -> CmdResult<()> {
    blocking(&state, session_id, move |s| files::rename(&s.vfs, &src, &dst)).await
}

#[tauri::command]
pub async fn delete(state: State<'_, AppState>, session_id: usize, paths: Vec<String>) -> CmdResult<()> {
    blocking(&state, session_id, move |s| {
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
pub async fn upload(state: State<'_, AppState>, session_id: usize, sources: Vec<String>, dest: String) -> CmdResult<()> {
    let s = state.current(session_id)?;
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
pub async fn download(state: State<'_, AppState>, session_id: usize, paths: Vec<String>, dest: String) -> CmdResult<()> {
    let s = state.current(session_id)?;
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
            supported: mount::SUPPORTED,
            free: mount::free_drive_letters(),
            default: mount::default_mount_point(),
        }
    }
    #[cfg(not(feature = "mount"))]
    MountPoints { supported: false, free: Vec::new(), default: String::new() }
}

#[tauri::command]
pub async fn mount(state: State<'_, AppState>, session_id: usize, mount_point: String) -> CmdResult<String> {
    mount_inner(&state, session_id, mount_point)
}

/// Monta o repositório aberto (comando da interface e início automático).
pub fn mount_inner(state: &AppState, session_id: usize, mount_point: String) -> CmdResult<String> {
    #[cfg(feature = "mount")]
    {
        let s = state.current(session_id)?;
        let _gate = state.mounting.lock().unwrap();
        if s.is_mounted() {
            return Err(CmdError::new("error", "o repositório já está montado"));
        }
        if state.all().iter().any(|(_,other)| other.mount_point().is_some_and(|p| p.eq_ignore_ascii_case(&mount_point))) {
            return Err(CmdError::new("busy", "ponto de montagem em uso"));
        }
        let mut target = infinityfs_app::mount::MountTarget::new(mount_point);
        target.label = match s.vfs.engine().backend_name() {
            "telegram" => "InfinityFS Telegram".into(),
            "onedrive" => "InfinityFS OneDrive".into(),
            _ => "InfinityFS".into(),
        };
        let vfs = Arc::clone(&s.vfs);
        let mounted = tokio::task::block_in_place(|| infinityfs_app::mount::mount(vfs, &target))?;
        let point = mounted.mount_point().to_owned();
        *s.mounted.lock().unwrap() = Some(mounted);
        s.vfs.engine().activity().info(format!("Montado em {point}."));
        Ok(point)
    }
    #[cfg(not(feature = "mount"))]
    {
        let _ = (state, session_id, mount_point);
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
pub async fn unmount(state: State<'_, AppState>, session_id: usize) -> CmdResult<()> {
    let s = state.current(session_id)?;
    let _gate = state.mounting.lock().unwrap();
    unmount_session(&s)
}

// ---- manutenção ----------------------------------------------------------------

#[tauri::command]
pub async fn backup_now(state: State<'_, AppState>, session_id: usize) -> CmdResult<()> {
    let s = state.current(session_id)?;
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
pub async fn verify(state: State<'_, AppState>, session_id: usize) -> CmdResult<VerifyResult> {
    let s = state.current(session_id)?;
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
pub async fn gc(state: State<'_, AppState>, session_id: usize) -> CmdResult<(u64, u64)> {
    let s = state.current(session_id)?;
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
pub async fn clear_cache(state: State<'_, AppState>, session_id: usize) -> CmdResult<()> {
    let s = state.current(session_id)?;
    if let Some(c) = s.vfs.engine().disk_cache() {
        c.clear()?;
        s.vfs.engine().activity().info("Cache em disco esvaziado.");
    }
    Ok(())
}

// ---- versões e lixeira -----------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionDto {
    id: i64,
    path: String,
    size: u64,
    modified: i64,
    archived: i64,
    deleted: bool,
}

impl From<VersionEntry> for VersionDto {
    fn from(v: VersionEntry) -> Self {
        Self { id: v.id, path: v.path, size: v.size, modified: v.modified, archived: v.archived, deleted: v.deleted }
    }
}

#[tauri::command]
pub async fn file_versions(state: State<'_, AppState>, session_id: usize, path: String) -> CmdResult<Vec<VersionDto>> {
    blocking(&state, session_id, move |s| Ok(s.vfs.engine().versions(&path)?.into_iter().map(Into::into).collect())).await
}

#[tauri::command]
pub async fn deleted_files(state: State<'_, AppState>, session_id: usize, prefix: String) -> CmdResult<Vec<VersionDto>> {
    blocking(&state, session_id, move |s| Ok(s.vfs.engine().deleted_files(&prefix)?.into_iter().map(Into::into).collect())).await
}

/// Volta um arquivo a uma versão anterior (ou a grava em `dest`).
#[tauri::command]
pub async fn restore_version(state: State<'_, AppState>, session_id: usize, id: i64, dest: Option<String>) -> CmdResult<()> {
    blocking(&state, session_id, move |s| {
        let engine = s.vfs.engine();
        let v = engine.meta().get_version(id)?.ok_or_else(|| anyhow!("versão não encontrada"))?;
        let target = dest.clone().unwrap_or_else(|| v.path.clone()).to_ascii_lowercase();
        if s.vfs.upload_queue().iter().any(|(p, _)| p.to_ascii_lowercase() == target) {
            anyhow::bail!("o arquivo está sendo enviado; tente de novo quando o envio terminar");
        }
        let e = engine.restore_version(id, dest.as_deref())?;
        engine.activity().info(format!("Versão de {} restaurada em {}.", infinityfs_app::fmt_time(v.modified), e.path));
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn delete_version(state: State<'_, AppState>, session_id: usize, id: i64) -> CmdResult<()> {
    blocking(&state, session_id, move |s| {
        s.vfs.engine().delete_version(id)?;
        Ok(())
    })
    .await
}

/// Apaga de vez o histórico de arquivos apagados.
#[tauri::command]
pub async fn purge_deleted(state: State<'_, AppState>, session_id: usize, paths: Vec<String>) -> CmdResult<u64> {
    blocking(&state, session_id, move |s| {
        let mut n = 0;
        for p in &paths {
            n += s.vfs.engine().meta().delete_versions_of(p)?;
        }
        s.vfs.engine().activity().info(format!("{} arquivo(s) apagado(s) de vez da lixeira.", paths.len()));
        Ok(n)
    })
    .await
}

/// Baixa uma versão anterior para a pasta local `dest`, com o nome
/// "arquivo (versão AAAA-MM-DD HHMM).ext".
#[tauri::command]
pub async fn download_version(state: State<'_, AppState>, session_id: usize, id: i64, dest: String) -> CmdResult<String> {
    let s = state.current(session_id)?;
    let engine = Arc::clone(s.vfs.engine());
    let v = engine.meta().get_version(id)?.ok_or_else(|| CmdError::new("error", "versão não encontrada"))?;
    let name = files::name_of(&v.path);
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    let file = format!("{stem} (versão {}){ext}", infinityfs_app::fmt_time(v.modified).replace(':', ""));
    let out = Path::new(&dest).join(file);
    engine.get_version_file(id, &out).await?;
    engine.activity().info(format!("Versão de {} baixada em {}.", v.path, out.display()));
    Ok(out.display().to_string())
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PolicyDto {
    keep: u32,
    max_days: u32,
}

#[tauri::command]
pub async fn version_policy(state: State<'_, AppState>, session_id: usize) -> CmdResult<PolicyDto> {
    let p = state.current(session_id)?.vfs.engine().version_policy()?;
    Ok(PolicyDto { keep: p.keep, max_days: p.max_days })
}

/// Muda a retenção; devolve quantas versões saíram.
#[tauri::command]
pub async fn set_version_policy(state: State<'_, AppState>, session_id: usize, policy: PolicyDto) -> CmdResult<u64> {
    blocking(&state, session_id, move |s| {
        let n = s.vfs.engine().set_version_policy(VersionPolicy { keep: policy.keep, max_days: policy.max_days })?;
        s.vfs.engine().activity().info(format!(
            "Retenção de versões: {} por arquivo{}.",
            policy.keep,
            if policy.max_days > 0 { format!(", até {} dia(s)", policy.max_days) } else { String::new() }
        ));
        Ok(n)
    })
    .await
}

// ---- sincronização -----------------------------------------------------------------

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncActionDto {
    /// `upload`, `download`, `deleteRemote`, `deleteLocal` ou `conflict`.
    kind: &'static str,
    rel: String,
    size: u64,
    /// Nome da cópia local, em conflitos.
    kept_as: Option<String>,
}

impl From<&SyncAction> for SyncActionDto {
    fn from(a: &SyncAction) -> Self {
        let (kind, size, kept_as) = match a {
            SyncAction::Upload { size, .. } => ("upload", *size, None),
            SyncAction::Download { size, .. } => ("download", *size, None),
            SyncAction::DeleteRemote { .. } => ("deleteRemote", 0, None),
            SyncAction::DeleteLocal { .. } => ("deleteLocal", 0, None),
            SyncAction::Conflict { kept_as, .. } => ("conflict", 0, Some(kept_as.clone())),
        };
        Self { kind, rel: a.rel().to_owned(), size, kept_as }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncResultDto {
    actions: Vec<SyncActionDto>,
    failures: Vec<(String, String)>,
    unchanged: u64,
    uploaded_bytes: u64,
    downloaded_bytes: u64,
}

/// Sincroniza uma pasta local com a pasta `vdir` do repositório aberto. Cada
/// ação chega também pelo evento `sync-action`.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn sync_folder(
    app: AppHandle,
    state: State<'_, AppState>, session_id: usize,
    local: String,
    vdir: String,
    mode: String,
    delete: bool,
    dry_run: bool,
) -> CmdResult<SyncResultDto> {
    let s = state.current(session_id)?;
    let mode = match mode.as_str() {
        "twoWay" => SyncMode::TwoWay,
        "push" => SyncMode::Push,
        "pull" => SyncMode::Pull,
        other => return Err(CmdError::new("error", format!("modo desconhecido: {other}"))),
    };
    let _busy = s.exclusive()?;
    let engine = s.vfs.engine();
    let activity = Arc::clone(engine.activity());
    if !dry_run {
        activity.info(format!("Sincronizando {local} com {vdir}…"));
    }
    let r = infinityfs_app::sync::sync(engine, &s.repo, Path::new(&local), &vdir, SyncOptions { mode, delete, dry_run }, |a| {
        if !dry_run {
            activity.info(format!("Sincronização: {}", a.describe()));
        }
        let _ = app.emit(&format!("sync-action-{session_id}"), SyncActionDto::from(a));
    })
    .await?;
    if !dry_run {
        for (rel, e) in &r.failures {
            activity.error(format!("Sincronização: falha em {rel}: {e}"));
        }
        activity.info(format!(
            "Sincronização concluída: {} ação(ões), {} sem mudança{}.",
            r.actions.len(),
            r.unchanged,
            if r.failures.is_empty() { String::new() } else { format!(", {} falha(s)", r.failures.len()) }
        ));
        if !r.actions.is_empty() {
            let _ = infinityfs_app::backup(engine, false).await;
        }
    }
    Ok(SyncResultDto {
        actions: r.actions.iter().map(Into::into).collect(),
        failures: r.failures,
        unchanged: r.unchanged,
        uploaded_bytes: r.uploaded_bytes,
        downloaded_bytes: r.downloaded_bytes,
    })
}

#[cfg(test)]
mod multi_tests {
    use super::*;

    async fn local(tmp: &tempfile::TempDir, name: &str) -> String {
        let repo = tmp.path().join(name);
        let cfg = BackendConfig::Local { path: tmp.path().join(format!("blocks-{name}")) };
        infinityfs_app::create_repo(&repo, &cfg, None, EngineOptions::default()).await.unwrap();
        repo.to_str().unwrap().to_owned()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn sessions_are_independent_and_ids_are_not_reused() {
        let tmp = tempfile::tempdir().unwrap();
        let state = AppState::default();
        let path = local(&tmp, "a").await;
        let a = open_inner(&state, path.clone(), None, None).await.unwrap();
        let b = open_inner(&state, local(&tmp, "b").await, None, None).await.unwrap();
        assert_eq!(state.all().len(), 2);
        assert!(open_inner(&state, path.clone(), None, None).await.is_err());
        state.current(a).unwrap().vfs.engine().meta().set_meta("test.only.a", "yes").unwrap();
        assert!(state.current(b).unwrap().vfs.engine().meta().get_meta("test.only.a").unwrap().is_none());
        close_inner(&state, a, false).await.unwrap();
        assert!(state.current(b).is_ok());
        let again = open_inner(&state, path, None, None).await.unwrap();
        assert_ne!(a, again);
        assert!(state.current(a).is_err());
        close_inner(&state, again, false).await.unwrap();
        close_inner(&state, b, false).await.unwrap();
        assert!(!state.has_session());
    }

    #[cfg(all(windows, feature = "mount"))]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "Requer WinFsp e letras T e O livres"]
    async fn winfsp_dual_drive() {
        use std::io::Write;
        let tmp = tempfile::tempdir().unwrap();
        let state = AppState::default();
        let a = open_inner(&state, local(&tmp, "a").await, None, None).await.unwrap();
        let b = open_inner(&state, local(&tmp, "b").await, None, None).await.unwrap();
        let free = infinityfs_app::mount::free_drive_letters();
        assert!(free.iter().any(|p| p == "T:") && free.iter().any(|p| p == "O:"));
        mount_inner(&state, a, "T:".into()).unwrap();
        assert_eq!(mount_inner(&state, b, "t:".into()).unwrap_err().code, "busy");
        mount_inner(&state, b, "O:".into()).unwrap();
        let t = r"T:\isolation.txt";
        let o = r"O:\isolation.txt";
        for (path, data) in [(t, b"first"), (o, b"other")] {
            std::fs::OpenOptions::new().write(true).create_new(true).open(path).unwrap().write_all(data).unwrap();
        }
        assert_eq!(std::fs::read(t).unwrap(), b"first");
        assert_eq!(std::fs::read(o).unwrap(), b"other");
        close_inner(&state, a, false).await.unwrap();
        assert_eq!(std::fs::read(o).unwrap(), b"other");
        close_inner(&state, b, false).await.unwrap();
    }
}
