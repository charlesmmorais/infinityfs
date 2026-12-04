//! Motor de armazenamento do InfinityFS.
//!
//! Um arquivo lógico é dividido em blocos de tamanho fixo. Cada bloco é
//! identificado pelo SHA-256 do seu conteúdo (o que dá deduplicação de graça),
//! comprimido com zstd, cifrado com AES-256-GCM e enviado a um
//! [`StorageBackend`]. O índice (quais blocos compõem cada arquivo) fica num
//! banco SQLite local.

pub mod backend;
pub mod codec;
pub mod engine;
pub mod error;
pub mod keys;
pub mod metadata;

pub use backend::{BackendRef, StorageBackend};
pub use codec::ChunkCodec;
pub use engine::{Engine, EngineOptions, VerifyReport};
pub use error::{Error, Result};
pub use metadata::{normalize_path, ChunkEntry, FileEntry, MetadataStore, Stats};
