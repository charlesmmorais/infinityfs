use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("erro de E/S: {0}")]
    Io(#[from] std::io::Error),

    #[error("erro no banco de metadados: {0}")]
    Db(#[from] rusqlite::Error),

    #[error("erro no backend de armazenamento: {0}")]
    Backend(String),

    #[error("falha de integridade: {0}")]
    Integrity(String),

    #[error("senha incorreta para este repositório")]
    WrongPassphrase,

    #[error("arquivo não encontrado: {0}")]
    NotFound(String),

    #[error("já existe: {0}")]
    AlreadyExists(String),

    #[error("caminho inválido: {0}")]
    InvalidPath(String),

    #[error("configuração inválida: {0}")]
    Config(String),
}

pub type Result<T> = std::result::Result<T, Error>;
