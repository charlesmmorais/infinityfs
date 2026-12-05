//! Sincronização entre uma pasta local e uma pasta do repositório.
//!
//! * [`SyncMode::TwoWay`]: mudanças dos dois lados (inclusive exclusões) são
//!   levadas para o outro. Se o mesmo arquivo mudou dos dois lados desde a
//!   última sincronização, nada é perdido: a cópia local é renomeada para
//!   "nome (conflito AAAA-MM-DD HHMM).ext" e as duas versões ficam nos dois
//!   lados.
//! * [`SyncMode::Push`]: a pasta local manda (envia o que mudou; com
//!   `delete`, apaga no repositório o que não existe mais localmente).
//! * [`SyncMode::Pull`]: o repositório manda (baixa o que mudou; com
//!   `delete`, apaga localmente o que não existe no repositório).
//!
//! O estado da última sincronização (hash de cada arquivo) fica em
//! `<repositório>/sync/`, por par de pastas. Ele serve para saber o que mudou
//! de cada lado e para não recalcular o hash de arquivos locais que não
//! mudaram (mesmo tamanho e data).
//!
//! Nada se perde no repositório: arquivos substituídos ou apagados pela
//! sincronização viram versões anteriores (enquanto a retenção permitir).
//! Localmente, um arquivo só é apagado se o conteúdo dele estava igual ao
//! do repositório na última sincronização (ou com `delete` no modo `Pull`).

use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::{anyhow, bail, Context, Result};
use infinityfs_core::{normalize_path, Engine, Node};
use sha2::{Digest, Sha256};

