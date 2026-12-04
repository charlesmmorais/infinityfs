//! Backend em disco local. Útil para testes, para backup em HD externo ou NAS,
//! e como referência de implementação do trait.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use infinityfs_core::{BackendRef, Error, Result, StorageBackend};

pub struct LocalBackend {
    root: PathBuf,
}

impl LocalBackend {
    pub fn new(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        if let Err(e) = std::fs::create_dir_all(&root) {
            let mut msg = format!("não foi possível criar a pasta de blocos {}: {e}", root.display());
            if e.kind() == std::io::ErrorKind::NotFound {
                msg.push_str(
                    ". Confira se a unidade ou pasta existe. A letra da montagem (ex.: T:) só \
                     aparece depois do `mount` e não pode guardar os próprios blocos",
                );
            }
            return Err(Error::Config(msg));
        }
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Blocos ficam em `root/ab/abcdef…` para não acumular milhões de
    /// arquivos numa única pasta.
    fn path_for(&self, name: &str) -> Result<PathBuf> {
        if name.len() < 3 || !name.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(Error::Backend(format!("nome de bloco inválido: {name}")));
        }
        Ok(self.root.join(&name[..2]).join(name))
    }
}

#[async_trait]
impl StorageBackend for LocalBackend {
    fn name(&self) -> &str {
        "local"
    }

    async fn put(&self, name: &str, data: Vec<u8>) -> Result<BackendRef> {
        let path = self.path_for(name)?;
        if let Some(dir) = path.parent() {
            tokio::fs::create_dir_all(dir).await?;
        }
        let tmp = path.with_extension("tmp");
        tokio::fs::write(&tmp, &data).await?;
        tokio::fs::rename(&tmp, &path).await?;
        Ok(name.to_owned())
    }

    async fn get(&self, reference: &BackendRef) -> Result<Vec<u8>> {
        let path = self.path_for(reference)?;
        tokio::fs::read(&path).await.map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Error::Backend(format!("bloco ausente no backend: {reference}")),
            _ => Error::Io(e),
        })
    }

    async fn find_named(&self, name: &str) -> Result<Option<BackendRef>> {
        // Aqui o nome é a própria referência; um novo `put` sobrescreve o anterior.
        Ok(tokio::fs::try_exists(self.path_for(name)?).await?.then(|| name.to_owned()))
    }

    async fn delete(&self, reference: &BackendRef) -> Result<()> {
        match tokio::fs::remove_file(self.path_for(reference)?).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(Error::Io(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn missing_drive_names_the_path() {
        // Procura uma letra de unidade que não exista.
        let Some(drive) = ('D'..='Z').rev().find(|d| !Path::new(&format!("{d}:\\")).exists()) else { return };
        let path = format!("{drive}:\\InfinityBlocks");
        let err = LocalBackend::new(&path).err().expect("deveria falhar").to_string();
        assert!(err.contains(&path) && err.contains("mount"), "{err}");
    }
}
