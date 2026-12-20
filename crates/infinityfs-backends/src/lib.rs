//! Implementações de [`infinityfs_core::StorageBackend`].

pub mod local;
#[cfg(feature = "http")]
mod http;
#[cfg(feature = "http")]
pub mod s3;
#[cfg(feature = "http")]
pub mod sigv4;
#[cfg(feature = "telegram")]
pub mod telegram;
#[cfg(feature = "telegram")]
pub mod telegram_session;
#[cfg(feature = "http")]
pub mod webdav;

pub use local::LocalBackend;
#[cfg(feature = "http")]
pub use s3::{S3Backend, S3Config};
#[cfg(feature = "telegram")]
pub use telegram::{qr_login_url, ChatHandle, ChatInfo, Target as TelegramTarget, TelegramBackend, DEFAULT_CHANNEL_NAME};
#[cfg(feature = "http")]
pub use webdav::{WebDavBackend, WebDavConfig};

#[cfg(feature = "http")]
pub mod onedrive;
