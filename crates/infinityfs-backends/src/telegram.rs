//! Backend Telegram (MTProto via `grammers`).
//!
//! Cada bloco vira um documento enviado para um chat de destino — por padrão
//! as "Mensagens Salvas" da própria conta, ou um canal privado (`@nome`).
//! A referência guardada nos metadados é o id da mensagem.
//!
//! Requer um `api_id`/`api_hash` próprios, obtidos em <https://my.telegram.org>.

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use grammers_client::message::InputMessage;
use grammers_client::session::types::PeerRef;
use grammers_client::{Client, SenderPool, SignInError};

use crate::telegram_session::FileSession;
use infinityfs_core::{BackendRef, Error, Result, StorageBackend};
use tokio::task::JoinHandle;

/// Limite de arquivo de contas gratuitas (2 GB). Contas Premium aceitam 4 GB,
/// mas usamos o menor valor para que o repositório funcione em qualquer conta.
pub const TELEGRAM_MAX_FILE: u64 = 2_000 * 1024 * 1024;

fn backend_err(e: impl std::fmt::Display) -> Error {
    Error::Backend(format!("telegram: {e}"))
}

/// Destino dos blocos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// "Mensagens Salvas" da conta logada.
    SavedMessages,
    /// Canal ou grupo por nome de usuário (sem o `@`).
    Username(String),
}

impl Target {
    pub fn parse(s: &str) -> Self {
        match s.trim() {
            "" | "me" | "self" | "saved" => Target::SavedMessages,
            other => Target::Username(other.trim_start_matches('@').to_owned()),
        }
    }

    pub fn as_config(&self) -> String {
        match self {
            Target::SavedMessages => "me".into(),
            Target::Username(u) => format!("@{u}"),
        }
    }
}

pub struct TelegramBackend {
    client: Client,
    runner: JoinHandle<()>,
    peer: Option<PeerRef>,
    target: Target,
}

impl TelegramBackend {
    /// Conecta usando (ou criando) o arquivo de sessão. Não exige login ainda;
    /// use [`is_authorized`](Self::is_authorized) e [`login`](Self::login).
    pub async fn connect(session_file: &Path, api_id: i32, target: Target) -> Result<Self> {
        let session = Arc::new(FileSession::open(session_file).map_err(backend_err)?);
        let SenderPool { runner, handle, .. } = SenderPool::new(Arc::clone(&session), api_id);
        let client = Client::new(handle);
        let runner = tokio::spawn(runner.run());
        Ok(Self { client, runner, peer: None, target })
    }

    pub async fn is_authorized(&self) -> Result<bool> {
        self.client.is_authorized().await.map_err(backend_err)
    }

    /// Login interativo por telefone. `ask_code` recebe o código enviado pelo
    /// Telegram; `ask_password` é chamado se a conta tiver verificação em duas
    /// etapas (recebe a dica da senha).
    pub async fn login(
        &self,
        phone: &str,
        api_hash: &str,
        ask_code: impl FnOnce() -> String,
        ask_password: impl FnOnce(Option<&str>) -> String,
    ) -> Result<String> {
        let token = self.client.request_login_code(phone, api_hash).await.map_err(backend_err)?;
        let code = ask_code();
        let user = match self.client.sign_in(&token, code.trim()).await {
            Ok(user) => user,
            Err(SignInError::PasswordRequired(pw_token)) => {
                let password = ask_password(pw_token.hint());
                self.client.check_password(pw_token, password.trim()).await.map_err(backend_err)?
            }
            Err(e) => return Err(backend_err(e)),
        };
        Ok(user.username().map(|u| format!("@{u}")).unwrap_or_else(|| user.full_name()))
    }

