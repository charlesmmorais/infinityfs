//! Backend Telegram (MTProto via `grammers`).
//!
//! Cada bloco vira um documento enviado para um chat de destino — por padrão
//! as "Mensagens Salvas" da própria conta, ou um canal/grupo, público (`@nome`)
//! ou privado (pelo id, ex.: `-1001234567890`; veja [`TelegramBackend::list_chats`]).
//! A referência guardada nos metadados é o id da mensagem.
//!
//! Requer um `api_id`/`api_hash` próprios, obtidos em <https://my.telegram.org>.

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use grammers_client::message::InputMessage;
use grammers_client::session::types::PeerRef;
use grammers_client::peer::Peer;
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
    /// Canal ou grupo (inclusive privado) pelo id no formato da Bot API
    /// (canais e supergrupos começam com `-100`).
    Chat(i64),
}

impl Target {
    /// `me` (Mensagens Salvas), `@nome`/`nome`, ou um id numérico (`-100…`,
    /// opcionalmente com o prefixo `id:`).
    pub fn parse(s: &str) -> Self {
        let s = s.trim();
        let id = s.strip_prefix("id:").unwrap_or(s);
        if let Ok(id) = id.parse::<i64>() {
            return Target::Chat(id);
        }
        match s {
            "" | "me" | "self" | "saved" => Target::SavedMessages,
            other => Target::Username(other.trim_start_matches('@').to_owned()),
        }
    }

    pub fn as_config(&self) -> String {
        match self {
            Target::SavedMessages => "me".into(),
            Target::Username(u) => format!("@{u}"),
            Target::Chat(id) => id.to_string(),
        }
    }
}

/// Um canal ou grupo da conta, para escolher o destino.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatInfo {
    /// Id no formato da Bot API (use como destino).
    pub id: i64,
    pub title: String,
    /// `canal` ou `grupo`.
    pub kind: &'static str,
    pub username: Option<String>,
    /// A conta pode publicar ali (grupos: sim; canais: dono/administrador).
    pub can_post: bool,
}

/// Chat já resolvido, para encaminhar blocos (ver [`TelegramBackend::forward_to`]).
pub struct ChatHandle(PeerRef);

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
        let target = self.target.clone();
        self.peer = Some(self.resolve(&target).await?);
        Ok(())
    }

    async fn resolve(&self, target: &Target) -> Result<PeerRef> {
        Ok(match target {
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
            // Chats privados não têm nome público: procura entre as conversas da conta.
            Target::Chat(id) => {
                let mut dialogs = self.client.iter_dialogs();
                loop {
                    let Some(d) = dialogs.next().await.map_err(backend_err)? else {
                        return Err(backend_err(format!(
                            "chat {id} não encontrado entre as suas conversas (veja `infinityfs telegram-chats`)"
                        )));
                    };
                    if d.peer().id().bot_api_dialog_id() == Some(*id) {
                        break d
                            .peer()
                            .to_ref()
                            .await
                            .map_err(backend_err)?
                            .ok_or_else(|| backend_err(format!("sem acesso ao chat {id}")))?;
                    }
                }
            }
        })
    }

    /// Canais e grupos da conta (para escolher um destino privado).
    pub async fn list_chats(&self) -> Result<Vec<ChatInfo>> {
        let mut out = Vec::new();
        let mut dialogs = self.client.iter_dialogs();
        while let Some(d) = dialogs.next().await.map_err(backend_err)? {
            let peer = d.peer();
            let Some(id) = peer.id().bot_api_dialog_id() else { continue };
            let (kind, can_post) = match peer {
                Peer::Channel(c) => ("canal", c.admin_rights().is_some_and(|r| r.post_messages)),
                Peer::Group(_) => ("grupo", true),
                _ => continue,
            };
            out.push(ChatInfo {
                id,
                title: peer.name().unwrap_or("(sem nome)").to_owned(),
                kind,
                username: peer.username().map(str::to_owned),
                can_post,
            });
        }
        Ok(out)
    }

    /// Resolve outro chat da mesma conta (destino de [`forward_to`](Self::forward_to)).
    pub async fn resolve_chat(&self, target: &Target) -> Result<ChatHandle> {
        Ok(ChatHandle(self.resolve(target).await?))
    }

    /// Encaminha até 100 blocos do chat atual para `dest`, sem baixar nem
    /// reenviar. Devolve a nova referência de cada um (`None` se falhou).
    pub async fn forward_to(&self, dest: &ChatHandle, refs: &[BackendRef]) -> Result<Vec<Option<BackendRef>>> {
        let ids = refs.iter().map(|r| parse_ref(r)).collect::<Result<Vec<i32>>>()?;
        let msgs = self.client.forward_messages(dest.0, &ids, self.peer()?).await.map_err(backend_err)?;
        Ok(msgs.into_iter().map(|m| m.map(|m| m.id().to_string())).collect())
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

#[cfg(test)]
mod tests {
    use super::Target;

    #[test]
    fn target_parsing() {
        assert_eq!(Target::parse("me"), Target::SavedMessages);
        assert_eq!(Target::parse(""), Target::SavedMessages);
        assert_eq!(Target::parse("@canal"), Target::Username("canal".into()));
        assert_eq!(Target::parse("canal"), Target::Username("canal".into()));
        assert_eq!(Target::parse("-1001234567890"), Target::Chat(-1001234567890));
        assert_eq!(Target::parse("id:-1001234567890"), Target::Chat(-1001234567890));
        for t in ["me", "@canal", "-1001234567890"] {
            assert_eq!(Target::parse(&Target::parse(t).as_config()), Target::parse(t));
        }
    }
}
