//! Sistema de arquivos virtual do InfinityFS.
//!
//! * [`vfs`] — lógica portátil (pastas, leitura aleatória com cache, escrita
//!   via arquivo de preparo e envio em segundo plano).
//! * `winfsp_fs` — adaptador para montar como unidade no Windows (WinFsp).

pub mod vfs;

#[cfg(all(windows, feature = "winfsp"))]
pub mod winfsp_fs;

pub use vfs::{staging_dir, Attr, Handle, Vfs, VolumeStats};

/// Capacidade anunciada ao sistema operacional: 1 PiB. O backend não tem
/// limite real; o número só precisa ser grande o bastante para o Explorer
/// não recusar cópias.
pub const DEFAULT_CAPACITY: u64 = 1 << 50;
