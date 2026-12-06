//! Reexporta o `fuser` (com a libfuse do macFUSE) para o `infinityfs-vfs` no macOS.

#[cfg(all(target_os = "macos", feature = "enable"))]
pub use fuser::*;