/// Pasta, dentro do repositório, com o estado das sincronizações.
pub const SYNC_DIR: &str = "sync";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncMode {
    TwoWay,
    Push,
    Pull,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncOptions {
    pub mode: SyncMode,
    /// Em `Push`/`Pull`: apaga no destino o que não existe na origem.
    /// (No modo `TwoWay` exclusões sempre são sincronizadas.)
    pub delete: bool,
    /// Só calcula o que seria feito.
    pub dry_run: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncAction {
    Upload { rel: String, size: u64 },
    Download { rel: String, size: u64 },
    DeleteRemote { rel: String },
    DeleteLocal { rel: String },
    /// Mudou dos dois lados: a cópia local foi guardada como `kept_as`.
    Conflict { rel: String, kept_as: String },
}

impl SyncAction {
    pub fn rel(&self) -> &str {
        match self {
            SyncAction::Upload { rel, .. }
            | SyncAction::Download { rel, .. }
            | SyncAction::DeleteRemote { rel }
            | SyncAction::DeleteLocal { rel }
            | SyncAction::Conflict { rel, .. } => rel,
        }
    }

    /// Descrição curta, para registro e progresso.
    pub fn describe(&self) -> String {
        match self {
            SyncAction::Upload { rel, .. } => format!("enviar {rel}"),
            SyncAction::Download { rel, .. } => format!("baixar {rel}"),
            SyncAction::DeleteRemote { rel } => format!("apagar no repositório {rel}"),
            SyncAction::DeleteLocal { rel } => format!("apagar localmente {rel}"),
            SyncAction::Conflict { rel, kept_as } => format!("conflito em {rel} (cópia local guardada como {kept_as})"),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SyncReport {
    /// O que foi feito (ou seria, em `dry_run`), na ordem.
    pub actions: Vec<SyncAction>,
    /// (caminho relativo, erro) — os demais arquivos seguem normalmente.
    pub failures: Vec<(String, String)>,
    /// Arquivos que já estavam iguais dos dois lados.
    pub unchanged: u64,
    pub uploaded_bytes: u64,
    pub downloaded_bytes: u64,
}

#[derive(Debug, Clone)]
struct LocalFile {
    rel: String,
    path: PathBuf,
    size: u64,
    mtime: i64,
}

#[derive(Debug, Clone)]
struct RemoteFile {
    rel: String,
    vpath: String,
    size: u64,
    sha256: String,
}

/// Estado de um arquivo na última sincronização (igual dos dois lados).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Base {
    size: u64,
    /// Data de modificação local, em nanossegundos.
    mtime: i64,
    sha256: String,
}

/// Chave de comparação: caminhos do repositório não diferenciam maiúsculas
/// (como no Windows e no SQLite NOCASE: só ASCII).
fn key(rel: &str) -> String {
    rel.to_ascii_lowercase()
}

/// Sincroniza `local` com a pasta `vdir` do repositório. Quem chama deve
/// segurar o [`RepoLock`](infinityfs_core::RepoLock) (ou ser o dono da
/// sessão). `on_action` é chamada antes de cada ação.
pub async fn sync(
    engine: &Engine,
    repo: &Path,
    local: &Path,
    vdir: &str,
    opts: SyncOptions,
    on_action: impl Fn(&SyncAction),
) -> Result<SyncReport> {
    let vdir = normalize_path(vdir)?;
    if opts.mode == SyncMode::Pull && !opts.dry_run {
        std::fs::create_dir_all(local).with_context(|| format!("não foi possível criar {}", local.display()))?;
    }
    if !local.is_dir() {
        bail!("a pasta local {} não existe", local.display());
    }
    let local = std::path::absolute(local)?;
    let state_file = state_path(repo, &local, &vdir);
    let mut base = load_state(&state_file);
    let mut report = SyncReport::default();

    // ---- os dois lados -------------------------------------------------------
    let (locals, local_dirs) = {
        let root = local.clone();
        let mut failures = Vec::new();
        let r = tokio::task::spawn_blocking(move || scan_local(&root, &mut failures).map(|(f, d)| (f, d, failures)))
            .await
            .map_err(|e| anyhow!("{e}"))??;
        report.failures.extend(r.2);
        (r.0, r.1)
    };
    let (remotes, remote_dirs) = scan_remote(engine, &vdir)?;

    let mut keys: Vec<&String> = locals.keys().chain(remotes.keys()).chain(base.keys()).collect();
    keys.sort();
    keys.dedup();
    let keys: Vec<String> = keys.into_iter().cloned().collect();

    // ---- pastas (inclusive vazias) -------------------------------------------
    if !opts.dry_run {
        if opts.mode != SyncMode::Pull {
            for (k, rel) in &local_dirs {
                if !remote_dirs.contains_key(k) {
                    engine.meta().mkdir(&join_vpath(&vdir, rel))?;
                }
            }
        }
        if opts.mode != SyncMode::Push {
            for (k, rel) in &remote_dirs {
                if !local_dirs.contains_key(k) {
                    std::fs::create_dir_all(local_path(&local, rel)?)?;
                }
            }
        }
    }

    // ---- arquivos -------------------------------------------------------------
    let mut new_base: BTreeMap<String, (String, Base)> = BTreeMap::new();
    for k in keys {
        let l = locals.get(&k);
        let r = remotes.get(&k);
        let b = base.remove(&k).map(|(_, b)| b);
        let rel = l.map(|l| l.rel.clone()).or_else(|| r.map(|r| r.rel.clone())).unwrap_or_else(|| k.clone());
        let result = sync_one(engine, &local, &vdir, &opts, l, r, b.as_ref(), &mut report, &on_action).await;
        match result {
            Ok(Some(entries)) => new_base.extend(entries.into_iter().map(|(rel, b)| (key(&rel), (rel, b)))),
            Ok(None) => {}
            Err(e) => {
                report.failures.push((rel.clone(), format!("{e:#}")));
                // Mantém o estado anterior: a próxima execução decide de novo.
                if let Some(b) = b {
                    new_base.insert(k, (rel, b));
                }
            }
        }
    }

    if !opts.dry_run {
        save_state(&state_file, &local, &vdir, &new_base)?;
    }
    Ok(report)
}

/// Decide e executa a sincronização de um arquivo. Devolve as entradas do
/// novo estado (arquivos que ficaram iguais dos dois lados).
#[allow(clippy::too_many_arguments)]
async fn sync_one(
    engine: &Engine,
    root: &Path,
    vdir: &str,
    opts: &SyncOptions,
    l: Option<&LocalFile>,
    r: Option<&RemoteFile>,
    b: Option<&Base>,
    report: &mut SyncReport,
    on_action: &impl Fn(&SyncAction),
) -> Result<Option<Vec<(String, Base)>>> {
    use SyncMode::*;

    // Hash local, reaproveitando o da última sincronização se tamanho e data não mudaram.
    let local_sha = |l: &LocalFile| {
        let cached = b.filter(|b| b.size == l.size && b.mtime == l.mtime).map(|b| b.sha256.clone());
        let path = l.path.clone();
        async move {
            match cached {
                Some(s) => Ok(s),
                None => hash_file(path).await,
            }
        }
    };

    enum Do {
        Nothing,
        Upload,
        Download,
        DeleteRemote,
        DeleteLocal,
        Conflict,
    }

    let decision = match (l, r) {
        (Some(l), Some(r)) => {
            let ls = if l.size != r.size && opts.mode != TwoWay { None } else { Some(local_sha(l).await?) };
            if ls.as_deref() == Some(r.sha256.as_str()) {
                Do::Nothing
            } else {
                match opts.mode {
                    Push => Do::Upload,
                    Pull => Do::Download,
                    TwoWay => {
                        let base = b.map(|b| b.sha256.as_str());
                        if base == Some(r.sha256.as_str()) {
                            Do::Upload // só o lado local mudou
                        } else if base.is_some() && base == ls.as_deref() {
                            Do::Download // só o repositório mudou
                        } else {
                            Do::Conflict
                        }
                    }
                }
            }
        }
        (Some(l), None) => match opts.mode {
            Push => Do::Upload,
            Pull => {
                if opts.delete {
                    Do::DeleteLocal
                } else {
                    Do::Nothing
                }
            }
            TwoWay => match b {
                None => Do::Upload,
                // Apagado no repositório. Só apaga aqui se não mudou desde então.
                Some(b) if local_sha(l).await? == b.sha256 => Do::DeleteLocal,
                Some(_) => Do::Upload,
            },
        },
        (None, Some(r)) => match opts.mode {
            Pull => Do::Download,
            Push => {
                if opts.delete {
                    Do::DeleteRemote
                } else {
                    Do::Nothing
                }
            }
            TwoWay => match b {
                None => Do::Download,
                // Apagado localmente; se o repositório mudou depois, a mudança vence.
                Some(b) if b.sha256 == r.sha256 => Do::DeleteRemote,
                Some(_) => Do::Download,
            },
        },
        (None, None) => return Ok(None),
    };

    let rel = l.map(|l| l.rel.as_str()).or(r.map(|r| r.rel.as_str())).unwrap_or_default().to_owned();
    match decision {
        Do::Nothing => {
            let Some(l) = l else { return Ok(None) };
            let Some(r) = r else {
                // Em Push/Pull sem `delete`, um lado só: não há estado comum.
                return Ok(None);
            };
            report.unchanged += 1;
            Ok(Some(vec![(rel, Base { size: l.size, mtime: l.mtime, sha256: r.sha256.clone() })]))
        }
        Do::Upload => {
            let l = l.expect("upload sem arquivo local");
            let action = SyncAction::Upload { rel: rel.clone(), size: l.size };
            on_action(&action);
            report.actions.push(action);
            if opts.dry_run {
                return Ok(None);
            }
            let vpath = join_vpath(vdir, &rel);
            let (entry, st) = engine.put_file(&l.path, &vpath).await.with_context(|| format!("enviando {}", l.path.display()))?;
            report.uploaded_bytes += st.uploaded_bytes;
            // Se o arquivo mudou durante o envio, a data não confere e o hash é refeito na próxima vez.
            Ok(Some(vec![(rel, Base { size: entry.size, mtime: l.mtime, sha256: entry.sha256 })]))
        }
        Do::Download => {
            let r = r.expect("download sem arquivo remoto");
            let action = SyncAction::Download { rel: rel.clone(), size: r.size };
            on_action(&action);
            report.actions.push(action);
            if opts.dry_run {
                return Ok(None);
            }
            let dest = local_path(root, &r.rel)?;
            Ok(Some(vec![(r.rel.clone(), download(engine, r, &dest, report).await?)]))
        }
        Do::DeleteRemote => {
            let r = r.expect("exclusão sem arquivo remoto");
            let action = SyncAction::DeleteRemote { rel };
            on_action(&action);
            report.actions.push(action);
            if !opts.dry_run {
                engine.delete(&r.vpath)?;
            }
            Ok(None)
        }
        Do::DeleteLocal => {
            let l = l.expect("exclusão sem arquivo local");
            let action = SyncAction::DeleteLocal { rel };
            on_action(&action);
            report.actions.push(action);
            if !opts.dry_run {
                std::fs::remove_file(&l.path).with_context(|| format!("apagando {}", l.path.display()))?;
            }
            Ok(None)
        }
        Do::Conflict => {
            let (l, r) = (l.expect("conflito sem arquivo local"), r.expect("conflito sem arquivo remoto"));
            let kept_as = conflict_name(&rel, infinityfs_core::metadata::now());
            let action = SyncAction::Conflict { rel: rel.clone(), kept_as: kept_as.clone() };
            on_action(&action);
            report.actions.push(action);
            if opts.dry_run {
                return Ok(None);
            }
            // 1. A cópia local muda de nome (e vai para o repositório com esse nome).
            let kept_path = local_path(root, &kept_as)?;
            std::fs::rename(&l.path, &kept_path).with_context(|| format!("renomeando {}", l.path.display()))?;
            let kept_meta = std::fs::metadata(&kept_path)?;
            let (entry, st) = engine.put_file(&kept_path, &join_vpath(vdir, &kept_as)).await?;
            report.uploaded_bytes += st.uploaded_bytes;
            // 2. A versão do repositório ocupa o nome original.
            let dest = local_path(root, &r.rel)?;
            let b = download(engine, r, &dest, report).await?;
            Ok(Some(vec![
                (r.rel.clone(), b),
                (kept_as, Base { size: entry.size, mtime: mtime_of(&kept_meta), sha256: entry.sha256 }),
            ]))
        }
    }
}

async fn download(engine: &Engine, r: &RemoteFile, dest: &Path, report: &mut SyncReport) -> Result<Base> {
    if dest.is_dir() {
        bail!("{} é uma pasta localmente", dest.display());
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    engine.get_file(&r.vpath, dest).await.with_context(|| format!("baixando {}", r.vpath))?;
    report.downloaded_bytes += r.size;
    let m = std::fs::metadata(dest)?;
    Ok(Base { size: m.len(), mtime: mtime_of(&m), sha256: r.sha256.clone() })
}

// ---- varredura ---------------------------------------------------------------

type Files<T> = HashMap<String, T>;

fn scan_local(root: &Path, failures: &mut Vec<(String, String)>) -> Result<(Files<LocalFile>, Files<String>)> {
    let mut files = HashMap::new();
    let mut dirs = HashMap::new();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, rel_dir)) = stack.pop() {
        let entries = std::fs::read_dir(&dir).with_context(|| format!("não foi possível ler {}", dir.display()))?;
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let rel = if rel_dir.is_empty() { name.clone() } else { format!("{rel_dir}/{name}") };
            let ft = entry.file_type()?;
            if ft.is_symlink() {
                continue; // links simbólicos são ignorados de propósito
            }
            if name.ends_with(".ifs-partial") {
                continue; // download interrompido
            }
            if let Err(e) = normalize_path(&rel) {
                failures.push((rel, e.to_string()));
                continue;
            }
            if name.contains(['\t', '\n', '\r']) {
                failures.push((rel, "nome com tabulação ou quebra de linha não é sincronizado".into()));
                continue;
            }
            let k = key(&rel);
            if ft.is_dir() {
                dirs.insert(k, rel.clone());
                stack.push((entry.path(), rel));
            } else if ft.is_file() {
                if files.contains_key(&k) {
                    failures.push((rel, "outro arquivo com o mesmo nome (só muda maiúsculas/minúsculas)".into()));
                    continue;
                }
                let m = entry.metadata()?;
                files.insert(k, LocalFile { rel, path: entry.path(), size: m.len(), mtime: mtime_of(&m) });
            }
        }
    }
    Ok((files, dirs))
}

fn scan_remote(engine: &Engine, vdir: &str) -> Result<(Files<RemoteFile>, Files<String>)> {
    let meta = engine.meta();
    let mut files = HashMap::new();
    let mut dirs = HashMap::new();
    match meta.lookup(vdir)? {
        None => return Ok((files, dirs)),
        Some(Node::File(_)) => bail!("{vdir} é um arquivo no repositório, não uma pasta"),
        Some(Node::Dir(_)) => {}
    }
    let mut stack = vec![vdir.to_owned()];
    while let Some(dir) = stack.pop() {
        for node in meta.list_dir(&dir)? {
            let rel = relative(vdir, node.path());
            match node {
                Node::Dir(d) => {
                    dirs.insert(key(&rel), rel);
                    stack.push(d.path);
                }
                Node::File(f) => {
                    files.insert(key(&rel), RemoteFile { rel, vpath: f.path, size: f.size, sha256: f.sha256 });
                }
            }
        }
    }
    Ok((files, dirs))
}

fn relative(vdir: &str, path: &str) -> String {
    let prefix = if vdir == "/" { "/".to_owned() } else { format!("{vdir}/") };
    path.get(prefix.len()..).unwrap_or(path).to_owned()
}

fn join_vpath(vdir: &str, rel: &str) -> String {
    format!("{}/{}", vdir.trim_end_matches('/'), rel)
}

/// Caminho local de um caminho relativo vindo do repositório, recusando
/// qualquer coisa que escape da pasta.
fn local_path(root: &Path, rel: &str) -> Result<PathBuf> {
    let mut p = root.to_path_buf();
    for part in rel.split('/') {
        match part {
            "" | "." => {}
            ".." => bail!("caminho inválido: {rel}"),
            part if part.contains(':') || part.contains('\\') => bail!("caminho inválido: {rel}"),
            part => p.push(part),
        }
    }
    Ok(p)
}

fn mtime_of(m: &std::fs::Metadata) -> i64 {
    m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos() as i64).unwrap_or(0)
}

async fn hash_file(path: PathBuf) -> Result<String> {
    tokio::task::spawn_blocking(move || -> Result<String> {
        let mut f = std::fs::File::open(&path).with_context(|| format!("lendo {}", path.display()))?;
        let mut h = Sha256::new();
        let mut buf = vec![0u8; 1024 * 1024];
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
        }
        Ok(hex::encode(h.finalize()))
    })
    .await
    .map_err(|e| anyhow!("{e}"))?
}

