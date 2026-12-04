//! Abstração de provedor de armazenamento.
//!
//! O motor só conhece este trait. Telegram, disco local, S3 ou WebDAV são
//! apenas implementações diferentes — se um provedor mudar suas políticas,
//! basta trocar o backend.

use async_trait::async_trait;

use crate::Result;

/// Referência opaca devolvida pelo backend ao guardar um bloco
/// (ex.: id da mensagem no Telegram, caminho de arquivo no backend local).
pub type BackendRef = String;

#[async_trait]
pub trait StorageBackend: Send + Sync {
    /// Nome curto do backend, para exibição.
    fn name(&self) -> &str;

    /// Guarda um bloco já codificado. `name` é o identificador remoto do bloco
    /// (não revela o conteúdo quando a criptografia está ativa).
    async fn put(&self, name: &str, data: Vec<u8>) -> Result<BackendRef>;

    /// Recupera um bloco guardado anteriormente.
    async fn get(&self, reference: &BackendRef) -> Result<Vec<u8>>;

    /// Remove um bloco. Remover algo que já não existe não é erro.
    async fn delete(&self, reference: &BackendRef) -> Result<()>;

    /// Procura o objeto mais recente guardado com este `name` via [`put`](Self::put).
    ///
    /// Usado só para objetos de controle (o manifesto do backup do índice),
    /// que precisam ser achados sem o índice local. Blocos comuns nunca são
    /// procurados por nome.
    async fn find_named(&self, name: &str) -> Result<Option<BackendRef>> {
        let _ = name;
        Err(crate::Error::Backend(format!("o backend {} não suporta busca por nome", self.name())))
    }

    /// Tamanho máximo de um objeto aceito pelo backend, em bytes.
    fn max_object_size(&self) -> u64 {
        u64::MAX
    }
}
