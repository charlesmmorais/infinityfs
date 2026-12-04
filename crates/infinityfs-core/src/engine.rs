//! Motor de armazenamento: junta metadados, codec e backend.

use std::path::Path;

use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::backend::StorageBackend;
use crate::codec::{sha256_hex, ChunkCodec};
use crate::keys::{random_salt, MasterKey};
use crate::metadata::{FileEntry, MetadataStore, Stats};
use crate::{Error, Result};

/// Versão do formato do repositório gravada nos metadados.
pub const FORMAT_VERSION: &str = "1";
/// Tamanho padrão de bloco: 32 MiB (bem abaixo do limite de 2 GB do Telegram
/// e pequeno o bastante para não pesar na memória).
pub const DEFAULT_CHUNK_SIZE: usize = 32 * 1024 * 1024;
/// Folga para cabeçalho, nonce e tag GCM.
const CHUNK_OVERHEAD: u64 = 64;

const META_FORMAT: &str = "format_version";
const META_BACKEND: &str = "backend";
const META_CHUNK_SIZE: &str = "chunk_size";
const META_COMPRESSION: &str = "compression_level";
const META_SALT: &str = "kdf_salt";
const META_VERIFIER: &str = "key_verifier";

#[derive(Debug, Clone)]
pub struct EngineOptions {
    pub chunk_size: usize,
    /// Nível do zstd (1–22); `None` desativa a compressão.
    pub compression_level: Option<i32>,
}

impl Default for EngineOptions {
    fn default() -> Self {
        Self { chunk_size: DEFAULT_CHUNK_SIZE, compression_level: Some(3) }
    }
}

#[derive(Debug, Default)]
pub struct VerifyReport {
    pub files_checked: u64,
    pub chunks_checked: u64,
    pub bytes_checked: u64,
    /// (caminho, descrição do problema)
    pub failures: Vec<(String, String)>,
}

