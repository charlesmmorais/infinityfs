//! Estado da interface: o repositório aberto (motor, camada virtual,
//! montagem) e o login do Telegram em andamento.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use infinityfs_app::CacheSettings;
use infinityfs_core::RepoLock;
use infinityfs_vfs::Vfs;
use tokio::task::JoinHandle;

use crate::error::{CmdError, CmdResult};

#[cfg(feature = "mount")]
pub type Mounted = infinityfs_app::mount::Mounted;
#[cfg(not(feature = "mount"))]
pub type Mounted = ();

/// Repositório aberto.
pub struct Session {
    pub repo: PathBuf,
    pub vfs: Arc<Vfs>,
    pub cache: CacheSettings,
    pub mounted: Mutex<Option<Mounted>>,
    /// Fechamento em andamento: novas operações são recusadas.
    pub closing: AtomicBool,
    /// Operação de manutenção (verify, gc) em andamento.
    pub busy: AtomicBool,
    backup_task: JoinHandle<()>,
    _lock: RepoLock,
}

impl Session {
    pub fn new(repo: PathBuf, vfs: Arc<Vfs>, cache: CacheSettings, lock: RepoLock) -> Self {
        let backup_task = infinityfs_app::spawn_periodic_backup(Arc::clone(&vfs));
        Self {
            repo,
            vfs,
            cache,
            mounted: Mutex::new(None),
            closing: AtomicBool::new(false),
            busy: AtomicBool::new(false),
            backup_task,
            _lock: lock,
        }
    }

    pub fn mount_point(&self) -> Option<String> {
        #[cfg(feature = "mount")]
        return self.mounted.lock().unwrap().as_ref().map(|m| m.mount_point().to_owned());
        #[cfg(not(feature = "mount"))]
        None
    }

    pub fn is_mounted(&self) -> bool {
        self.mounted.lock().unwrap().is_some()
    }

    /// Marca uma operação longa exclusiva; o guard libera ao sair.
    pub fn exclusive(&self) -> CmdResult<BusyGuard<'_>> {
        if self.busy.swap(true, Ordering::AcqRel) {
            return Err(CmdError::new("busy", "outra operação de manutenção está em andamento"));
        }
        Ok(BusyGuard(&self.busy))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.backup_task.abort();
    }
}

pub struct BusyGuard<'a>(&'a AtomicBool);

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[derive(Default)]
pub struct AppState {
    session: Mutex<Option<Arc<Session>>>,
    /// Canal para responder ao login do Telegram (código ou senha).
    pub login: Mutex<Option<std::sync::mpsc::Sender<String>>>,
    /// Aviso do início automático para a interface mostrar.
    pub notice: Mutex<Option<String>>,
}

impl AppState {
    pub fn has_session(&self) -> bool {
        self.session.lock().unwrap().is_some()
    }

    /// Repositório aberto (recusa se estiver fechando).
    pub fn current(&self) -> CmdResult<Arc<Session>> {
        let s = self.peek().ok_or_else(|| CmdError::new("notOpen", "nenhum repositório aberto"))?;
        if s.closing.load(Ordering::Acquire) {
            return Err(CmdError::new("notOpen", "o repositório está sendo fechado"));
        }
        Ok(s)
    }

    /// Repositório aberto, mesmo durante o fechamento (para o monitor).
    pub fn peek(&self) -> Option<Arc<Session>> {
        self.session.lock().unwrap().clone()
    }

    pub fn install(&self, s: Session) -> CmdResult<()> {
        let mut slot = self.session.lock().unwrap();
        if slot.is_some() {
            return Err(CmdError::new("error", "feche o repositório atual antes de abrir outro"));
        }
        *slot = Some(Arc::new(s));
        Ok(())
    }

    pub fn take(&self) -> Option<Arc<Session>> {
        self.session.lock().unwrap().take()
    }
}
