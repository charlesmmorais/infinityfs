//! Motor de armazenamento: junta metadados, codec, cache e backend.
//!
//! Todos os métodos recebem `&self`: o motor pode ser compartilhado entre
//! threads (`Arc<Engine>`), o que a unidade virtual precisa. O banco SQLite
//! fica atrás de um `Mutex`, que nunca é mantido durante E/S de rede.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::sync::{OnceCell, Semaphore};

use crate::activity::{Activity, TransferKind};
use crate::backend::StorageBackend;
use crate::cache::ChunkCache;
use crate::chunker::{Chunker, Splitter, FASTCDC_MIN_CHUNK_SIZE};
use crate::codec::{sha256_hex, ChunkCodec};
use crate::disk_cache::DiskCache;
use crate::keys::{random_salt, MasterKey};
use crate::metadata::{ChunkEntry, FileEntry, MetadataStore, Stats, VersionEntry, VersionPolicy};
use crate::{Error, Result};

/// Versão do formato do repositório gravada nos metadados.
pub const FORMAT_VERSION: &str = "1";
/// Tamanho padrão de bloco: 32 MiB (bem abaixo do limite de 2 GB do Telegram
/// e pequeno o bastante para não pesar na memória). No FastCDC, é o tamanho
/// máximo; a média fica em torno de um quarto disso.
pub const DEFAULT_CHUNK_SIZE: usize = 32 * 1024 * 1024;
/// Cache padrão de blocos decifrados em memória.
pub const DEFAULT_CACHE_BYTES: usize = 256 * 1024 * 1024;
/// Downloads de pré-busca simultâneos, por padrão.
pub const DEFAULT_PREFETCH_PARALLEL: usize = 2;
/// Folga para cabeçalho, nonce e tag GCM.
const CHUNK_OVERHEAD: u64 = 64;

pub(crate) const META_FORMAT: &str = "format_version";
const META_BACKEND: &str = "backend";
pub(crate) const META_CHUNK_SIZE: &str = "chunk_size";
/// Como o conteúdo é dividido em blocos. Ausente nos repositórios criados
/// antes do FastCDC, que continuam com blocos fixos.
pub(crate) const META_CHUNKER: &str = "chunker";
pub(crate) const META_COMPRESSION: &str = "compression_level";
pub(crate) const META_SALT: &str = "kdf_salt";
pub(crate) const META_VERIFIER: &str = "key_verifier";

#[derive(Debug, Clone)]
pub struct EngineOptions {
    /// Tamanho do bloco (no FastCDC, o máximo).
    pub chunk_size: usize,
    pub chunker: Chunker,
    /// Nível do zstd (1–22); `None` desativa a compressão.
    pub compression_level: Option<i32>,
}

