//! Banco de metadados local (SQLite).
//!
//! * `chunks`      — blocos únicos, endereçados pelo SHA-256 do conteúdo
//!                   (deduplicação), com contador de referências.
//! * `files`       — arquivos lógicos (caminho virtual → tamanho, hash, datas).
//! * `file_chunks` — sequência de blocos de cada arquivo.
//! * `meta`        — configuração do repositório (backend, sal, verificador…).

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::{Error, Result};

const SCHEMA: &str = r#"
PRAGMA foreign_keys = ON;
PRAGMA journal_mode = WAL;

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
    path     TEXT NOT NULL UNIQUE,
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
"#;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkEntry {
    pub hash: String,
    pub remote_id: String,
    pub backend_ref: String,
    pub size: u64,
    pub stored_size: u64,
    pub refcount: i64,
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
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Normaliza um caminho virtual para a forma `/a/b/c`.
pub fn normalize_path(path: &str) -> Result<String> {
    let mut parts = Vec::new();
    for p in path.split(['/', '\\']) {
        match p {
            "" | "." => {}
            ".." => return Err(Error::InvalidPath(format!("'..' não é permitido: {path}"))),
            p => parts.push(p),
        }
    }
    Ok(format!("/{}", parts.join("/")))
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
        let conn = Connection::open(path)?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    // ---- meta ---------------------------------------------------------------

    pub fn get_meta(&self, key: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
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

    // ---- chunks -------------------------------------------------------------

    pub fn get_chunk(&self, hash: &str) -> Result<Option<ChunkEntry>> {
        Ok(self
            .conn
            .query_row("SELECT * FROM chunks WHERE hash = ?1", [hash], chunk_from_row)
            .optional()?)
    }

    /// Registra um bloco recém-enviado, com refcount 0. Ele só passa a ser
    /// referenciado quando o arquivo é confirmado em [`commit_file`]; se o
    /// envio for interrompido antes disso, o bloco vira órfão e o `gc` o remove.
    pub fn add_chunk(&self, hash: &str, remote_id: &str, backend_ref: &str, size: u64, stored_size: u64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO chunks(hash, remote_id, backend_ref, size, stored_size, refcount) \
             VALUES(?1, ?2, ?3, ?4, ?5, 0)",
            params![hash, remote_id, backend_ref, size as i64, stored_size as i64],
        )?;
        Ok(())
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

    /// Lista os arquivos sob `prefix` (o próprio caminho e seus descendentes).
    pub fn list_files(&self, prefix: &str) -> Result<Vec<FileEntry>> {
        let prefix = normalize_path(prefix)?;
        let mut stmt;
        let rows = if prefix == "/" {
            stmt = self.conn.prepare("SELECT * FROM files ORDER BY path")?;
            stmt.query_map([], file_from_row)?
        } else {
            let like = format!("{}/%", prefix.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
            stmt = self.conn.prepare(
                "SELECT * FROM files WHERE path = ?1 OR path LIKE ?2 ESCAPE '\\' ORDER BY path",
            )?;
            stmt.query_map(params![prefix, like], file_from_row)?
        };
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn file_chunks(&self, file_id: i64) -> Result<Vec<ChunkEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.* FROM file_chunks fc JOIN chunks c ON c.hash = fc.chunk_hash \
             WHERE fc.file_id = ?1 ORDER BY fc.idx",
        )?;
        let rows = stmt.query_map([file_id], chunk_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Grava (ou substitui) um arquivo atomicamente, ajustando os refcounts.
    pub fn commit_file(&mut self, path: &str, size: u64, sha256: &str, chunk_hashes: &[String]) -> Result<FileEntry> {
        let path = normalize_path(path)?;
        let ts = now();
        let tx = self.conn.transaction()?;

        let old: Option<(i64, i64)> = tx
            .query_row("SELECT id, created FROM files WHERE path = ?1", [&path], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let created = match old {
            Some((id, created)) => {
                release_file(&tx, id)?;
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
                inc.execute([h])?;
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
                release_file(&tx, id)?;
                true
            }
            None => false,
        };
        tx.commit()?;
        Ok(found)
    }

    pub fn move_file(&mut self, src: &str, dst: &str) -> Result<()> {
        let (src, dst) = (normalize_path(src)?, normalize_path(dst)?);
        let tx = self.conn.transaction()?;
        let exists: Option<i64> = tx.query_row("SELECT 1 FROM files WHERE path = ?1", [&dst], |r| r.get(0)).optional()?;
        if exists.is_some() {
            return Err(Error::AlreadyExists(dst));
        }
        let n = tx.execute("UPDATE files SET path = ?1, modified = ?2 WHERE path = ?3", params![dst, now(), src])?;
        if n == 0 {
            return Err(Error::NotFound(src));
        }
        tx.commit()?;
        Ok(())
    }

    pub fn stats(&self) -> Result<Stats> {
        let (files, logical): (i64, i64) =
            self.conn.query_row("SELECT COUNT(*), COALESCE(SUM(size), 0) FROM files", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let (chunks, unique, stored): (i64, i64, i64) = self.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(size), 0), COALESCE(SUM(stored_size), 0) FROM chunks",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        Ok(Stats {
            files: files as u64,
            logical_bytes: logical as u64,
            chunks: chunks as u64,
            unique_bytes: unique as u64,
            stored_bytes: stored as u64,
        })
    }
}

/// Remove um arquivo e decrementa o refcount de cada ocorrência de bloco
/// (um mesmo bloco pode aparecer várias vezes no mesmo arquivo).
fn release_file(conn: &Connection, file_id: i64) -> Result<()> {
    conn.execute(
        "UPDATE chunks SET refcount = refcount - \
           (SELECT COUNT(*) FROM file_chunks fc WHERE fc.file_id = ?1 AND fc.chunk_hash = chunks.hash) \
         WHERE hash IN (SELECT chunk_hash FROM file_chunks WHERE file_id = ?1)",
        [file_id],
    )?;
    conn.execute("DELETE FROM file_chunks WHERE file_id = ?1", [file_id])?;
    conn.execute("DELETE FROM files WHERE id = ?1", [file_id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize() {
        assert_eq!(normalize_path("a/b").unwrap(), "/a/b");
        assert_eq!(normalize_path("\\a\\.\\b\\").unwrap(), "/a/b");
        assert_eq!(normalize_path("").unwrap(), "/");
        assert!(normalize_path("/a/../b").is_err());
    }

    #[test]
    fn refcount_with_repeated_chunks() {
        let mut m = MetadataStore::open_in_memory().unwrap();
        m.add_chunk("h1", "r1", "ref1", 10, 10).unwrap();
        m.add_chunk("h2", "r2", "ref2", 10, 10).unwrap();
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
    fn list_prefix_does_not_match_siblings() {
        let mut m = MetadataStore::open_in_memory().unwrap();
        m.commit_file("/docs/a.txt", 0, "e", &[]).unwrap();
        m.commit_file("/docs2/b.txt", 0, "e", &[]).unwrap();
        let l: Vec<_> = m.list_files("/docs").unwrap().into_iter().map(|f| f.path).collect();
        assert_eq!(l, vec!["/docs/a.txt"]);
    }

    #[test]
    fn move_keeps_content() {
        let mut m = MetadataStore::open_in_memory().unwrap();
        m.commit_file("/a", 1, "s", &[]).unwrap();
        m.move_file("/a", "/b").unwrap();
        assert!(m.get_file("/a").unwrap().is_none());
        assert_eq!(m.get_file("/b").unwrap().unwrap().sha256, "s");
        m.commit_file("/c", 1, "s", &[]).unwrap();
        assert!(matches!(m.move_file("/b", "/c"), Err(Error::AlreadyExists(_))));
    }
}
