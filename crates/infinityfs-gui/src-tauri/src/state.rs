//! Estado da interface: os repositórios abertos (motor, camada virtual,
//! montagem) e o login do Telegram em andamento.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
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
    pub operations: AtomicUsize,
    pub skip_queue: AtomicBool,
    pub close_lock: tokio::sync::Mutex<()>,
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
            operations: AtomicUsize::new(0),
            skip_queue: AtomicBool::new(false),
            close_lock: tokio::sync::Mutex::new(()),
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
    sessions: Mutex<BTreeMap<usize, Arc<Session>>>,
    next: AtomicUsize,
    pub mounting: Mutex<()>,
    pub opening: tokio::sync::Mutex<()>,
    pub exiting: AtomicBool,
    /// Canal para responder ao login do Telegram (código ou senha).
    pub login: Mutex<Option<std::sync::mpsc::Sender<String>>>,
    /// Aviso do início automático para a interface mostrar.
    pub notice: Mutex<Option<String>>,
}

/// Mantém a sessão viva inclusive durante cópias em segundo plano.
pub struct Operation(Arc<Session>);

impl std::ops::Deref for Operation {
    type Target = Session;
    fn deref(&self) -> &Session { &self.0 }
}

impl Drop for Operation {
    fn drop(&mut self) { self.0.operations.fetch_sub(1, Ordering::AcqRel); }
}

impl AppState {
    pub fn has_session(&self) -> bool {
        !self.sessions.lock().unwrap().is_empty()
    }

    pub fn all(&self) -> Vec<(usize, Arc<Session>)> {
        self.sessions.lock().unwrap().iter().map(|(&id,s)| (id,Arc::clone(s))).collect()
    }

    pub fn peek(&self, id: usize) -> Option<Arc<Session>> {
        self.sessions.lock().unwrap().get(&id).cloned()
    }

    // O mesmo mutex protege a admissão de operações e a transição para fechamento.
    pub fn current(&self, id: usize) -> CmdResult<Operation> {
        let map = self.sessions.lock().unwrap();
        let s = map.get(&id).filter(|s| !s.closing.load(Ordering::Acquire))
            .ok_or_else(|| CmdError::new("notOpen", "sessão encerrada ou em fechamento"))?;
        s.operations.fetch_add(1, Ordering::AcqRel);
        Ok(Operation(Arc::clone(s)))
    }

    pub fn begin_close(&self, id: usize, force: bool) -> Option<Arc<Session>> {
        let map = self.sessions.lock().unwrap();
        let s = map.get(&id)?;
        s.closing.store(true, Ordering::Release);
        if force { s.skip_queue.store(true, Ordering::Release); }
        Some(Arc::clone(s))
    }

    pub fn install(&self, s: Session) -> CmdResult<usize> {
        let mut map = self.sessions.lock().unwrap();
        if map.values().any(|other| other.repo == s.repo) {
            return Err(CmdError::new("busy", "repositório já aberto"));
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        map.insert(id, Arc::new(s));
        Ok(id)
    }

    pub fn remove(&self, id: usize) {
        self.sessions.lock().unwrap().remove(&id);
    }
}
