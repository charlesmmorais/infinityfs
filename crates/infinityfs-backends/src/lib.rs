//! Implementações de [`infinityfs_core::StorageBackend`].

pub mod local;
#[cfg(feature = "telegram")]
pub mod telegram;
#[cfg(feature = "telegram")]
pub mod telegram_session;

pub use local::LocalBackend;
#[cfg(feature = "telegram")]
pub use telegram::{ChatHandle, ChatInfo, Target as TelegramTarget, TelegramBackend};