impl VerifyReport {
    pub fn ok(&self) -> bool {
        self.failures.is_empty()
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct PutStats {
    pub chunks: u64,
    /// Blocos que já existiam e não precisaram ser enviados.
    pub deduplicated: u64,
    pub uploaded_bytes: u64,
}

pub struct Engine {
    meta: MetadataStore,
    backend: Box<dyn StorageBackend>,
    codec: ChunkCodec,
    chunk_size: usize,
}

impl Engine {
    /// Cria um repositório novo. `passphrase = None` desativa a criptografia.
    pub fn init(
        meta: MetadataStore,
        backend: Box<dyn StorageBackend>,
        passphrase: Option<&str>,
        opts: EngineOptions,
    ) -> Result<Self> {
        if meta.get_meta(META_FORMAT)?.is_some() {
            return Err(Error::AlreadyExists("repositório já inicializado".into()));
        }
        if opts.chunk_size == 0 || opts.chunk_size as u64 + CHUNK_OVERHEAD > backend.max_object_size() {
            return Err(Error::Config(format!(
                "tamanho de bloco {} inválido para o backend {} (máx. {})",
                opts.chunk_size,
                backend.name(),
                backend.max_object_size().saturating_sub(CHUNK_OVERHEAD)
            )));
        }

        let key = match passphrase {
            Some(p) => {
                let salt = random_salt();
                let key = MasterKey::derive(p, &salt)?;
                meta.set_meta(META_SALT, salt)?;
                meta.set_meta(META_VERIFIER, key.make_verifier())?;
                Some(key)
            }
            None => None,
        };
        meta.set_meta(META_BACKEND, backend.name())?;
        meta.set_meta(META_CHUNK_SIZE, opts.chunk_size.to_string())?;
        meta.set_meta(
            META_COMPRESSION,
            opts.compression_level.map(|l| l.to_string()).unwrap_or_else(|| "off".into()),
        )?;
        meta.set_meta(META_FORMAT, FORMAT_VERSION)?;

        let codec = ChunkCodec::new(key.as_ref(), opts.compression_level);
        Ok(Self { meta, backend, codec, chunk_size: opts.chunk_size })
    }

    /// Abre um repositório existente, conferindo a senha.
    pub fn open(meta: MetadataStore, backend: Box<dyn StorageBackend>, passphrase: Option<&str>) -> Result<Self> {
        match meta.get_meta_str(META_FORMAT)?.as_deref() {
            Some(FORMAT_VERSION) => {}
            Some(v) => return Err(Error::Config(format!("versão de formato não suportada: {v}"))),
            None => return Err(Error::Config("repositório não inicializado (use `init`)".into())),
        }
        let chunk_size: usize = meta
            .get_meta_str(META_CHUNK_SIZE)?
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| Error::Config("chunk_size ausente".into()))?;
        let compression_level = match meta.get_meta_str(META_COMPRESSION)?.as_deref() {
            None | Some("off") => None,
            Some(l) => Some(l.parse().map_err(|_| Error::Config("compression_level inválido".into()))?),
        };

        let key = match (meta.get_meta(META_SALT)?, meta.get_meta(META_VERIFIER)?) {
            (Some(salt), Some(verifier)) => {
                let p = passphrase.ok_or(Error::WrongPassphrase)?;
                let key = MasterKey::derive(p, &salt)?;
                key.check_verifier(&verifier)?;
                Some(key)
            }
            _ => None,
        };

        let codec = ChunkCodec::new(key.as_ref(), compression_level);
        Ok(Self { meta, backend, codec, chunk_size })
    }

    /// Diz se um repositório já existente usa criptografia (sem precisar da senha).
    pub fn is_encrypted(meta: &MetadataStore) -> Result<bool> {
        Ok(meta.get_meta(META_SALT)?.is_some())
    }

    pub fn encrypted(&self) -> bool {
        self.codec.encrypted()
    }

    pub fn chunk_size(&self) -> usize {
        self.chunk_size
    }

    pub fn backend_name(&self) -> &str {
        self.backend.name()
    }

    pub fn metadata(&self) -> &MetadataStore {
        &self.meta
    }

    // ---- escrita --------------------------------------------------------------

    pub async fn put_file(&mut self, local: &Path, vpath: &str) -> Result<(FileEntry, PutStats)> {
        let f = tokio::fs::File::open(local).await?;
        self.put_reader(f, vpath).await
    }

    pub async fn put_bytes(&mut self, data: &[u8], vpath: &str) -> Result<(FileEntry, PutStats)> {
        self.put_reader(data, vpath).await
    }

    /// Lê `reader` em blocos, envia os que ainda não existem e grava o arquivo.
    pub async fn put_reader<R: AsyncRead + Unpin>(&mut self, mut reader: R, vpath: &str) -> Result<(FileEntry, PutStats)> {
        let mut file_hash = Sha256::new();
        let mut hashes = Vec::new();
        let mut total: u64 = 0;
        let mut stats = PutStats::default();
        let mut buf = vec![0u8; self.chunk_size];

        loop {
            let n = read_full(&mut reader, &mut buf).await?;
            if n == 0 {
                break;
            }
            let chunk = &buf[..n];
            file_hash.update(chunk);
            total += n as u64;
            stats.chunks += 1;

            let hash = sha256_hex(chunk);
            if self.meta.get_chunk(&hash)?.is_some() {
                stats.deduplicated += 1;
            } else {
                let remote_id = self.codec.chunk_id(&hash);
                let blob = self.codec.encode(chunk, &remote_id)?;
                let stored = blob.len() as u64;
                let reference = self.backend.put(&remote_id, blob).await?;
                self.meta.add_chunk(&hash, &remote_id, &reference, n as u64, stored)?;
                stats.uploaded_bytes += stored;
            }
            hashes.push(hash);

            if n < buf.len() {
                break; // fim do arquivo
            }
        }

        let sha = hex::encode(file_hash.finalize());
        let entry = self.meta.commit_file(vpath, total, &sha, &hashes)?;
        Ok((entry, stats))
    }

    // ---- leitura --------------------------------------------------------------

    /// Restaura um arquivo para o disco. Escreve num arquivo temporário e só
    /// o renomeia no final, depois de conferir o hash completo.
    pub async fn get_file(&self, vpath: &str, dest: &Path) -> Result<FileEntry> {
        let tmp = dest.with_extension(match dest.extension() {
            Some(e) => format!("{}.ifs-partial", e.to_string_lossy()),
            None => "ifs-partial".into(),
        });
        let result = async {
            let mut out = tokio::fs::File::create(&tmp).await?;
            let entry = self.get_writer(vpath, &mut out).await?;
            out.sync_all().await?;
            drop(out);
            tokio::fs::rename(&tmp, dest).await?;
            Ok(entry)
        }
        .await;
        if result.is_err() {
            let _ = tokio::fs::remove_file(&tmp).await;
        }
        result
    }

    pub async fn get_bytes(&self, vpath: &str) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        self.get_writer(vpath, &mut out).await?;
        Ok(out)
    }

