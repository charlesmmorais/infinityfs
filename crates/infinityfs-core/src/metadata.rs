//! Banco de metadados local (SQLite).
//!
//! * `chunks`: blocos únicos, endereçados pelo SHA-256 do conteúdo
//!   (deduplicação), com contador de referências.
//! * `files`: arquivos lógicos (caminho virtual → tamanho, hash, datas).
//! * `file_chunks`: sequência de blocos de cada arquivo.
//! * `dirs`: pastas (inclusive as vazias). Toda pasta que contém
//!   um arquivo também tem uma linha aqui.
//! * `pending_uploads`: arquivos gravados pela unidade virtual que ainda
//!   estão sendo enviados (sobrevive a quedas).
//! * `versions`/`version_chunks`: versões anteriores de arquivos
//!   substituídos ou apagados. Os blocos de uma versão continuam contando no
//!   refcount, então o `gc` não os apaga até a versão sair da retenção.
//! * `meta`: configuração do repositório (backend, sal, verificador…).
//!
//! Caminhos são comparados sem diferenciar maiúsculas de minúsculas (como no
//! Windows), mas a grafia original é preservada.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};

use crate::{Error, Result};

const SCHEMA: &str = r#"
PRAGMA foreign_keys = ON;
PRAGMA journal_mode = WAL;
PRAGMA busy_timeout = 5000;

CREATE TABLE IF NOT EXISTS meta (
    key   TEXT PRIMARY KEY,
    value BLOB NOT NULL
);

