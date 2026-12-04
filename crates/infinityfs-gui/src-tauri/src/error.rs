//! Erros devolvidos ao frontend: um código estável (para a interface reagir)
//! e a mensagem completa.

use infinityfs_app::TelegramNotAuthorized;
use infinityfs_core::Error as CoreError;
use serde::Serialize;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CmdError {
    /// `telegramLogin`, `wrongPassphrase`, `passphraseRequired`, `notOpen`,
    /// `busy` ou `error`.
    pub code: &'static str,
    pub message: String,
}

pub type CmdResult<T> = Result<T, CmdError>;

impl CmdError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

impl From<anyhow::Error> for CmdError {
    fn from(e: anyhow::Error) -> Self {
        let code = if e.is::<TelegramNotAuthorized>() {
            "telegramLogin"
        } else if matches!(e.downcast_ref::<CoreError>(), Some(CoreError::WrongPassphrase)) {
            "wrongPassphrase"
        } else {
            "error"
        };
        Self { code, message: format!("{e:#}") }
    }
}

impl From<CoreError> for CmdError {
    fn from(e: CoreError) -> Self {
        anyhow::Error::from(e).into()
    }
}

impl From<std::io::Error> for CmdError {
    fn from(e: std::io::Error) -> Self {
        Self::new("error", e.to_string())
    }
}