    pub async fn get_writer<W: AsyncWrite + Unpin>(&self, vpath: &str, writer: &mut W) -> Result<FileEntry> {
        let entry = self.meta.get_file(vpath)?.ok_or_else(|| Error::NotFound(vpath.to_owned()))?;
        let mut file_hash = Sha256::new();
        for chunk in self.meta.file_chunks(entry.id)? {
            let data = self.fetch_chunk(&chunk.hash, &chunk.remote_id, &chunk.backend_ref, chunk.size).await?;
            file_hash.update(&data);
            writer.write_all(&data).await?;
        }
        writer.flush().await?;
        if hex::encode(file_hash.finalize()) != entry.sha256 {
            return Err(Error::Integrity(format!("hash final de {} não confere", entry.path)));
        }
        Ok(entry)
    }

    async fn fetch_chunk(&self, hash: &str, remote_id: &str, reference: &String, size: u64) -> Result<Vec<u8>> {
        let blob = self.backend.get(reference).await?;
        let data = self.codec.decode(&blob, remote_id, size as usize)?;
        if data.len() as u64 != size || sha256_hex(&data) != hash {
            return Err(Error::Integrity(format!("bloco {hash} corrompido")));
        }
        Ok(data)
    }

    // ---- gerenciamento ---------------------------------------------------------

    pub fn list(&self, prefix: &str) -> Result<Vec<FileEntry>> {
        self.meta.list_files(prefix)
    }

    pub fn stat(&self, vpath: &str) -> Result<FileEntry> {
        self.meta.get_file(vpath)?.ok_or_else(|| Error::NotFound(vpath.to_owned()))
    }

    /// Remove o arquivo do índice. Os blocos só são apagados do backend pelo [`gc`](Self::gc).
    pub fn delete(&mut self, vpath: &str) -> Result<()> {
        if self.meta.delete_file(vpath)? {
            Ok(())
        } else {
            Err(Error::NotFound(vpath.to_owned()))
        }
    }

    pub fn rename(&mut self, src: &str, dst: &str) -> Result<()> {
        self.meta.move_file(src, dst)
    }

    pub fn stats(&self) -> Result<Stats> {
        self.meta.stats()
    }

    /// Apaga do backend os blocos que nenhum arquivo referencia mais.
    /// Devolve (blocos removidos, bytes liberados no backend).
    pub async fn gc(&mut self) -> Result<(u64, u64)> {
        let mut removed = 0;
        let mut freed = 0;
        for c in self.meta.orphan_chunks()? {
            self.backend.delete(&c.backend_ref).await?;
            self.meta.remove_chunk(&c.hash)?;
            removed += 1;
            freed += c.stored_size;
        }
        Ok((removed, freed))
    }

    /// Baixa e confere todos os blocos dos arquivos sob `prefix`.
    pub async fn verify(&self, prefix: &str) -> Result<VerifyReport> {
        let mut report = VerifyReport::default();
        for f in self.meta.list_files(prefix)? {
            report.files_checked += 1;
            let mut file_hash = Sha256::new();
            let mut failed = false;
            for c in self.meta.file_chunks(f.id)? {
                match self.fetch_chunk(&c.hash, &c.remote_id, &c.backend_ref, c.size).await {
                    Ok(data) => {
                        report.chunks_checked += 1;
                        report.bytes_checked += data.len() as u64;
                        file_hash.update(&data);
                    }
                    Err(e) => {
                        report.failures.push((f.path.clone(), e.to_string()));
                        failed = true;
                        break;
                    }
                }
            }
            if !failed && hex::encode(file_hash.finalize()) != f.sha256 {
                report.failures.push((f.path.clone(), "hash do arquivo não confere".into()));
            }
        }
        Ok(report)
    }
}

/// Lê até encher `buf` ou chegar ao fim do fluxo.
async fn read_full<R: AsyncRead + Unpin>(r: &mut R, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = r.read(&mut buf[filled..]).await?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}
