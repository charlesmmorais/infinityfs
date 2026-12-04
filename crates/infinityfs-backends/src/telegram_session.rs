//! Sessão do Telegram guardada num arquivo JSON.
//!
//! O `grammers` traz um armazenamento em SQLite (via `libsql`), mas ele embute
//! uma segunda cópia do SQLite no programa, que já usa o `rusqlite` para o
//! índice. As duas brigam pela inicialização global da biblioteca e o
//! programa aborta. Esta implementação guarda o mesmo conteúdo (servidores,
//! chave de autorização, contatos em cache e estado de atualizações) num
//! arquivo simples, gravado de forma atômica a cada alteração.
//!
//! **O arquivo dá acesso total à conta do Telegram.** No Unix ele é criado
//! com permissão 600.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use grammers_session::types::{DcOption, PeerId, PeerInfo, UpdateState, UpdatesState};
use grammers_session::{BoxFuture, Session, SessionData};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Stored {
    version: u32,
    home_dc: i32,
    dc_options: Vec<DcOption>,
    peers: Vec<PeerInfo>,
    updates_state: UpdatesState,
}

pub struct FileSession {
    path: PathBuf,
    data: Mutex<SessionData>,
}

fn invalid(e: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}

impl FileSession {
    /// Abre a sessão; se o arquivo não existir, começa uma nova (sem login).
    pub fn open(path: &Path) -> io::Result<Self> {
        let data = match std::fs::read(path) {
            Ok(bytes) if bytes.starts_with(b"SQLite format 3") => {
                // Arquivo do formato antigo (libsql): não é lido; fica guardado ao lado.
                let old = path.with_extension("session.sqlite-old");
                std::fs::rename(path, &old)?;
                SessionData::default()
            }
            Ok(bytes) => {
                let s: Stored = serde_json::from_slice(&bytes)
                    .map_err(|e| invalid(format!("sessão do Telegram ilegível ({}): {e}", path.display())))?;
                SessionData {
                    home_dc: s.home_dc,
                    dc_options: s.dc_options.into_iter().map(|d| (d.id, d)).collect(),
                    peer_infos: s.peers.into_iter().map(|p| (p.id(), p)).collect(),
                    updates_state: s.updates_state,
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => SessionData::default(),
            Err(e) => return Err(e),
        };
        Ok(Self { path: path.to_owned(), data: Mutex::new(data) })
    }

    fn data(&self) -> MutexGuard<'_, SessionData> {
        self.data.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Grava o estado atual (arquivo temporário + renomeação).
    fn save(&self, d: &SessionData) -> io::Result<()> {
        let mut dc_options: Vec<DcOption> = d.dc_options.values().cloned().collect();
        dc_options.sort_by_key(|o| o.id);
        let stored = Stored {
            version: 1,
            home_dc: d.home_dc,
            dc_options,
            peers: d.peer_infos.values().cloned().collect(),
            updates_state: d.updates_state.clone(),
        };
        let json = serde_json::to_vec_pretty(&stored).map_err(invalid)?;
        let tmp = self.path.with_extension("session.tmp");
        {
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            use std::io::Write;
            let mut f = opts.open(&tmp)?;
            f.write_all(&json)?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, &self.path)
    }

    /// Aplica `change` e grava se algo mudou.
    fn update(&self, change: impl FnOnce(&mut SessionData) -> bool) -> io::Result<()> {
        let mut d = self.data();
        if change(&mut d) {
            self.save(&d)?;
        }
        Ok(())
    }
}

impl Session for FileSession {
    type Error = io::Error;

    fn home_dc_id(&self) -> io::Result<i32> {
        Ok(self.data().home_dc)
    }

    fn set_home_dc_id(&self, dc_id: i32) -> BoxFuture<'_, io::Result<()>> {
        Box::pin(async move {
            self.update(|d| {
                let changed = d.home_dc != dc_id;
                d.home_dc = dc_id;
                changed
            })
        })
    }

    fn dc_option(&self, dc_id: i32) -> io::Result<Option<DcOption>> {
        Ok(self.data().dc_options.get(&dc_id).cloned())
    }

    fn set_dc_option(&self, dc_option: &DcOption) -> BoxFuture<'_, io::Result<()>> {
        let dc_option = dc_option.clone();
        Box::pin(async move {
            self.update(|d| d.dc_options.insert(dc_option.id, dc_option.clone()).as_ref() != Some(&dc_option))
        })
    }

    fn peer(&self, peer: PeerId) -> BoxFuture<'_, io::Result<Option<PeerInfo>>> {
        Box::pin(async move { Ok(self.data().peer_infos.get(&peer).cloned()) })
    }

    fn cache_peer(&self, peer: PeerInfo) -> BoxFuture<'_, io::Result<()>> {
        Box::pin(async move {
            self.update(|d| match d.peer_infos.get_mut(&peer.id()) {
                Some(known) => {
                    let before = known.clone();
                    known.extend_info(&peer);
                    *known != before
                }
                None => {
                    d.peer_infos.insert(peer.id(), peer.clone());
                    true
                }
            })
        })
    }

    fn updates_state(&self) -> BoxFuture<'_, io::Result<UpdatesState>> {
        Box::pin(async move { Ok(self.data().updates_state.clone()) })
    }

    fn set_update_state(&self, update: UpdateState) -> BoxFuture<'_, io::Result<()>> {
        Box::pin(async move {
            self.update(|d| {
                let before = d.updates_state.clone();
                let s = &mut d.updates_state;
                match update {
                    UpdateState::All(all) => *s = all,
                    UpdateState::Primary { pts, date, seq } => {
                        s.pts = pts;
                        s.date = date;
                        s.seq = seq;
                    }
                    UpdateState::Secondary { qts } => s.qts = qts,
                    UpdateState::Channel { id, pts } => match s.channels.iter_mut().find(|c| c.id == id) {
                        Some(c) => c.pts = pts,
                        None => s.channels.push(grammers_session::types::ChannelState { id, pts }),
                    },
                }
                d.updates_state != before
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn persists_and_reloads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("telegram.session");
        {
            let s = FileSession::open(&path).unwrap();
            assert!(!path.exists()); // nada gravado até mudar algo
            s.set_home_dc_id(4).await.unwrap();
            let mut dc = s.dc_option(4).unwrap().unwrap();
            dc.auth_key = Some([7u8; 256]);
            s.set_dc_option(&dc).await.unwrap();
            s.set_update_state(UpdateState::Primary { pts: 10, date: 20, seq: 30 }).await.unwrap();
        }
        let s = FileSession::open(&path).unwrap();
        assert_eq!(s.home_dc_id().unwrap(), 4);
        assert_eq!(s.dc_option(4).unwrap().unwrap().auth_key, Some([7u8; 256]));
        assert_eq!(s.updates_state().await.unwrap().pts, 10);
    }

    #[test]
    fn old_sqlite_file_is_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("telegram.session");
        std::fs::write(&path, b"SQLite format 3\0resto").unwrap();
        let s = FileSession::open(&path).unwrap();
        assert!(s.data().peer_infos.is_empty());
        assert!(dir.path().join("telegram.session.sqlite-old").exists());
    }
}
