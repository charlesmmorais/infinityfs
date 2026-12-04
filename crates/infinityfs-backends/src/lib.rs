//! Implementações de [`infinityfs_core::StorageBackend`].

pub mod local;
#[cfg(feature = "telegram")]
pub mod telegram;

pub use local::LocalBackend;
#[cfg(feature = "telegram")]
pub use telegram::{Target as TelegramTarget, TelegramBackend};
