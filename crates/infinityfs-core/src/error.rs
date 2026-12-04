use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    // Sem `#[from]`/`#[source]`: a mensagem já inclui o erro original, e
    // expor a causa faria o `anyhow` repeti-la ("…: X: X").
    #[error("erro de E/S: {0}")]
    Io(std::io::Error),

    #[error("erro no banco de metadados: {0}")]
    Db(rusqlite::Error),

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

    #[error("é uma pasta: {0}")]
    IsDirectory(String),

    #[error("não é uma pasta: {0}")]
    NotADirectory(String),

    #[error("pasta não está vazia: {0}")]
    DirectoryNotEmpty(String),

    #[error("repositório em uso por outro processo (unidade montada?): {0}")]
    Locked(String),

    #[error("configuração inválida: {0}")]
    Config(String),
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Db(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    #[test]
    fn io_cause_is_not_repeated() {
        let e: super::Error = std::io::Error::new(std::io::ErrorKind::NotFound, "sumiu").into();
        let shown = format!("{:#}", anyhow_like(&e));
        assert_eq!(shown.matches("sumiu").count(), 1, "{shown}");
    }

    /// Imita o `{:#}` do anyhow: a mensagem seguida das causas.
    fn anyhow_like(e: &dyn std::error::Error) -> String {
        let mut s = e.to_string();
        let mut cur = e.source();
        while let Some(c) = cur {
            s.push_str(&format!(": {c}"));
            cur = c.source();
        }
        s
    }
}
