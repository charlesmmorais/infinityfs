//! Sistema de arquivos virtual do InfinityFS.
//!
//! * [`vfs`] — lógica portátil (pastas, leitura aleatória com cache, escrita
//!   via arquivo de preparo e envio em segundo plano).
//! * `winfsp_fs` — adaptador para montar como unidade no Windows (WinFsp).
//! * `fuse_fs` — adaptador para montar como pasta no Linux (FUSE) ou no macOS
//!   (macFUSE, feature `macfuse`).

pub mod vfs;

#[cfg(all(target_os = "macos", feature = "macfuse"))]
extern crate infinityfs_macfuse as fuser;

#[cfg(all(windows, feature = "winfsp"))]
pub mod winfsp_fs;

#[cfg(any(all(target_os = "linux", feature = "fuse"), all(target_os = "macos", feature = "macfuse")))]
pub mod fuse_fs;

pub use vfs::{staging_dir, Attr, Handle, Vfs, VolumeStats};

/// Capacidade anunciada ao sistema operacional: 1 PiB. O backend não tem
/// limite real; o número só precisa ser grande o bastante para o Explorer
/// não recusar cópias.
pub const DEFAULT_CAPACITY: u64 = 1 << 50;
/// Blocos baixados à frente em leituras sequenciais (streaming).
pub const DEFAULT_READAHEAD: usize = 2;