    /// Resolve o chat de destino. Precisa ser chamado (uma vez) após o login.
    pub async fn resolve_target(&mut self) -> Result<()> {
        let peer = match &self.target {
            // A referência genérica "eu" (InputPeerSelf) serve para enviar, mas o
            // grammers descarta, em `get_messages_by_id`, mensagens cujo chat não
            // é exatamente o pedido — e elas voltam com o id real do usuário.
            // Por isso usamos a referência real da conta.
            Target::SavedMessages => {
                let me = self.client.get_me().await.map_err(backend_err)?;
                me.to_ref()
                    .await
                    .map_err(backend_err)?
                    .ok_or_else(|| backend_err("não foi possível obter a referência da própria conta"))?
            }
            Target::Username(name) => {
                let peer = self
                    .client
                    .resolve_username(name)
                    .await
                    .map_err(backend_err)?
                    .ok_or_else(|| backend_err(format!("chat @{name} não encontrado")))?;
                peer.to_ref()
                    .await
                    .map_err(backend_err)?
                    .ok_or_else(|| backend_err(format!("sem acesso ao chat @{name}")))?
            }
        };
        self.peer = Some(peer);
        Ok(())
    }

    fn peer(&self) -> Result<PeerRef> {
        self.peer.ok_or_else(|| backend_err("chat de destino não resolvido (chame resolve_target)"))
    }

    pub fn target(&self) -> &Target {
        &self.target
    }

    pub fn client(&self) -> &Client {
        &self.client
    }
}

impl Drop for TelegramBackend {
    fn drop(&mut self) {
        self.client.disconnect();
        self.runner.abort();
    }
}

fn parse_ref(reference: &str) -> Result<i32> {
    reference.parse().map_err(|_| backend_err(format!("referência inválida: {reference}")))
}

#[async_trait]
impl StorageBackend for TelegramBackend {
    fn name(&self) -> &str {
        "telegram"
    }

    async fn put(&self, name: &str, data: Vec<u8>) -> Result<BackendRef> {
        let size = data.len();
        let mut cursor = std::io::Cursor::new(data);
        let uploaded = self
            .client
            .upload_stream(&mut cursor, size, format!("{name}.ifs"))
            .await
            .map_err(backend_err)?;
        let msg = self
            .client
            .send_message(self.peer()?, InputMessage::new().text(format!("#infinityfs {name}")).file(uploaded))
            .await
            .map_err(backend_err)?;
        Ok(msg.id().to_string())
    }

    async fn find_named(&self, name: &str) -> Result<Option<BackendRef>> {
        let caption = format!("#infinityfs {name}");
        let matches = |m: &grammers_client::message::Message| m.text() == caption && m.media().is_some();

        // 1) Busca do servidor (rápida, mas aproximada): conferimos o texto exato.
        let mut search = self.client.search_messages(self.peer()?).query(&caption);
        for _ in 0..100 {
            match search.next().await.map_err(backend_err)? {
                Some(m) if matches(&m) => return Ok(Some(m.id().to_string())),
                Some(_) => {}
                None => break,
            }
        }
        // 2) Plano B: o índice de busca pode atrasar; varre as mensagens mais recentes
        //    (o manifesto é reescrito a cada backup, então é sempre recente).
        let mut recent = self.client.iter_messages(self.peer()?);
        for _ in 0..2000 {
            match recent.next().await.map_err(backend_err)? {
                Some(m) if matches(&m) => return Ok(Some(m.id().to_string())),
                Some(_) => {}
                None => break,
            }
        }
        Ok(None)
    }

    async fn get(&self, reference: &BackendRef) -> Result<Vec<u8>> {
        let id = parse_ref(reference)?;
        let msg = self
            .client
            .get_messages_by_id(self.peer()?, &[id])
            .await
            .map_err(backend_err)?
            .into_iter()
            .next()
            .flatten()
            .ok_or_else(|| backend_err(format!("mensagem {id} não existe mais")))?;
        let media = msg.media().ok_or_else(|| backend_err(format!("mensagem {id} não tem arquivo")))?;

        let mut out = Vec::new();
        let mut download = self.client.iter_download(&media);
        while let Some(part) = download.next().await.map_err(backend_err)? {
            out.extend_from_slice(&part);
        }
        Ok(out)
    }

    async fn delete(&self, reference: &BackendRef) -> Result<()> {
        let id = parse_ref(reference)?;
        self.client.delete_messages(self.peer()?, &[id]).await.map_err(backend_err)?;
        Ok(())
    }

    fn max_object_size(&self) -> u64 {
        TELEGRAM_MAX_FILE
    }
}