CREATE TABLE IF NOT EXISTS chunks (
    hash        TEXT PRIMARY KEY,
    remote_id   TEXT NOT NULL UNIQUE,
    backend_ref TEXT NOT NULL,
    size        INTEGER NOT NULL,
    stored_size INTEGER NOT NULL,
    refcount    INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS files (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    path     TEXT NOT NULL UNIQUE COLLATE NOCASE,
    size     INTEGER NOT NULL,
    sha256   TEXT NOT NULL,
    created  INTEGER NOT NULL,
    modified INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS file_chunks (
    file_id    INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    idx        INTEGER NOT NULL,
    chunk_hash TEXT NOT NULL REFERENCES chunks(hash),
    PRIMARY KEY (file_id, idx)
);

CREATE INDEX IF NOT EXISTS idx_file_chunks_hash ON file_chunks(chunk_hash);

CREATE TABLE IF NOT EXISTS dirs (
    path     TEXT PRIMARY KEY COLLATE NOCASE,
    created  INTEGER NOT NULL,
    modified INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS pending_uploads (
    seq      INTEGER PRIMARY KEY AUTOINCREMENT,
    snapshot TEXT NOT NULL UNIQUE,
    path     TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS versions (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    path     TEXT NOT NULL COLLATE NOCASE,
    size     INTEGER NOT NULL,
    sha256   TEXT NOT NULL,
    created  INTEGER NOT NULL,
    modified INTEGER NOT NULL,
    -- quando deixou de ser a versão atual
    archived INTEGER NOT NULL,
    -- 1 se o arquivo foi apagado (e não substituído por um conteúdo novo)
    deleted  INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_versions_path ON versions(path);

CREATE TABLE IF NOT EXISTS version_chunks (
    version_id INTEGER NOT NULL REFERENCES versions(id) ON DELETE CASCADE,
    idx        INTEGER NOT NULL,
    chunk_hash TEXT NOT NULL REFERENCES chunks(hash),
    PRIMARY KEY (version_id, idx)
);

CREATE INDEX IF NOT EXISTS idx_version_chunks_hash ON version_chunks(chunk_hash);
"#;

/// Versões guardadas por arquivo, por padrão.
pub const DEFAULT_KEEP_VERSIONS: u32 = 10;
const META_KEEP_VERSIONS: &str = "versions.keep";
const META_VERSION_DAYS: &str = "versions.max_days";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub id: i64,
    pub path: String,
    pub size: u64,
    pub sha256: String,
    /// Segundos desde a época Unix.
    pub created: i64,
    pub modified: i64,
}

/// Uma versão anterior de um arquivo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionEntry {
    pub id: i64,
    pub path: String,
    pub size: u64,
    pub sha256: String,
    /// Data da última alteração desta versão.
    pub modified: i64,
    /// Quando ela deixou de ser a atual.
    pub archived: i64,
    /// O arquivo foi apagado (em vez de substituído).
    pub deleted: bool,
}

/// Quantas versões anteriores guardar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VersionPolicy {
    /// Versões por arquivo (0 desliga o versionamento).
    pub keep: u32,
    /// Apaga versões mais velhas que isto, em dias (0 = sem limite).
    pub max_days: u32,
}

impl Default for VersionPolicy {
    fn default() -> Self {
        Self { keep: DEFAULT_KEEP_VERSIONS, max_days: 0 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub path: String,
    pub created: i64,
    pub modified: i64,
}

/// Um item do sistema de arquivos virtual.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    File(FileEntry),
    Dir(DirEntry),
}

impl Node {
    pub fn path(&self) -> &str {
        match self {
            Node::File(f) => &f.path,
            Node::Dir(d) => &d.path,
        }
    }

    pub fn is_dir(&self) -> bool {
        matches!(self, Node::Dir(_))
    }

    pub fn name(&self) -> &str {
        file_name(self.path())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkEntry {
    pub hash: String,
    pub remote_id: String,
    pub backend_ref: String,
    pub size: u64,
    pub stored_size: u64,
    pub refcount: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingUpload {
    pub seq: i64,
    pub snapshot: String,
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stats {
    pub files: u64,
    /// Soma dos tamanhos dos arquivos.
    pub logical_bytes: u64,
    pub chunks: u64,
    /// Bytes únicos após deduplicação.
    pub unique_bytes: u64,
    /// Bytes efetivamente enviados ao backend (após compressão/criptografia).
    pub stored_bytes: u64,
    /// Versões anteriores guardadas.
    pub versions: u64,
    /// Soma dos tamanhos das versões anteriores.
    pub version_bytes: u64,
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Normaliza um caminho virtual para a forma `/a/b/c`.
pub fn normalize_path(path: &str) -> Result<String> {
    let mut parts = Vec::new();
    for p in path.split(['/', '\\']) {
        match p {
            "" | "." => {}
            ".." => return Err(Error::InvalidPath(format!("'..' não é permitido: {path}"))),
            p if p.contains(['<', '>', ':', '"', '|', '?', '*', '\0']) => {
                return Err(Error::InvalidPath(format!("caractere inválido em: {path}")))
            }
            p => parts.push(p),
        }
    }
    Ok(format!("/{}", parts.join("/")))
}

/// Pasta que contém `path` (já normalizado). A raiz não tem pai.
pub fn parent_of(path: &str) -> Option<&str> {
    if path == "/" {
        return None;
    }
    match path.rfind('/') {
        Some(0) => Some("/"),
        Some(i) => Some(&path[..i]),
        None => Some("/"),
    }
}

/// Último componente do caminho.
pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Prefixo usado para encontrar descendentes de uma pasta: "/" ou "/a/b/".
fn child_prefix(dir: &str) -> String {
    if dir == "/" {
        "/".into()
    } else {
        format!("{dir}/")
    }
}

/// `true` se `path` está dentro de `dir` (comparação sem caixa, como o SQLite NOCASE: só ASCII).
fn is_under(path: &str, dir: &str) -> bool {
    let prefix = child_prefix(dir);
    // `get` evita pânico se o corte cair no meio de um caractere UTF-8.
    path.len() > prefix.len() && path.get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(&prefix))
}

fn file_from_row(r: &Row) -> rusqlite::Result<FileEntry> {
    Ok(FileEntry {
        id: r.get("id")?,
        path: r.get("path")?,
        size: r.get::<_, i64>("size")? as u64,
        sha256: r.get("sha256")?,
        created: r.get("created")?,
        modified: r.get("modified")?,
    })
}

fn dir_from_row(r: &Row) -> rusqlite::Result<DirEntry> {
    Ok(DirEntry { path: r.get("path")?, created: r.get("created")?, modified: r.get("modified")? })
}

fn version_from_row(r: &Row) -> rusqlite::Result<VersionEntry> {
    Ok(VersionEntry {
        id: r.get("id")?,
        path: r.get("path")?,
        size: r.get::<_, i64>("size")? as u64,
        sha256: r.get("sha256")?,
        modified: r.get("modified")?,
        archived: r.get("archived")?,
        deleted: r.get::<_, i64>("deleted")? != 0,
    })
}

fn chunk_from_row(r: &Row) -> rusqlite::Result<ChunkEntry> {
    Ok(ChunkEntry {
        hash: r.get("hash")?,
        remote_id: r.get("remote_id")?,
        backend_ref: r.get("backend_ref")?,
        size: r.get::<_, i64>("size")? as u64,
        stored_size: r.get::<_, i64>("stored_size")? as u64,
        refcount: r.get("refcount")?,
    })
}

pub struct MetadataStore {
    conn: Connection,
}

impl MetadataStore {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        Self::setup(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::setup(Connection::open_in_memory()?)
    }

    fn setup(conn: Connection) -> Result<Self> {
        conn.execute_batch(SCHEMA)?;
        let mut store = Self { conn };
        store.migrate()?;
        Ok(store)
    }

    /// Repositórios da v0.1 não tinham a tabela `dirs`: cria as pastas a partir dos arquivos.
    fn migrate(&mut self) -> Result<()> {
        if self.get_meta("dirs_backfilled")?.is_some() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        let paths: Vec<String> = {
            let mut stmt = tx.prepare("SELECT path FROM files")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let ts = now();
        for p in &paths {
            if let Some(parent) = parent_of(p) {
                ensure_dirs(&tx, parent, ts)?;
            }
        }
        tx.execute("INSERT OR REPLACE INTO meta(key, value) VALUES('dirs_backfilled', ?1)", [&b"1"[..]])?;
        tx.commit()?;
        Ok(())
    }

    // ---- meta ---------------------------------------------------------------

    pub fn get_meta(&self, key: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn
            // Aceita BLOB ou TEXT, para tolerar valores gravados por outras ferramentas.
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| Ok(r.get_ref(0)?.as_bytes()?.to_vec()))
            .optional()?)
    }

    pub fn get_meta_str(&self, key: &str) -> Result<Option<String>> {
        self.get_meta(key)?
            .map(|v| String::from_utf8(v).map_err(|e| Error::Config(e.to_string())))
            .transpose()
    }

    pub fn set_meta(&self, key: &str, value: impl AsRef<[u8]>) -> Result<()> {
        self.conn.execute(
            "INSERT INTO meta(key, value) VALUES(?1, ?2) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value.as_ref()],
        )?;
        Ok(())
    }

    pub fn delete_meta(&self, key: &str) -> Result<()> {
        self.conn.execute("DELETE FROM meta WHERE key = ?1", [key])?;
        Ok(())
    }

    // ---- chunks -------------------------------------------------------------

    pub fn get_chunk(&self, hash: &str) -> Result<Option<ChunkEntry>> {
        Ok(self
            .conn
            .query_row("SELECT * FROM chunks WHERE hash = ?1", [hash], chunk_from_row)
            .optional()?)
    }

    /// Registra um bloco recém-enviado, com refcount 0. Ele só passa a ser
    /// referenciado quando o arquivo é confirmado em [`commit_file`](Self::commit_file);
    /// se o envio for interrompido antes disso, o bloco vira órfão e o `gc` o remove.
    ///
    /// Devolve `false` se outro envio registrou o mesmo bloco antes.
    pub fn add_chunk(&self, hash: &str, remote_id: &str, backend_ref: &str, size: u64, stored_size: u64) -> Result<bool> {
        let n = self.conn.execute(
            "INSERT OR IGNORE INTO chunks(hash, remote_id, backend_ref, size, stored_size, refcount) \
             VALUES(?1, ?2, ?3, ?4, ?5, 0)",
            params![hash, remote_id, backend_ref, size as i64, stored_size as i64],
        )?;
        Ok(n == 1)
    }

    pub fn orphan_chunks(&self) -> Result<Vec<ChunkEntry>> {
        let mut stmt = self.conn.prepare("SELECT * FROM chunks WHERE refcount <= 0")?;
        let rows = stmt.query_map([], chunk_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn remove_chunk(&self, hash: &str) -> Result<()> {
        self.conn.execute("DELETE FROM chunks WHERE hash = ?1 AND refcount <= 0", [hash])?;
        Ok(())
    }

    // ---- arquivos -----------------------------------------------------------

    pub fn get_file(&self, path: &str) -> Result<Option<FileEntry>> {
        let path = normalize_path(path)?;
        Ok(self
            .conn
            .query_row("SELECT * FROM files WHERE path = ?1", [path], file_from_row)
            .optional()?)
    }

    /// Lista os arquivos sob `prefix` (o próprio caminho e todos os descendentes).
    pub fn list_files(&self, prefix: &str) -> Result<Vec<FileEntry>> {
        let prefix = normalize_path(prefix)?;
        let mut stmt = self.conn.prepare("SELECT * FROM files ORDER BY path")?;
        let rows = stmt.query_map([], file_from_row)?;
        let mut out = Vec::new();
        for f in rows {
            let f = f?;
            if prefix == "/" || f.path.eq_ignore_ascii_case(&prefix) || is_under(&f.path, &prefix) {
                out.push(f);
            }
        }
        Ok(out)
    }

    pub fn file_chunks(&self, file_id: i64) -> Result<Vec<ChunkEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.* FROM file_chunks fc JOIN chunks c ON c.hash = fc.chunk_hash \
             WHERE fc.file_id = ?1 ORDER BY fc.idx",
        )?;
        let rows = stmt.query_map([file_id], chunk_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Grava (ou substitui) um arquivo atomicamente, ajustando os refcounts e
    /// criando as pastas que faltarem.
    pub fn commit_file(&mut self, path: &str, size: u64, sha256: &str, chunk_hashes: &[String]) -> Result<FileEntry> {
        let path = normalize_path(path)?;
        if path == "/" {
            return Err(Error::IsDirectory(path));
        }
        let ts = now();
        let tx = self.conn.transaction()?;
        if dir_exists(&tx, &path)? {
            return Err(Error::IsDirectory(path));
        }
        ensure_dirs(&tx, parent_of(&path).unwrap_or("/"), ts)?;

        let old: Option<(i64, i64)> = tx
            .query_row("SELECT id, created FROM files WHERE path = ?1", [&path], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let created = match old {
            Some((id, created)) => {
                retire_file(&tx, id, Some(sha256))?;
                created
            }
            None => ts,
        };

        tx.execute(
            "INSERT INTO files(path, size, sha256, created, modified) VALUES(?1, ?2, ?3, ?4, ?5)",
            params![path, size as i64, sha256, created, ts],
        )?;
        let file_id = tx.last_insert_rowid();
        {
            let mut ins = tx.prepare("INSERT INTO file_chunks(file_id, idx, chunk_hash) VALUES(?1, ?2, ?3)")?;
            let mut inc = tx.prepare("UPDATE chunks SET refcount = refcount + 1 WHERE hash = ?1")?;
            for (i, h) in chunk_hashes.iter().enumerate() {
                ins.execute(params![file_id, i as i64, h])?;
                if inc.execute([h])? != 1 {
                    return Err(Error::Integrity(format!("bloco {h} não registrado")));
                }
            }
        }
        tx.commit()?;
        Ok(FileEntry { id: file_id, path, size, sha256: sha256.to_owned(), created, modified: ts })
    }

    pub fn delete_file(&mut self, path: &str) -> Result<bool> {
        let path = normalize_path(path)?;
        let tx = self.conn.transaction()?;
        let id: Option<i64> = tx
            .query_row("SELECT id FROM files WHERE path = ?1", [&path], |r| r.get(0))
            .optional()?;
        let found = match id {
            Some(id) => {
                retire_file(&tx, id, None)?;
                true
            }
            None => false,
        };
        tx.commit()?;
        Ok(found)
    }

    /// Mantido por compatibilidade com a CLI da v0.1: renomeia um arquivo sem substituir.
    pub fn move_file(&mut self, src: &str, dst: &str) -> Result<()> {
        self.rename(src, dst, false)
    }

    // ---- pastas e navegação ---------------------------------------------------

    /// Procura um arquivo ou pasta. A raiz sempre existe.
    pub fn lookup(&self, path: &str) -> Result<Option<Node>> {
        let path = normalize_path(path)?;
        if path == "/" {
            return Ok(Some(Node::Dir(DirEntry { path, created: 0, modified: 0 })));
        }
        if let Some(f) = self.conn.query_row("SELECT * FROM files WHERE path = ?1", [&path], file_from_row).optional()? {
            return Ok(Some(Node::File(f)));
        }
        Ok(self
            .conn
            .query_row("SELECT * FROM dirs WHERE path = ?1", [&path], dir_from_row)
            .optional()?
            .map(Node::Dir))
    }

    /// Filhos diretos de uma pasta, pastas primeiro, depois por nome.
    pub fn list_dir(&self, path: &str) -> Result<Vec<Node>> {
        let path = normalize_path(path)?;
        match self.lookup(&path)? {
            Some(Node::Dir(_)) => {}
            Some(Node::File(_)) => return Err(Error::NotADirectory(path)),
            None => return Err(Error::NotFound(path)),
        }
        let prefix = child_prefix(&path);
        let n = prefix.chars().count() as i64;
        let mut out = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT * FROM dirs WHERE substr(path, 1, ?1) = ?2 COLLATE NOCASE \
                 AND length(path) > ?1 AND instr(substr(path, ?1 + 1), '/') = 0 ORDER BY path",
            )?;
            for d in stmt.query_map(params![n, prefix], dir_from_row)? {
                out.push(Node::Dir(d?));
            }
        }
        {
            let mut stmt = self.conn.prepare(
                "SELECT * FROM files WHERE substr(path, 1, ?1) = ?2 COLLATE NOCASE \
                 AND instr(substr(path, ?1 + 1), '/') = 0 ORDER BY path",
            )?;
            for f in stmt.query_map(params![n, prefix], file_from_row)? {
                out.push(Node::File(f?));
            }
        }
        Ok(out)
    }

    /// Cria uma pasta (e as intermediárias que faltarem).
    pub fn mkdir(&mut self, path: &str) -> Result<DirEntry> {
        let path = normalize_path(path)?;
        let tx = self.conn.transaction()?;
        let ts = now();
        if file_exists(&tx, &path)? {
            return Err(Error::AlreadyExists(path));
        }
        ensure_dirs(&tx, &path, ts)?;
        let d = tx.query_row("SELECT * FROM dirs WHERE path = ?1", [&path], dir_from_row).optional()?;
        tx.commit()?;
        Ok(d.unwrap_or(DirEntry { path, created: ts, modified: ts }))
    }

    /// Remove uma pasta vazia.
    pub fn rmdir(&mut self, path: &str) -> Result<()> {
        let path = normalize_path(path)?;
        if path == "/" {
            return Err(Error::InvalidPath("a raiz não pode ser removida".into()));
        }
        if !self.list_dir(&path)?.is_empty() {
            return Err(Error::DirectoryNotEmpty(path));
        }
        self.conn.execute("DELETE FROM dirs WHERE path = ?1", [&path])?;
        Ok(())
    }

    /// Renomeia/move um arquivo ou uma pasta inteira.
    ///
    /// Com `replace`, um *arquivo* existente no destino é substituído; uma
    /// pasta existente no destino nunca é.
    pub fn rename(&mut self, src: &str, dst: &str, replace: bool) -> Result<()> {
        let (src, dst) = (normalize_path(src)?, normalize_path(dst)?);
        if src == "/" || dst == "/" {
            return Err(Error::InvalidPath("a raiz não pode ser movida".into()));
        }
        let tx = self.conn.transaction()?;
        let ts = now();
        let src_is_file = file_exists(&tx, &src)?;
        let src_is_dir = !src_is_file && dir_exists(&tx, &src)?;
        if !src_is_file && !src_is_dir {
            return Err(Error::NotFound(src));
        }
        let same = src.eq_ignore_ascii_case(&dst); // só muda a caixa das letras
        if !same {
            if dir_exists(&tx, &dst)? {
                return Err(Error::AlreadyExists(dst));
            }
            if let Some(id) = tx.query_row("SELECT id FROM files WHERE path = ?1", [&dst], |r| r.get::<_, i64>(0)).optional()? {
                if !replace || src_is_dir {
                    return Err(Error::AlreadyExists(dst));
                }
                let src_sha: String = tx.query_row("SELECT sha256 FROM files WHERE path = ?1", [&src], |r| r.get(0))?;
                retire_file(&tx, id, Some(&src_sha))?;
            }
        }
        if src_is_dir && is_under(&dst, &src) {
            return Err(Error::InvalidPath(format!("não é possível mover {src} para dentro de si mesma")));
        }
        ensure_dirs(&tx, parent_of(&dst).unwrap_or("/"), ts)?;

        if src_is_file {
            tx.execute("UPDATE files SET path = ?1, modified = ?2 WHERE path = ?3", params![dst, ts, src])?;
        } else {
            let old_prefix = format!("{src}/");
            let n = old_prefix.chars().count() as i64;
            let new_prefix = format!("{dst}/");
            tx.execute("UPDATE dirs SET path = ?1, modified = ?2 WHERE path = ?3", params![dst, ts, src])?;
            tx.execute(
                "UPDATE dirs SET path = ?1 || substr(path, ?2 + 1) WHERE substr(path, 1, ?2) = ?3 COLLATE NOCASE",
                params![new_prefix, n, old_prefix],
            )?;
            tx.execute(
                "UPDATE files SET path = ?1 || substr(path, ?2 + 1) WHERE substr(path, 1, ?2) = ?3 COLLATE NOCASE",
                params![new_prefix, n, old_prefix],
            )?;
            // O histórico dos arquivos acompanha a pasta. (O de um arquivo
            // renomeado sozinho fica no caminho antigo: editores como o Word
            // salvam renomeando o original para um nome temporário.)
            tx.execute(
                "UPDATE versions SET path = ?1 || substr(path, ?2 + 1) WHERE substr(path, 1, ?2) = ?3 COLLATE NOCASE",
                params![new_prefix, n, old_prefix],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    // ---- envios pendentes da unidade virtual ---------------------------------

    pub fn add_pending(&self, snapshot: &str, path: &str) -> Result<i64> {
        self.conn.execute(
            "INSERT OR REPLACE INTO pending_uploads(snapshot, path) VALUES(?1, ?2)",
            params![snapshot, path],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn update_pending_path(&self, snapshot: &str, path: &str) -> Result<()> {
        self.conn.execute("UPDATE pending_uploads SET path = ?1 WHERE snapshot = ?2", params![path, snapshot])?;
        Ok(())
    }

    pub fn remove_pending(&self, snapshot: &str) -> Result<()> {
        self.conn.execute("DELETE FROM pending_uploads WHERE snapshot = ?1", [snapshot])?;
        Ok(())
    }

    pub fn list_pending(&self) -> Result<Vec<PendingUpload>> {
        let mut stmt = self.conn.prepare("SELECT seq, snapshot, path FROM pending_uploads ORDER BY seq")?;
        let rows = stmt.query_map([], |r| Ok(PendingUpload { seq: r.get(0)?, snapshot: r.get(1)?, path: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- snapshot para backup -------------------------------------------------

    /// Grava em `dest` uma cópia consistente do banco, pronta para backup:
    /// sem a fila de envios (caminhos locais), sem as chaves `backup.*`
    /// (que mudam a cada backup e impediriam detectar "nada mudou") e sem as
    /// chaves `secret.*` (credenciais de acesso ao backend).
    pub fn snapshot_to(&self, dest: &Path) -> Result<()> {
        let _ = std::fs::remove_file(dest);
        self.conn.execute("VACUUM INTO ?1", [dest.to_string_lossy()])?;
        let copy = Connection::open(dest)?;
        copy.execute_batch(
            "PRAGMA journal_mode = DELETE;
             DELETE FROM meta WHERE key LIKE 'backup.%' OR key LIKE 'secret.%';
             DELETE FROM pending_uploads;
             VACUUM;",
        )?;
        copy.close().map_err(|(_, e)| e)?;
        Ok(())
    }

    /// Impressão digital do conteúdo lógico do índice (as mesmas linhas que
    /// vão para o backup). Os bytes do arquivo SQLite variam entre cópias
    /// idênticas, então a detecção de mudanças usa isto.
    pub fn fingerprint(&self) -> Result<String> {
        use sha2::{Digest, Sha256};
        use rusqlite::types::ValueRef;
        let mut h = Sha256::new();
        let queries = [
            "SELECT key, value FROM meta WHERE key NOT LIKE 'backup.%' AND key NOT LIKE 'secret.%' ORDER BY key",
            "SELECT hash, remote_id, backend_ref, size, stored_size, refcount FROM chunks ORDER BY hash",
            "SELECT id, path, size, sha256, created, modified FROM files ORDER BY id",
            "SELECT file_id, idx, chunk_hash FROM file_chunks ORDER BY file_id, idx",
            "SELECT path, created, modified FROM dirs ORDER BY path",
            "SELECT id, path, size, sha256, created, modified, archived, deleted FROM versions ORDER BY id",
            "SELECT version_id, idx, chunk_hash FROM version_chunks ORDER BY version_id, idx",
        ];
        for q in queries {
            h.update(q.as_bytes());
            let mut stmt = self.conn.prepare(q)?;
            let cols = stmt.column_count();
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                for i in 0..cols {
                    match row.get_ref(i)? {
                        ValueRef::Null => h.update([0u8]),
                        ValueRef::Integer(v) => {
                            h.update([1u8]);
                            h.update(v.to_le_bytes());
                        }
                        ValueRef::Real(v) => {
                            h.update([2u8]);
                            h.update(v.to_le_bytes());
                        }
                        ValueRef::Text(t) | ValueRef::Blob(t) => {
                            h.update([3u8]);
                            h.update((t.len() as u64).to_le_bytes());
                            h.update(t);
                        }
                    }
                }
            }
        }
        Ok(hex::encode(h.finalize()))
    }

    // ---- migração de backend ------------------------------------------------
    //
    // Os blocos são copiados para o novo backend e cada nova referência fica na
    // tabela `migration`; o índice só passa a apontar para elas em
    // `migration_finish`. Uma migração interrompida é retomada de onde parou.

    /// Inicia (ou retoma) a migração para o destino `dest` (descrição
    /// estável do novo backend). Um destino diferente recomeça do zero.
    pub fn migration_begin(&self, dest: &str) -> Result<()> {
        self.conn.execute_batch("CREATE TABLE IF NOT EXISTS migration (hash TEXT PRIMARY KEY, new_ref TEXT NOT NULL)")?;
        if self.get_meta_str("migration.dest")?.as_deref() != Some(dest) {
            self.conn.execute("DELETE FROM migration", [])?;
            self.set_meta("migration.dest", dest)?;
        }
        Ok(())
    }

    /// Destino de uma migração iniciada e não concluída.
    pub fn migration_dest(&self) -> Result<Option<String>> {
        self.get_meta_str("migration.dest")
    }

    /// Blocos ainda não copiados.
    pub fn migration_pending(&self) -> Result<Vec<ChunkEntry>> {
        let mut stmt = self
            .conn
            .prepare("SELECT * FROM chunks WHERE hash NOT IN (SELECT hash FROM migration) ORDER BY rowid")?;
        let rows = stmt.query_map([], chunk_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn migration_record(&self, hash: &str, new_ref: &str) -> Result<()> {
        self.conn
            .execute("INSERT OR REPLACE INTO migration(hash, new_ref) VALUES(?1, ?2)", params![hash, new_ref])?;
        Ok(())
    }

    /// (blocos já copiados, total de blocos).
    pub fn migration_progress(&self) -> Result<(u64, u64)> {
        let total: i64 = self.conn.query_row("SELECT COUNT(*) FROM chunks", [], |r| r.get(0))?;
        let done: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM chunks WHERE hash IN (SELECT hash FROM migration)", [], |r| r.get(0))?;
        Ok((done as u64, total as u64))
    }

    /// Conclui: todos os blocos passam a apontar para o novo backend e o
    /// estado do backup do índice (que vivia no backend antigo) é zerado.
    /// Devolve as referências antigas dos blocos, para limpeza opcional.
    pub fn migration_finish(&mut self) -> Result<Vec<String>> {
        let tx = self.conn.transaction()?;
        let missing: i64 = tx.query_row(
            "SELECT COUNT(*) FROM chunks WHERE hash NOT IN (SELECT hash FROM migration)",
            [],
            |r| r.get(0),
        )?;
        if missing > 0 {
            return Err(Error::Config(format!("{missing} bloco(s) ainda não foram copiados")));
        }
        let old: Vec<String> = {
            let mut stmt = tx.prepare("SELECT backend_ref FROM chunks")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        tx.execute(
            "UPDATE chunks SET backend_ref = (SELECT new_ref FROM migration m WHERE m.hash = chunks.hash)",
            [],
        )?;
        tx.execute("DELETE FROM meta WHERE key LIKE 'backup.%' OR key = 'migration.dest'", [])?;
        tx.execute_batch("DROP TABLE migration")?;
        tx.commit()?;
        Ok(old)
    }

    // ---- versões -------------------------------------------------------------

    pub fn version_policy(&self) -> Result<VersionPolicy> {
        version_policy(&self.conn)
    }

    /// Muda a retenção e já apaga as versões que ficaram de fora.
    /// Devolve quantas versões foram apagadas.
    pub fn set_version_policy(&mut self, policy: VersionPolicy) -> Result<u64> {
        self.set_meta(META_KEEP_VERSIONS, policy.keep.to_string())?;
        self.set_meta(META_VERSION_DAYS, policy.max_days.to_string())?;
        self.prune_versions()
    }

    /// Aplica a retenção a todos os arquivos (a idade máxima só é conferida
    /// assim, ou quando o arquivo muda). Devolve quantas versões foram apagadas.
    pub fn prune_versions(&mut self) -> Result<u64> {
        let tx = self.conn.transaction()?;
        let policy = version_policy(&tx)?;
        let paths: Vec<String> = {
            let mut stmt = tx.prepare("SELECT DISTINCT path FROM versions")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let mut n = 0;
        for p in &paths {
            n += prune_path(&tx, p, policy)?;
        }
        tx.commit()?;
        Ok(n)
    }

    /// Versões anteriores de um arquivo, da mais nova para a mais antiga.
    pub fn list_versions(&self, path: &str) -> Result<Vec<VersionEntry>> {
        let path = normalize_path(path)?;
        let mut stmt = self.conn.prepare("SELECT * FROM versions WHERE path = ?1 ORDER BY archived DESC, id DESC")?;
        let rows = stmt.query_map([path], version_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn get_version(&self, id: i64) -> Result<Option<VersionEntry>> {
        Ok(self.conn.query_row("SELECT * FROM versions WHERE id = ?1", [id], version_from_row).optional()?)
    }

    pub fn version_chunks(&self, id: i64) -> Result<Vec<ChunkEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.* FROM version_chunks vc JOIN chunks c ON c.hash = vc.chunk_hash \
             WHERE vc.version_id = ?1 ORDER BY vc.idx",
        )?;
        let rows = stmt.query_map([id], chunk_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Arquivos apagados que ainda podem ser recuperados (a versão mais
    /// recente de cada um), sob `prefix`.
    pub fn list_deleted(&self, prefix: &str) -> Result<Vec<VersionEntry>> {
        let prefix = normalize_path(prefix)?;
        let mut stmt = self.conn.prepare(
            "SELECT v.* FROM versions v WHERE v.deleted = 1 \
               AND v.id = (SELECT v2.id FROM versions v2 WHERE v2.path = v.path ORDER BY v2.archived DESC, v2.id DESC LIMIT 1) \
               AND NOT EXISTS (SELECT 1 FROM files f WHERE f.path = v.path) \
             ORDER BY v.archived DESC",
        )?;
        let rows = stmt.query_map([], version_from_row)?;
        let mut out = Vec::new();
        for v in rows {
            let v = v?;
            if prefix == "/" || is_under(&v.path, &prefix) {
                out.push(v);
            }
        }
        Ok(out)
    }

    /// Volta um arquivo a uma versão anterior (ou a grava em `dest`). O
    /// conteúdo atual, se houver, vira uma versão. A versão restaurada
    /// continua no histórico.
    pub fn restore_version(&mut self, id: i64, dest: Option<&str>) -> Result<FileEntry> {
        let v = self.get_version(id)?.ok_or_else(|| Error::NotFound(format!("versão {id}")))?;
        let hashes: Vec<String> = {
            let mut stmt = self.conn.prepare("SELECT chunk_hash FROM version_chunks WHERE version_id = ?1 ORDER BY idx")?;
            let rows = stmt.query_map([id], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        self.commit_file(dest.unwrap_or(&v.path), v.size, &v.sha256, &hashes)
    }

    /// Apaga uma versão (os blocos só saem do backend no `gc`).
    pub fn delete_version(&mut self, id: i64) -> Result<bool> {
        let tx = self.conn.transaction()?;
        let found = tx.query_row("SELECT 1 FROM versions WHERE id = ?1", [id], |_| Ok(())).optional()?.is_some();
        if found {
            drop_version(&tx, id)?;
        }
        tx.commit()?;
        Ok(found)
    }

    /// Apaga todo o histórico de um caminho (ex.: esvaziar da lixeira um
    /// arquivo apagado). Devolve quantas versões foram apagadas.
    pub fn delete_versions_of(&mut self, path: &str) -> Result<u64> {
        let path = normalize_path(path)?;
        let tx = self.conn.transaction()?;
        // Soma todas as ocorrências do caminho antes de apagar as versões.
        // O ON DELETE CASCADE remove os vínculos na mesma transação.
        tx.execute(
            "UPDATE chunks SET refcount = refcount - used.n \
             FROM (SELECT chunk_hash, COUNT(*) AS n FROM version_chunks \
                   WHERE version_id IN (SELECT id FROM versions WHERE path = ?1) \
                   GROUP BY chunk_hash) AS used WHERE chunks.hash = used.chunk_hash",
            [&path],
        )?;
        let removed = tx.execute("DELETE FROM versions WHERE path = ?1", [&path])?;
        tx.commit()?;
        Ok(removed as u64)
    }

    // ---- estatísticas -------------------------------------------------------

    pub fn stats(&self) -> Result<Stats> {
        let (files, logical): (i64, i64) =
            self.conn.query_row("SELECT COUNT(*), COALESCE(SUM(size), 0) FROM files", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let (chunks, unique, stored): (i64, i64, i64) = self.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(size), 0), COALESCE(SUM(stored_size), 0) FROM chunks",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let (versions, version_bytes): (i64, i64) =
            self.conn.query_row("SELECT COUNT(*), COALESCE(SUM(size), 0) FROM versions", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(Stats {
            files: files as u64,
            logical_bytes: logical as u64,
            chunks: chunks as u64,
            unique_bytes: unique as u64,
            stored_bytes: stored as u64,
            versions: versions as u64,
            version_bytes: version_bytes as u64,
        })
    }
}

fn file_exists(tx: &Transaction, path: &str) -> Result<bool> {
    Ok(tx.query_row("SELECT 1 FROM files WHERE path = ?1", [path], |_| Ok(())).optional()?.is_some())
}

fn dir_exists(tx: &Transaction, path: &str) -> Result<bool> {
    Ok(path == "/" || tx.query_row("SELECT 1 FROM dirs WHERE path = ?1", [path], |_| Ok(())).optional()?.is_some())
}

/// Garante que `dir` e todas as pastas acima dela existam, recusando se
/// algum componente for um arquivo.
fn ensure_dirs(tx: &Transaction, dir: &str, ts: i64) -> Result<()> {
    let mut current = String::new();
    for part in dir.split('/').filter(|p| !p.is_empty()) {
        current.push('/');
        current.push_str(part);
        if file_exists(tx, &current)? {
            return Err(Error::NotADirectory(current));
        }
        tx.execute(
            "INSERT OR IGNORE INTO dirs(path, created, modified) VALUES(?1, ?2, ?2)",
            params![current, ts],
        )?;
    }
    Ok(())
}

fn version_policy(conn: &Connection) -> Result<VersionPolicy> {
    let get = |k: &str| -> Result<Option<u32>> {
        Ok(conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [k], |r| Ok(r.get_ref(0)?.as_bytes()?.to_vec()))
            .optional()?
            .and_then(|v| String::from_utf8(v).ok()?.trim().parse().ok()))
    };
    let d = VersionPolicy::default();
    Ok(VersionPolicy {
        keep: get(META_KEEP_VERSIONS)?.unwrap_or(d.keep),
        max_days: get(META_VERSION_DAYS)?.unwrap_or(d.max_days),
    })
}

/// Tira um arquivo do lugar: vira uma versão anterior (se o versionamento
/// estiver ligado) ou é simplesmente removido. `replaced_by` é o hash do
/// conteúdo novo, quando o arquivo está sendo substituído (`None` = apagado).
/// Arquivos vazios e substituições pelo mesmo conteúdo não geram versão.
fn retire_file(conn: &Connection, file_id: i64, replaced_by: Option<&str>) -> Result<()> {
    let policy = version_policy(conn)?;
    let (path, size, sha, created, modified): (String, i64, String, i64, i64) = conn.query_row(
        "SELECT path, size, sha256, created, modified FROM files WHERE id = ?1",
        [file_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )?;
    if policy.keep == 0 || size == 0 || replaced_by == Some(sha.as_str()) {
        return release_file(conn, file_id);
    }
    conn.execute(
        "INSERT INTO versions(path, size, sha256, created, modified, archived, deleted) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![path, size, sha, created, modified, now(), replaced_by.is_none() as i64],
    )?;
    let vid = conn.last_insert_rowid();
    // Os blocos passam do arquivo para a versão: o refcount não muda.
    conn.execute(
        "INSERT INTO version_chunks(version_id, idx, chunk_hash) SELECT ?1, idx, chunk_hash FROM file_chunks WHERE file_id = ?2",
        params![vid, file_id],
    )?;
    conn.execute("DELETE FROM file_chunks WHERE file_id = ?1", [file_id])?;
    conn.execute("DELETE FROM files WHERE id = ?1", [file_id])?;
    prune_path(conn, &path, policy)?;
    Ok(())
}

/// Apaga as versões de `path` além da retenção.
fn prune_path(conn: &Connection, path: &str, policy: VersionPolicy) -> Result<u64> {
    let ids: Vec<(i64, i64)> = {
        let mut stmt = conn.prepare("SELECT id, archived FROM versions WHERE path = ?1 ORDER BY archived DESC, id DESC")?;
        let rows = stmt.query_map([path], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let oldest = (policy.max_days > 0).then(|| now() - policy.max_days as i64 * 86_400);
    let mut n = 0;
    for (i, (id, archived)) in ids.into_iter().enumerate() {
        if i >= policy.keep as usize || oldest.is_some_and(|o| archived < o) {
            drop_version(conn, id)?;
            n += 1;
        }
    }
    Ok(n)
}

fn drop_version(conn: &Connection, id: i64) -> Result<()> {
    conn.execute(
        "UPDATE chunks SET refcount = refcount - used.n \
         FROM (SELECT chunk_hash, COUNT(*) AS n FROM version_chunks WHERE version_id = ?1 GROUP BY chunk_hash) AS used \
         WHERE chunks.hash = used.chunk_hash",
        [id],
    )?;
    conn.execute("DELETE FROM version_chunks WHERE version_id = ?1", [id])?;
    conn.execute("DELETE FROM versions WHERE id = ?1", [id])?;
    Ok(())
}

/// Remove um arquivo e decrementa o refcount de cada ocorrência de bloco
/// (um mesmo bloco pode aparecer várias vezes no mesmo arquivo).
fn release_file(conn: &Connection, file_id: i64) -> Result<()> {
    conn.execute(
        "UPDATE chunks SET refcount = refcount - used.n \
         FROM (SELECT chunk_hash, COUNT(*) AS n FROM file_chunks WHERE file_id = ?1 GROUP BY chunk_hash) AS used \
         WHERE chunks.hash = used.chunk_hash",
        [file_id],
    )?;
    conn.execute("DELETE FROM file_chunks WHERE file_id = ?1", [file_id])?;
    conn.execute("DELETE FROM files WHERE id = ?1", [file_id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(nodes: &[Node]) -> Vec<String> {
        nodes.iter().map(|n| format!("{}{}", n.name(), if n.is_dir() { "/" } else { "" })).collect()
    }

    #[test]
    fn normalize() {
        assert_eq!(normalize_path("a/b").unwrap(), "/a/b");
        assert_eq!(normalize_path("\\a\\.\\b\\").unwrap(), "/a/b");
        assert_eq!(normalize_path("").unwrap(), "/");
        assert!(normalize_path("/a/../b").is_err());
        assert!(normalize_path("/a:b").is_err());
        assert_eq!(parent_of("/a/b"), Some("/a"));
        assert_eq!(parent_of("/a"), Some("/"));
        assert_eq!(parent_of("/"), None);
    }

    #[test]
    fn refcount_with_repeated_chunks() {
        let mut m = MetadataStore::open_in_memory().unwrap();
        m.set_version_policy(VersionPolicy { keep: 0, max_days: 0 }).unwrap();
        m.add_chunk("h1", "r1", "ref1", 10, 10).unwrap();
        m.add_chunk("h2", "r2", "ref2", 10, 10).unwrap();
        assert!(!m.add_chunk("h2", "r2", "ref2", 10, 10).unwrap());
        let hs = vec!["h1".to_string(), "h1".to_string(), "h2".to_string()];
        m.commit_file("/a", 30, "x", &hs).unwrap();
        m.commit_file("/b", 10, "y", &["h1".to_string()]).unwrap();
        assert_eq!(m.get_chunk("h1").unwrap().unwrap().refcount, 3);

        m.delete_file("/a").unwrap();
        assert_eq!(m.get_chunk("h1").unwrap().unwrap().refcount, 1);
        assert_eq!(m.get_chunk("h2").unwrap().unwrap().refcount, 0);
        let orphans: Vec<_> = m.orphan_chunks().unwrap().into_iter().map(|c| c.hash).collect();
        assert_eq!(orphans, vec!["h2"]);
    }

    #[test]
    fn purge_counts_duplicates_across_versions_and_preserves_other_paths() {
        let mut m = MetadataStore::open_in_memory().unwrap();
        for h in ["x", "y"] {
            m.add_chunk(h, h, h, 1, 1).unwrap();
        }
        for path in ["/a", "/ab"] {
            m.commit_file(path, 2, "xx", &["x".into(), "x".into()]).unwrap();
            m.commit_file(path, 2, "xy", &["x".into(), "y".into()]).unwrap();
            m.commit_file(path, 1, "y", &["y".into()]).unwrap();
        }
        assert_eq!(m.delete_versions_of("/A").unwrap(), 2);
        assert_eq!(m.delete_versions_of("/a").unwrap(), 0);
        assert_eq!(m.list_versions("/ab").unwrap().len(), 2);
        assert_eq!(m.get_chunk("x").unwrap().unwrap().refcount, 3);
        assert_eq!(m.get_chunk("y").unwrap().unwrap().refcount, 3);
        assert_eq!(m.delete_versions_of("/ab").unwrap(), 2);
        assert_eq!(m.get_chunk("x").unwrap().unwrap().refcount, 0);
        assert_eq!(m.get_chunk("y").unwrap().unwrap().refcount, 2);
    }

    #[test]
    fn versions_keep_chunks_alive() {
        let mut m = MetadataStore::open_in_memory().unwrap();
        for h in ["h1", "h2", "h3"] {
            m.add_chunk(h, &format!("r{h}"), &format!("ref{h}"), 10, 10).unwrap();
        }
        let refc = |m: &MetadataStore, h: &str| m.get_chunk(h).unwrap().unwrap().refcount;
        m.commit_file("/d/a.txt", 10, "s1", &["h1".into()]).unwrap();
        m.commit_file("/d/a.txt", 10, "s1", &["h1".into()]).unwrap(); // mesmo conteúdo: sem versão
        assert!(m.list_versions("/d/a.txt").unwrap().is_empty());
        m.commit_file("/D/A.TXT", 20, "s2", &["h2".into(), "h2".into()]).unwrap();
        m.commit_file("/d/a.txt", 10, "s3", &["h3".into()]).unwrap();
        let v = m.list_versions("/d/a.txt").unwrap();
        assert_eq!(v.iter().map(|v| v.sha256.as_str()).collect::<Vec<_>>(), ["s2", "s1"]);
        assert!(!v[0].deleted);
        assert_eq!((refc(&m, "h1"), refc(&m, "h2"), refc(&m, "h3")), (1, 2, 1));
        assert!(m.orphan_chunks().unwrap().is_empty());
        let st = m.stats().unwrap();
        assert_eq!((st.files, st.versions, st.version_bytes), (1, 2, 30));

        // Restaurar a versão mais antiga: o conteúdo atual vira versão.
        let old = v[1].id;
        let e = m.restore_version(old, None).unwrap();
        assert_eq!(e.sha256, "s1");
        assert_eq!(m.version_chunks(old).unwrap().len(), 1);
        assert_eq!(m.list_versions("/d/a.txt").unwrap().len(), 3);
        // Também dá para restaurar como outro arquivo.
        m.restore_version(old, Some("/d/a (antigo).txt")).unwrap();
        assert_eq!(refc(&m, "h1"), 3);

        // Apagado: vai para a "lixeira" e pode voltar.
        m.delete_file("/d/a.txt").unwrap();
        let del = m.list_deleted("/d").unwrap();
        assert_eq!(del.len(), 1);
        assert!(del[0].deleted && del[0].sha256 == "s1");
        assert!(m.list_deleted("/outra").unwrap().is_empty());
        m.restore_version(del[0].id, None).unwrap();
        assert!(m.list_deleted("/").unwrap().is_empty());

        // O histórico acompanha a pasta renomeada.
        m.rename("/d", "/e", false).unwrap();
        assert!(m.list_versions("/d/a.txt").unwrap().is_empty());
        assert_eq!(m.list_versions("/e/a.txt").unwrap().len(), 4);

        // Retenção: só as 2 mais novas; o resto libera os blocos.
        let removed = m.set_version_policy(VersionPolicy { keep: 2, max_days: 0 }).unwrap();
        assert_eq!(removed, 2);
        let kept: Vec<_> = m.list_versions("/e/a.txt").unwrap().into_iter().map(|v| v.sha256).collect();
        assert_eq!(kept.len(), 2);
        // Versões são apagadas uma a uma ou por caminho.
        let id = m.list_versions("/e/a.txt").unwrap()[0].id;
        assert!(m.delete_version(id).unwrap());
        assert!(!m.delete_version(id).unwrap());
        assert_eq!(m.delete_versions_of("/e/a.txt").unwrap(), 1);
        m.delete_file("/e/a.txt").unwrap();
        assert_eq!(m.stats().unwrap().versions, 1);
        // Desligar o versionamento apaga o histórico que sobrou.
        assert_eq!(m.set_version_policy(VersionPolicy { keep: 0, max_days: 0 }).unwrap(), 1);
        m.delete_file("/e/a (antigo).txt").unwrap();
        assert!(m.list_deleted("/").unwrap().is_empty());
        let mut orphans: Vec<_> = m.orphan_chunks().unwrap().into_iter().map(|c| c.hash).collect();
        orphans.sort();
        assert_eq!(orphans, ["h1", "h2", "h3"]);
    }

    #[test]
    fn commit_unknown_chunk_fails() {
        let mut m = MetadataStore::open_in_memory().unwrap();
        assert!(m.commit_file("/a", 1, "x", &["nope".to_string()]).is_err());
        assert!(m.get_file("/a").unwrap().is_none());
    }

    #[test]
    fn list_prefix_does_not_match_siblings() {
        let mut m = MetadataStore::open_in_memory().unwrap();
        m.commit_file("/docs/a.txt", 0, "e", &[]).unwrap();
        m.commit_file("/docs2/b.txt", 0, "e", &[]).unwrap();
        let l: Vec<_> = m.list_files("/docs").unwrap().into_iter().map(|f| f.path).collect();
        assert_eq!(l, vec!["/docs/a.txt"]);
    }

    #[test]
    fn directories() {
        let mut m = MetadataStore::open_in_memory().unwrap();
        m.commit_file("/a/b/c.txt", 0, "e", &[]).unwrap();
        m.commit_file("/a/x.txt", 0, "e", &[]).unwrap();
        m.mkdir("/a/empty").unwrap();
        m.mkdir("/z").unwrap();
        assert_eq!(names(&m.list_dir("/").unwrap()), ["a/", "z/"]);
        assert_eq!(names(&m.list_dir("/a").unwrap()), ["b/", "empty/", "x.txt"]);
        assert_eq!(names(&m.list_dir("/A/B").unwrap()), ["c.txt"]); // sem diferenciar caixa
        assert!(m.lookup("/a/b").unwrap().unwrap().is_dir());
        assert!(matches!(m.lookup("/A/X.TXT").unwrap(), Some(Node::File(_))));
        assert!(matches!(m.rmdir("/a"), Err(Error::DirectoryNotEmpty(_))));
        m.rmdir("/a/empty").unwrap();
        assert!(m.lookup("/a/empty").unwrap().is_none());
        // arquivo não pode virar pasta e vice-versa
        assert!(m.mkdir("/a/x.txt/sub").is_err());
        assert!(m.commit_file("/a/b", 0, "e", &[]).is_err());
        assert!(matches!(m.list_dir("/a/x.txt"), Err(Error::NotADirectory(_))));
    }

    #[test]
    fn rename_files_and_dirs() {
        let mut m = MetadataStore::open_in_memory().unwrap();
        m.commit_file("/a/b/c.txt", 1, "c", &[]).unwrap();
        m.commit_file("/a/d.txt", 1, "d", &[]).unwrap();
        m.commit_file("/other.txt", 1, "o", &[]).unwrap();

        m.rename("/a", "/new/place", false).unwrap();
        assert!(m.lookup("/a").unwrap().is_none());
        assert_eq!(m.get_file("/new/place/b/c.txt").unwrap().unwrap().sha256, "c");
        assert!(m.lookup("/new/place/b").unwrap().unwrap().is_dir());

        assert!(matches!(m.rename("/other.txt", "/new/place/d.txt", false), Err(Error::AlreadyExists(_))));
        m.rename("/other.txt", "/new/place/d.txt", true).unwrap();
        assert_eq!(m.get_file("/new/place/d.txt").unwrap().unwrap().sha256, "o");

        assert!(m.rename("/new", "/new/place/inside", false).is_err());
        m.rename("/new/place/d.txt", "/new/place/D.TXT", false).unwrap(); // muda só a caixa
        assert_eq!(m.list_dir("/new/place").unwrap()[1].name(), "D.TXT");
    }

    #[test]
    fn pending_queue() {
        let m = MetadataStore::open_in_memory().unwrap();
        m.add_pending("s1", "/a").unwrap();
        m.add_pending("s2", "/b").unwrap();
        m.update_pending_path("s1", "/c").unwrap();
        m.remove_pending("s2").unwrap();
        let p = m.list_pending().unwrap();
        assert_eq!((p.len(), p[0].path.as_str()), (1, "/c"));
    }
}
