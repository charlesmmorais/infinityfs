//! Lock exclusivo do repositório.
//!
//! Enquanto a unidade virtual está montada, outros processos não podem
//! alterar o índice nem rodar o `gc` (que apagaria blocos ainda em envio).
//! O lock é liberado automaticamente pelo sistema operacional se o processo
//! morrer.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};

use crate::{Error, Result};

pub struct RepoLock {
    _file: File,
    path: PathBuf,
}

impl RepoLock {
    pub fn acquire(repo: &Path) -> Result<Self> {
        let path = repo.join("repo.lock");
        let file = OpenOptions::new().create(true).truncate(false).write(true).open(&path)?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file, path }),
            Err(TryLockError::WouldBlock) => Err(Error::Locked(repo.display().to_string())),
            Err(TryLockError::Error(e)) => Err(Error::Io(e)),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_lock_fails_until_released() {
        let dir = tempfile::tempdir().unwrap();
        let a = RepoLock::acquire(dir.path()).unwrap();
        assert!(matches!(RepoLock::acquire(dir.path()), Err(Error::Locked(_))));
        drop(a);
        RepoLock::acquire(dir.path()).unwrap();
    }
}