/// "pasta/nome (conflito 2026-12-05 1432).ext"
fn conflict_name(rel: &str, now: i64) -> String {
    let (dir, file) = match rel.rfind('/') {
        Some(i) => (&rel[..=i], &rel[i + 1..]),
        None => ("", rel),
    };
    let (stem, ext) = match file.rfind('.') {
        Some(i) if i > 0 => (&file[..i], &file[i..]),
        _ => (file, ""),
    };
    let ts = crate::fmt_time(now).replace(':', "");
    format!("{dir}{stem} (conflito {ts}){ext}")
}

// ---- estado ------------------------------------------------------------------

fn state_path(repo: &Path, local: &Path, vdir: &str) -> PathBuf {
    let id = format!("{}\n{}", local.to_string_lossy().to_lowercase(), vdir.to_ascii_lowercase());
    let h = hex::encode(Sha256::digest(id.as_bytes()));
    repo.join(SYNC_DIR).join(format!("{}.tsv", &h[..16]))
}

fn load_state(path: &Path) -> HashMap<String, (String, Base)> {
    let Ok(text) = std::fs::read_to_string(path) else { return HashMap::new() };
    let mut out = HashMap::new();
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != 4 {
            continue;
        }
        let (Ok(size), Ok(mtime)) = (f[1].parse(), f[2].parse()) else { continue };
        out.insert(key(f[0]), (f[0].to_owned(), Base { size, mtime, sha256: f[3].to_owned() }));
    }
    out
}

fn save_state(path: &Path, local: &Path, vdir: &str, state: &BTreeMap<String, (String, Base)>) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut text = format!("# InfinityFS: sincronização de {} com {vdir}\n", local.display());
    for (rel, b) in state.values() {
        text.push_str(&format!("{rel}\t{}\t{}\t{}\n", b.size, b.mtime, b.sha256));
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(conflict_name("a/b/rel.txt", 1_796_342_400 + 3600 * 14 + 60 * 32), "a/b/rel (conflito 2026-12-04 1432).txt");
        assert_eq!(conflict_name("LEIAME", 0), "LEIAME (conflito 1970-01-01 0000)");
        assert_eq!(conflict_name(".bashrc", 0), ".bashrc (conflito 1970-01-01 0000)");
        assert_eq!(relative("/", "/a/b"), "a/b");
        assert_eq!(relative("/docs", "/docs/a/b"), "a/b");
        assert_eq!(join_vpath("/", "a/b"), "/a/b");
        assert!(local_path(Path::new("x"), "a/../../b").is_err());
    }
}