impl Default for EngineOptions {
    fn default() -> Self {
        Self { chunk_size: DEFAULT_CHUNK_SIZE, chunker: Chunker::FastCdc, compression_level: Some(3) }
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

/// Resultado do envio dos blocos de um conteúdo, ainda não associado a um caminho.
#[derive(Debug, Clone)]
pub struct Upload {
    pub size: u64,
    pub sha256: String,
    pub chunk_hashes: Vec<String>,
    pub stats: PutStats,
}

/// Mapa de blocos de um arquivo, com o deslocamento de cada um, para leitura
/// em posições arbitrárias.
#[derive(Debug, Clone)]
pub struct ChunkMap {
    chunks: Vec<ChunkEntry>,
    /// `offsets[i]` = posição do primeiro byte do bloco `i` no arquivo.
    offsets: Vec<u64>,
    size: u64,
}

impl ChunkMap {
    pub fn new(chunks: Vec<ChunkEntry>) -> Self {
        let mut offsets = Vec::with_capacity(chunks.len());
        let mut pos = 0;
        for c in &chunks {
            offsets.push(pos);
            pos += c.size;
        }
        Self { chunks, offsets, size: pos }
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    /// Índice do bloco que contém o byte `offset`.
    pub fn locate(&self, offset: u64) -> Option<usize> {
        if offset >= self.size {
            return None;
        }
        Some(match self.offsets.binary_search(&offset) {
            Ok(i) => i,
            Err(i) => i - 1,
        })
    }
}

/// Download de um bloco que pode estar em andamento.
type InflightChunk = OnceCell<Arc<Vec<u8>>>;

pub struct Engine {
    meta: Mutex<MetadataStore>,
    pub(crate) backend: Box<dyn StorageBackend>,
    pub(crate) codec: ChunkCodec,
    pub(crate) chunk_size: usize,
    chunker: Chunker,
    cache: ChunkCache,
    disk: Option<DiskCache>,
    /// Downloads em andamento, por hash: leituras e pré-buscas do mesmo bloco
    /// esperam o mesmo download em vez de baixá-lo duas vezes.
    inflight: Mutex<HashMap<String, Arc<InflightChunk>>>,
    prefetch_slots: Arc<Semaphore>,
    activity: Arc<Activity>,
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
        if opts.chunker == Chunker::FastCdc && opts.chunk_size < FASTCDC_MIN_CHUNK_SIZE {
            return Err(Error::Config(format!(
                "tamanho de bloco {} pequeno demais para o FastCDC (mín. {FASTCDC_MIN_CHUNK_SIZE})",
                opts.chunk_size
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
        meta.set_meta(META_CHUNKER, opts.chunker.as_str())?;
        meta.set_meta(
            META_COMPRESSION,
            opts.compression_level.map(|l| l.to_string()).unwrap_or_else(|| "off".into()),
        )?;
        meta.set_meta(META_FORMAT, FORMAT_VERSION)?;

        let codec = ChunkCodec::new(key.as_ref(), opts.compression_level);
        Ok(Self::assemble(meta, backend, codec, opts.chunk_size, opts.chunker))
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
        let chunker = match meta.get_meta_str(META_CHUNKER)? {
            Some(c) => c.parse()?,
            None => Chunker::Fixed,
        };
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
        Ok(Self::assemble(meta, backend, codec, chunk_size, chunker))
    }

    /// Confere a senha de um repositório cifrado sem abri-lo (não conecta ao
    /// backend). Em repositórios sem criptografia, qualquer senha serve.
    pub fn check_passphrase(meta: &MetadataStore, passphrase: &str) -> Result<()> {
        if let (Some(salt), Some(verifier)) = (meta.get_meta(META_SALT)?, meta.get_meta(META_VERIFIER)?) {
            MasterKey::derive(passphrase, &salt)?.check_verifier(&verifier)?;
        }
        Ok(())
    }

    fn assemble(
        meta: MetadataStore,
        backend: Box<dyn StorageBackend>,
        codec: ChunkCodec,
        chunk_size: usize,
        chunker: Chunker,
    ) -> Self {
        Self {
            meta: Mutex::new(meta),
            backend,
            codec,
            chunk_size,
            chunker,
            cache: ChunkCache::new(DEFAULT_CACHE_BYTES),
            disk: None,
            inflight: Mutex::new(HashMap::new()),
            prefetch_slots: Arc::new(Semaphore::new(DEFAULT_PREFETCH_PARALLEL)),
            activity: Activity::new(),
        }
    }

    /// Transferências em andamento, contadores e registro de eventos.
    pub fn activity(&self) -> &Arc<Activity> {
        &self.activity
    }

    /// Liga o cache em disco (blocos cifrados, como vieram do backend).
    pub fn with_disk_cache(mut self, cache: DiskCache) -> Self {
        self.disk = Some(cache);
        self
    }

    pub fn disk_cache(&self) -> Option<&DiskCache> {
        self.disk.as_ref()
    }

    /// Quantos blocos a pré-busca pode baixar ao mesmo tempo (mínimo 1).
    pub fn with_prefetch_parallel(mut self, n: usize) -> Self {
        self.prefetch_slots = Arc::new(Semaphore::new(n.max(1)));
        self
    }

    /// Ajusta o tamanho do cache de blocos em memória (0 desativa).
    pub fn with_cache_bytes(mut self, bytes: usize) -> Self {
        self.cache = ChunkCache::new(bytes);
        self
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

    /// Como o conteúdo novo é dividido em blocos.
    pub fn chunker(&self) -> Chunker {
        self.chunker
    }

    pub fn backend_name(&self) -> &str {
        self.backend.name()
    }

    /// Acesso direto ao banco de metadados. Não mantenha o guard durante E/S.
    pub fn meta(&self) -> MutexGuard<'_, MetadataStore> {
        self.meta.lock().unwrap_or_else(|p| p.into_inner())
    }

    // ---- escrita --------------------------------------------------------------

    pub async fn put_file(&self, local: &Path, vpath: &str) -> Result<(FileEntry, PutStats)> {
        let f = tokio::fs::File::open(local).await?;
        self.put_reader(f, vpath).await
    }

    pub async fn put_bytes(&self, data: &[u8], vpath: &str) -> Result<(FileEntry, PutStats)> {
        self.put_reader(data, vpath).await
    }

    pub async fn put_reader<R: AsyncRead + Unpin>(&self, reader: R, vpath: &str) -> Result<(FileEntry, PutStats)> {
        let up = self.upload_tracked(reader, vpath, 0).await?;
        let entry = self.commit(vpath, &up)?;
        Ok((entry, up.stats))
    }

    /// Divide `reader` em blocos e envia os que ainda não existem no backend.
    /// O conteúdo só aparece no índice depois de [`commit`](Self::commit).
    pub async fn upload<R: AsyncRead + Unpin>(&self, reader: R) -> Result<Upload> {
        self.upload_tracked(reader, "(envio)", 0).await
    }

    /// Como [`upload`](Self::upload), aparecendo no monitor de atividade com
    /// o nome `label` e o tamanho `total` (0 se desconhecido).
    pub async fn upload_tracked<R: AsyncRead + Unpin>(&self, mut reader: R, label: &str, total: u64) -> Result<Upload> {
        let progress = self.activity.start(TransferKind::Upload, label, total);
        let mut file_hash = Sha256::new();
        let mut hashes = Vec::new();
        let mut total: u64 = 0;
        let mut stats = PutStats::default();
        let mut splitter = Splitter::new(self.chunker, self.chunk_size);

        while let Some(chunk) = splitter.next(&mut reader).await? {
            let n = chunk.len();
            file_hash.update(chunk);
            total += n as u64;
            stats.chunks += 1;

            let hash = sha256_hex(chunk);
            let exists = self.meta().get_chunk(&hash)?.is_some();
            if exists {
                stats.deduplicated += 1;
                self.activity.deduplicated_chunk();
            } else {
                let remote_id = self.codec.chunk_id(&hash);
                let blob = self.codec.encode(chunk, &remote_id)?;
                let stored = blob.len() as u64;
                let reference = self.backend.put(&remote_id, blob).await?;
                let inserted = self.meta().add_chunk(&hash, &remote_id, &reference, n as u64, stored)?;
                if inserted {
                    stats.uploaded_bytes += stored;
                    self.activity.uploaded_chunk(stored);
                } else if reference != remote_id {
                    // Outro envio concorrente registrou o mesmo bloco: descarta a cópia.
                    // (Se o backend usa o próprio nome como referência, é o mesmo objeto.)
                    let _ = self.backend.delete(&reference).await;
                    stats.deduplicated += 1;
                }
            }
            hashes.push(hash);
            progress.advance(n as u64);
        }

        Ok(Upload { size: total, sha256: hex::encode(file_hash.finalize()), chunk_hashes: hashes, stats })
    }

    /// Associa um conteúdo enviado a um caminho (substituindo o anterior).
    pub fn commit(&self, vpath: &str, up: &Upload) -> Result<FileEntry> {
        self.meta().commit_file(vpath, up.size, &up.sha256, &up.chunk_hashes)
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
        let (entry, chunks) = {
            let meta = self.meta();
            let entry = meta.get_file(vpath)?.ok_or_else(|| Error::NotFound(vpath.to_owned()))?;
            let chunks = meta.file_chunks(entry.id)?;
            (entry, chunks)
        };
        self.write_chunks(&entry.path, &chunks, &entry.sha256, writer).await?;
        Ok(entry)
    }

    async fn write_chunks<W: AsyncWrite + Unpin>(
        &self,
        label: &str,
        chunks: &[ChunkEntry],
        sha256: &str,
        writer: &mut W,
    ) -> Result<()> {
        let mut file_hash = Sha256::new();
        for chunk in chunks {
            let data = self.fetch_chunk(chunk).await?;
            file_hash.update(data.as_slice());
            writer.write_all(&data).await?;
        }
        writer.flush().await?;
        if hex::encode(file_hash.finalize()) != sha256 {
            return Err(Error::Integrity(format!("hash final de {label} não confere")));
        }
        Ok(())
    }

    /// Mapa de blocos de um arquivo, para leituras com [`read_at`](Self::read_at).
    pub fn chunk_map(&self, file: &FileEntry) -> Result<ChunkMap> {
        Ok(ChunkMap::new(self.meta().file_chunks(file.id)?))
    }

    /// Lê até `buf.len()` bytes a partir de `offset`. Devolve quantos bytes
    /// foram lidos (0 no fim do arquivo). Usa o cache de blocos.
    pub async fn read_at(&self, map: &ChunkMap, offset: u64, buf: &mut [u8]) -> Result<usize> {
        let mut done = 0;
        let mut pos = offset;
        while done < buf.len() {
            let Some(i) = map.locate(pos) else { break };
            let chunk = &map.chunks[i];
            let data = self.fetch_chunk(chunk).await?;
            let start = (pos - map.offsets[i]) as usize;
            let n = (data.len() - start).min(buf.len() - done);
            buf[done..done + n].copy_from_slice(&data[start..start + n]);
            done += n;
            pos += n as u64;
        }
        Ok(done)
    }

    /// Pré-busca: começa a baixar, em segundo plano, até `count` blocos
    /// depois do que contém `offset`, para que uma leitura sequencial
    /// (vídeo, cópia) não espere a rede a cada bloco. Blocos já em memória
    /// ou já sendo baixados são pulados. Os downloads são limitados por
    /// [`with_prefetch_parallel`](Self::with_prefetch_parallel); erros são
    /// ignorados (a leitura de verdade tenta de novo).
    ///
    /// Devolve quantos downloads foram agendados.
    pub fn prefetch(self: &Arc<Self>, rt: &tokio::runtime::Handle, map: &Arc<ChunkMap>, offset: u64, count: usize) -> usize {
        let Some(first) = map.locate(offset) else { return 0 };
        let mut scheduled = 0;
        for chunk in map.chunks.iter().skip(first + 1).take(count) {
            if self.cache.contains(&chunk.hash) || self.inflight.lock().unwrap().contains_key(&chunk.hash) {
                continue;
            }
            let engine = Arc::clone(self);
            let chunk = chunk.clone();
            rt.spawn(async move {
                let Ok(_slot) = Arc::clone(&engine.prefetch_slots).acquire_owned().await else { return };
                let _ = engine.fetch_chunk(&chunk).await;
            });
            scheduled += 1;
        }
        scheduled
    }

    /// Diz se o bloco já está no cache em memória (usado em testes e diagnósticos).
    pub fn is_cached(&self, hash: &str) -> bool {
        self.cache.contains(hash)
    }

    /// Busca um bloco: memória → disco → backend, sem baixar o mesmo bloco
    /// duas vezes ao mesmo tempo.
    async fn fetch_chunk(&self, chunk: &ChunkEntry) -> Result<Arc<Vec<u8>>> {
        if let Some(data) = self.cache.get(&chunk.hash) {
            self.activity.memory_hit();
            return Ok(data);
        }
        let cell = Arc::clone(self.inflight.lock().unwrap().entry(chunk.hash.clone()).or_default());
        let result = cell.get_or_try_init(|| self.load_chunk(chunk)).await.map(Arc::clone);
        // Quem chegar depois encontra o bloco no cache em memória.
        {
            let mut inflight = self.inflight.lock().unwrap();
            if inflight.get(&chunk.hash).is_some_and(|c| Arc::ptr_eq(c, &cell)) {
                inflight.remove(&chunk.hash);
            }
        }
        result
    }

    async fn load_chunk(&self, chunk: &ChunkEntry) -> Result<Arc<Vec<u8>>> {
        if let Some(data) = self.cache.get(&chunk.hash) {
            return Ok(data);
        }
        if let Some(disk) = &self.disk {
            if let Some(blob) = disk.get(&chunk.remote_id).await {
                match self.decode_checked(&blob, chunk) {
                    Ok(data) => {
                        self.activity.disk_hit();
                        return Ok(self.remember(chunk, data));
                    }
                    // Cópia local estragada: descarta e baixa de novo.
                    Err(_) => disk.remove(&chunk.remote_id),
                }
            }
        }
        let progress = self.activity.start(
            TransferKind::Download,
            format!("bloco {}", &chunk.hash[..12.min(chunk.hash.len())]),
            chunk.stored_size,
        );
        let blob = self.backend.get(&chunk.backend_ref).await?;
        progress.advance(blob.len() as u64);
        self.activity.downloaded_chunk(blob.len() as u64);
        drop(progress);
        let data = self.decode_checked(&blob, chunk)?;
        if let Some(disk) = &self.disk {
            disk.put(&chunk.remote_id, &blob).await;
        }
        Ok(self.remember(chunk, data))
    }

    fn decode_checked(&self, blob: &[u8], chunk: &ChunkEntry) -> Result<Vec<u8>> {
        let data = self.codec.decode(blob, &chunk.remote_id, chunk.size as usize)?;
        if data.len() as u64 != chunk.size || sha256_hex(&data) != chunk.hash {
            return Err(Error::Integrity(format!("bloco {} corrompido", chunk.hash)));
        }
        Ok(data)
    }

    fn remember(&self, chunk: &ChunkEntry, data: Vec<u8>) -> Arc<Vec<u8>> {
        let data = Arc::new(data);
        self.cache.insert(&chunk.hash, Arc::clone(&data));
        data
    }

    // ---- gerenciamento ---------------------------------------------------------

    pub fn list(&self, prefix: &str) -> Result<Vec<FileEntry>> {
        self.meta().list_files(prefix)
    }

    pub fn stat(&self, vpath: &str) -> Result<FileEntry> {
        self.meta().get_file(vpath)?.ok_or_else(|| Error::NotFound(vpath.to_owned()))
    }

    /// Remove o arquivo do índice (ele fica entre os apagados enquanto a
    /// retenção de versões permitir). Os blocos só são apagados do backend
    /// pelo [`gc`](Self::gc).
    pub fn delete(&self, vpath: &str) -> Result<()> {
        if self.meta().delete_file(vpath)? {
            Ok(())
        } else {
            Err(Error::NotFound(vpath.to_owned()))
        }
    }

    pub fn rename(&self, src: &str, dst: &str) -> Result<()> {
        self.meta().rename(src, dst, false)
    }

    pub fn stats(&self) -> Result<Stats> {
        self.meta().stats()
    }

    // ---- versões -------------------------------------------------------------

    /// Versões anteriores de um arquivo, da mais nova para a mais antiga.
    pub fn versions(&self, vpath: &str) -> Result<Vec<VersionEntry>> {
        self.meta().list_versions(vpath)
    }

    /// Arquivos apagados que ainda podem ser recuperados, sob `prefix`.
    pub fn deleted_files(&self, prefix: &str) -> Result<Vec<VersionEntry>> {
        self.meta().list_deleted(prefix)
    }

    /// Volta o arquivo a uma versão anterior (ou grava a versão em `dest`).
    pub fn restore_version(&self, id: i64, dest: Option<&str>) -> Result<FileEntry> {
        self.meta().restore_version(id, dest)
    }

    pub fn delete_version(&self, id: i64) -> Result<bool> {
        self.meta().delete_version(id)
    }

    pub fn version_policy(&self) -> Result<VersionPolicy> {
        self.meta().version_policy()
    }

    /// Muda a retenção de versões; devolve quantas versões foram apagadas
    /// (os blocos saem do backend no próximo [`gc`](Self::gc)).
    pub fn set_version_policy(&self, policy: VersionPolicy) -> Result<u64> {
        self.meta().set_version_policy(policy)
    }

    /// Baixa o conteúdo de uma versão anterior.
    pub async fn get_version_writer<W: AsyncWrite + Unpin>(&self, id: i64, writer: &mut W) -> Result<VersionEntry> {
        let (v, chunks) = {
            let meta = self.meta();
            let v = meta.get_version(id)?.ok_or_else(|| Error::NotFound(format!("versão {id}")))?;
            (v, meta.version_chunks(id)?)
        };
        self.write_chunks(&format!("{} (versão {id})", v.path), &chunks, &v.sha256, writer).await?;
        Ok(v)
    }

    pub async fn get_version_bytes(&self, id: i64) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        self.get_version_writer(id, &mut out).await?;
        Ok(out)
    }

    /// Grava uma versão anterior num arquivo local (atomicamente, como [`get_file`](Self::get_file)).
    pub async fn get_version_file(&self, id: i64, dest: &Path) -> Result<VersionEntry> {
        let tmp = dest.with_extension("ifs-partial");
        let result = async {
            let mut out = tokio::fs::File::create(&tmp).await?;
            let v = self.get_version_writer(id, &mut out).await?;
            out.sync_all().await?;
            drop(out);
            tokio::fs::rename(&tmp, dest).await?;
            Ok(v)
        }
        .await;
        if result.is_err() {
            let _ = tokio::fs::remove_file(&tmp).await;
        }
        result
    }

    /// Apaga do backend os blocos que nenhum arquivo nem versão guardada
    /// referencia mais.
    /// Devolve (blocos removidos, bytes liberados no backend).
    ///
    /// Não rode enquanto houver envios em andamento: um bloco recém-enviado
    /// fica órfão até o arquivo ser confirmado. A CLI garante isso com o
    /// lock do repositório.
    pub async fn gc(&self) -> Result<(u64, u64)> {
        // Versões que passaram da idade máxima também saem.
        self.meta().prune_versions()?;
        let orphans = self.meta().orphan_chunks()?;
        let mut removed = 0;
        let mut freed = 0;
        for c in orphans {
            self.backend.delete(&c.backend_ref).await?;
            self.meta().remove_chunk(&c.hash)?;
            if let Some(disk) = &self.disk {
                disk.remove(&c.remote_id);
            }
            removed += 1;
            freed += c.stored_size;
        }
        Ok((removed, freed))
    }

    /// Baixa e confere todos os blocos dos arquivos sob `prefix` (sem usar o cache).
    pub async fn verify(&self, prefix: &str) -> Result<VerifyReport> {
        let mut report = VerifyReport::default();
        let files = self.meta().list_files(prefix)?;
        for f in files {
            report.files_checked += 1;
            let chunks = self.meta().file_chunks(f.id)?;
            let mut file_hash = Sha256::new();
            let mut failed = false;
            for c in &chunks {
                let result = async {
                    let blob = self.backend.get(&c.backend_ref).await?;
                    self.decode_checked(&blob, c)
                }
                .await;
                match result {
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
