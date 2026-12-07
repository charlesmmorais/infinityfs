//! Motor de armazenamento do InfinityFS.
//!
//! Um arquivo lógico é dividido em blocos, com corte definido pelo conteúdo
//! (FastCDC) ou de tamanho fixo nos repositórios antigos. Cada bloco é
//! identificado pelo SHA-256 do seu conteúdo (o que dá deduplicação de graça),
//! comprimido com zstd, cifrado com AES-256-GCM e enviado a um
//! [`StorageBackend`]. O índice (quais blocos compõem cada arquivo, e as
//! pastas) fica num banco SQLite local.

pub mod activity;
pub mod backend;
pub mod backup;
pub mod cache;
pub mod chunker;
pub mod codec;
pub mod disk_cache;
pub mod engine;
pub mod error;
pub mod keys;
pub mod lock;
pub mod metadata;

pub use activity::{Activity, ActivitySnapshot, Counters, LogEntry, LogLevel, Transfer, TransferKind};
pub use backend::{BackendRef, StorageBackend};
pub use backup::{backup_refs, restore_index, BackupOutcome, BackupStatus, RestoreOutcome, Snapshot};
pub use chunker::Chunker;
pub use codec::ChunkCodec;
pub use disk_cache::DiskCache;
pub use engine::{ChunkMap, Engine, EngineOptions, PutStats, Upload, VerifyReport};
pub use error::{Error, Result};
pub use lock::RepoLock;
pub use metadata::{
    file_name, normalize_path, parent_of, ChunkEntry, DirEntry, FileEntry, MetadataStore, Node, PendingUpload, Stats,
    VersionEntry, VersionPolicy, DEFAULT_KEEP_VERSIONS,
};
