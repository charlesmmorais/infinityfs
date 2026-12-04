//! Camada portátil do sistema de arquivos virtual.
//!
//! Não depende do WinFsp: o adaptador do Windows (e, no futuro, o do FUSE)
//! só traduz chamadas para esta API. Assim a lógica é testável em qualquer
//! plataforma.
//!
//! ## Modelo de escrita
//!
//! Escrever direto no backend não é viável (blocos são imutáveis e o envio
//! é lento). Então:
//!
//! 1. Na primeira escrita, o arquivo é materializado num arquivo de preparo
//!    local (`staging/`). Leituras e escritas passam a usar esse arquivo.
//! 2. Quando o último handle é fechado, o arquivo de preparo vira um
//!    *snapshot* imutável e entra na fila de envio (registrada no SQLite,
//!    para sobreviver a quedas). Enquanto isso, leituras usam o snapshot.
//! 3. Uma tarefa em segundo plano envia os blocos e confirma o arquivo no
//!    índice; só então o snapshot é apagado.
//!
//! Se o arquivo for escrito de novo durante o envio, o snapshot é copiado
//! para um novo arquivo de preparo e o envio antigo é descartado ao terminar
//! (o mais recente sempre vence).

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use infinityfs_core::metadata::now;
use infinityfs_core::{file_name, normalize_path, parent_of, ChunkMap, Engine, Error, FileEntry, Node, Result};
use tokio::runtime::Handle as RtHandle;
use tokio::sync::mpsc;

/// Atributos de um item, no formato que os adaptadores precisam.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attr {
    pub is_dir: bool,
    pub size: u64,
    /// Segundos desde a época Unix.
    pub created: i64,
    pub modified: i64,
}

impl Attr {
    fn dir(created: i64, modified: i64) -> Self {
        Self { is_dir: true, size: 0, created, modified }
    }
}

enum FileState {
    /// Conteúdo está no backend; o mapa de blocos é carregado na primeira leitura.
    Remote { entry: FileEntry, map: Option<Arc<ChunkMap>> },
    /// Sendo editado num arquivo de preparo local.
    Local { file: File, path: PathBuf, size: u64, created: i64, modified: i64 },
    /// Fechado e aguardando/enviando para o backend. `snapshot` é só leitura.
    Uploading { snapshot: PathBuf, size: u64, created: i64, modified: i64, job: u64 },
}

/// Um arquivo aberto (ou com envio pendente). Compartilhado por todos os handles do mesmo caminho.
pub struct OpenFile {
    path: Mutex<String>,
    state: Mutex<FileState>,
    handles: AtomicUsize,
    deleted: AtomicBool,
    /// Fim da última leitura remota, para detectar leitura sequencial.
    read_end: AtomicU64,
}

impl OpenFile {
    pub fn path(&self) -> String {
        self.path.lock().unwrap().clone()
    }
}

/// Handle devolvido aos adaptadores.
pub enum Handle {
    Dir { path: Mutex<String> },
    File(Arc<OpenFile>),
}

impl Handle {
    pub fn path(&self) -> String {
        match self {
            Handle::Dir { path } => path.lock().unwrap().clone(),
            Handle::File(f) => f.path(),
        }
    }

    pub fn is_dir(&self) -> bool {
        matches!(self, Handle::Dir { .. })
    }
}

struct Job {
    id: u64,
    snapshot: PathBuf,
    file: Arc<OpenFile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeStats {
    pub total_bytes: u64,
    pub used_bytes: u64,
}

pub struct Vfs {
    engine: Arc<Engine>,
    rt: RtHandle,
    staging: PathBuf,
    open: Mutex<HashMap<String, Arc<OpenFile>>>,
    tx: mpsc::UnboundedSender<Job>,
    next_id: AtomicU64,
    in_flight: Arc<(Mutex<usize>, Condvar)>,
    capacity: u64,
    readahead: AtomicUsize,
}

/// Chave da tabela de arquivos abertos: comparação sem caixa (só ASCII, como o SQLite).
fn key(path: &str) -> String {
    path.to_ascii_lowercase()
}

fn same_dir(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn is_under(path: &str, dir: &str) -> bool {
    let prefix = if dir == "/" { "/".to_string() } else { format!("{dir}/") };
    path.len() > prefix.len() && path.get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(&prefix))
}

impl Vfs {
    /// Cria a camada virtual. `staging` guarda arquivos em edição e snapshots
    /// aguardando envio. `capacity` é o tamanho anunciado ao sistema
    /// (o backend não tem limite real). Envios pendentes de uma execução
    /// anterior são retomados.
    pub fn new(engine: Arc<Engine>, rt: RtHandle, staging: PathBuf, capacity: u64) -> Result<Arc<Self>> {
        std::fs::create_dir_all(&staging)?;
        let (tx, rx) = mpsc::unbounded_channel();
        let vfs = Arc::new(Self {
            engine,
            rt: rt.clone(),
            staging,
            open: Mutex::new(HashMap::new()),
            tx,
            next_id: AtomicU64::new(1),
            in_flight: Arc::new((Mutex::new(0), Condvar::new())),
            capacity,
            readahead: AtomicUsize::new(crate::DEFAULT_READAHEAD),
        });
        rt.spawn(uploader(Arc::downgrade(&vfs), rx));
        vfs.resume_pending()?;
        Ok(vfs)
    }

    pub fn engine(&self) -> &Arc<Engine> {
        &self.engine
    }

    /// Quantos blocos à frente baixar quando um arquivo remoto é lido em
    /// sequência (0 desliga a pré-busca).
    pub fn set_readahead(&self, chunks: usize) {
        self.readahead.store(chunks, Ordering::Relaxed);
    }

    fn table(&self) -> MutexGuard<'_, HashMap<String, Arc<OpenFile>>> {
        self.open.lock().unwrap()
    }

    fn new_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    fn block_on<F: std::future::Future>(&self, f: F) -> F::Output {
        self.rt.block_on(f)
    }

    fn resume_pending(&self) -> Result<()> {
        let pending = self.engine.meta().list_pending()?;
        for p in pending {
            let snapshot = PathBuf::from(&p.snapshot);
            let Ok(meta) = std::fs::metadata(&snapshot) else {
                eprintln!("[infinityfs] snapshot perdido, envio de {} descartado", p.path);
                self.engine.meta().remove_pending(&p.snapshot)?;
                continue;
            };
            let job = self.new_id();
            let ts = now();
            let file = Arc::new(OpenFile {
                path: Mutex::new(p.path.clone()),
                state: Mutex::new(FileState::Uploading { snapshot: snapshot.clone(), size: meta.len(), created: ts, modified: ts, job }),
                handles: AtomicUsize::new(0),
                deleted: AtomicBool::new(false),
                read_end: AtomicU64::new(0),
            });
            self.table().insert(key(&p.path), Arc::clone(&file));
            self.enqueue(Job { id: job, snapshot, file });
        }
        Ok(())
    }

    fn enqueue(&self, job: Job) {
        *self.in_flight.0.lock().unwrap() += 1;
        let _ = self.tx.send(job);
    }

    /// Número de arquivos ainda aguardando envio.
    pub fn pending_uploads(&self) -> usize {
        *self.in_flight.0.lock().unwrap()
    }

    /// Arquivos aguardando ou em envio: (caminho, tamanho).
    pub fn upload_queue(&self) -> Vec<(String, u64)> {
        let files: Vec<Arc<OpenFile>> = self.table().values().cloned().collect();
        let mut out: Vec<(String, u64)> = files
            .iter()
            .filter(|f| !f.deleted.load(Ordering::Acquire))
            .filter_map(|f| match &*f.state.lock().unwrap() {
                FileState::Uploading { size, .. } => Some((f.path(), *size)),
                _ => None,
            })
            .collect();
        out.sort();
        out
    }

    /// Bloqueia até que todos os envios terminem (ou o tempo acabe).
    /// Devolve `true` se a fila esvaziou.
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let (lock, cv) = &*self.in_flight;
        let guard = lock.lock().unwrap();
        let (guard, _) = cv.wait_timeout_while(guard, timeout, |n| *n > 0).unwrap();
        *guard == 0
    }

    pub fn volume_stats(&self) -> VolumeStats {
        let used = self.engine.meta().stats().map(|s| s.logical_bytes).unwrap_or(0);
        VolumeStats { total_bytes: self.capacity.max(used), used_bytes: used }
    }

    // ---- consulta --------------------------------------------------------------

    fn file_attr(f: &OpenFile) -> Attr {
        match &*f.state.lock().unwrap() {
            FileState::Remote { entry, .. } => Attr { is_dir: false, size: entry.size, created: entry.created, modified: entry.modified },
            FileState::Local { size, created, modified, .. } | FileState::Uploading { size, created, modified, .. } => {
                Attr { is_dir: false, size: *size, created: *created, modified: *modified }
            }
        }
    }

    fn open_file(&self, path: &str) -> Option<Arc<OpenFile>> {
        self.table().get(&key(path)).filter(|f| !f.deleted.load(Ordering::Acquire)).cloned()
    }

    /// Atributos de um caminho, considerando arquivos em edição.
    pub fn stat(&self, path: &str) -> Result<Attr> {
        let path = normalize_path(path)?;
        if let Some(f) = self.open_file(&path) {
            return Ok(Self::file_attr(&f));
        }
        match self.engine.meta().lookup(&path)? {
            Some(Node::File(e)) => Ok(Attr { is_dir: false, size: e.size, created: e.created, modified: e.modified }),
            Some(Node::Dir(d)) => Ok(Attr::dir(d.created, d.modified)),
            None => Err(Error::NotFound(path)),
        }
    }

    /// Conteúdo de uma pasta: (nome, atributos).
    pub fn list(&self, dir: &str) -> Result<Vec<(String, Attr)>> {
        let dir = normalize_path(dir)?;
        let nodes = self.engine.meta().list_dir(&dir)?;
        let mut out: Vec<(String, Attr)> = Vec::with_capacity(nodes.len());
        let mut index: HashMap<String, usize> = HashMap::new();
        for n in nodes {
            let attr = match &n {
                Node::File(e) => Attr { is_dir: false, size: e.size, created: e.created, modified: e.modified },
                Node::Dir(d) => Attr::dir(d.created, d.modified),
            };
            index.insert(key(n.name()), out.len());
            out.push((n.name().to_owned(), attr));
        }
        // Arquivos em edição: atualizam tamanhos ou aparecem antes de existirem no índice.
        let open: Vec<Arc<OpenFile>> = self.table().values().cloned().collect();
        for f in open {
            let p = f.path();
            if f.deleted.load(Ordering::Acquire) || parent_of(&p).is_none_or(|parent| !same_dir(parent, &dir)) {
                continue;
            }
            let attr = Self::file_attr(&f);
            match index.get(&key(file_name(&p))) {
                Some(&i) => out[i].1 = attr,
                None => out.push((file_name(&p).to_owned(), attr)),
            }
        }
        Ok(out)
    }

    // ---- abertura e criação ----------------------------------------------------

    fn attach(&self, path: &str, make: impl FnOnce() -> Result<FileState>) -> Result<Arc<OpenFile>> {
        let mut table = self.table();
        if let Some(f) = table.get(&key(path)).filter(|f| !f.deleted.load(Ordering::Acquire)) {
            f.handles.fetch_add(1, Ordering::AcqRel);
            return Ok(Arc::clone(f));
        }
        let f = Arc::new(OpenFile {
            path: Mutex::new(path.to_owned()),
            state: Mutex::new(make()?),
            handles: AtomicUsize::new(1),
            deleted: AtomicBool::new(false),
            read_end: AtomicU64::new(0),
        });
        table.insert(key(path), Arc::clone(&f));
        Ok(f)
    }

    /// Abre um arquivo ou pasta existente.
    pub fn open(&self, path: &str) -> Result<Handle> {
        let path = normalize_path(path)?;
        if let Some(f) = self.open_file(&path) {
            f.handles.fetch_add(1, Ordering::AcqRel);
            return Ok(Handle::File(f));
        }
        match self.engine.meta().lookup(&path)? {
            Some(Node::Dir(d)) => Ok(Handle::Dir { path: Mutex::new(d.path) }),
            Some(Node::File(e)) => {
                let stored = e.path.clone();
                Ok(Handle::File(self.attach(&stored, || Ok(FileState::Remote { entry: e, map: None }))?))
            }
            None => Err(Error::NotFound(path)),
        }
    }

    /// Normaliza `path` e troca a pasta-mãe pela grafia guardada no índice.
    /// Num volume sem distinção de caixa, o WinFsp entrega as pastas do caminho
    /// em MAIÚSCULAS (só o último nome vem como o usuário digitou); sem isto,
    /// `/Docs/a.txt` seria gravado como `/DOCS/a.txt`.
    fn canonical(&self, path: &str) -> Result<String> {
        let path = normalize_path(path)?;
        let (Some(parent), Some(name)) = (parent_of(&path), path.rsplit('/').next()) else { return Ok(path) };
        if parent == "/" {
            return Ok(path);
        }
        match self.engine.meta().lookup(parent)? {
            Some(Node::Dir(d)) => Ok(format!("{}/{name}", d.path)),
            _ => Ok(path),
        }
    }

    fn check_parent(&self, path: &str) -> Result<()> {
        let parent = parent_of(path).ok_or_else(|| Error::InvalidPath(path.to_owned()))?;
        match self.stat(parent) {
            Ok(a) if a.is_dir => Ok(()),
            Ok(_) => Err(Error::NotADirectory(parent.to_owned())),
            Err(Error::NotFound(_)) => Err(Error::NotFound(parent.to_owned())),
            Err(e) => Err(e),
        }
    }

    fn new_staging(&self) -> Result<(File, PathBuf)> {
        let path = self.staging.join(format!("{}-{}.edit", std::process::id(), self.new_id()));
        let file = OpenOptions::new().read(true).write(true).create_new(true).open(&path)?;
        Ok((file, path))
    }

    /// Cria um arquivo novo e vazio.
    pub fn create_file(&self, path: &str) -> Result<Handle> {
        let path = self.canonical(path)?;
        self.check_parent(&path)?;
        if self.stat(&path).is_ok() {
            return Err(Error::AlreadyExists(path));
        }
        let (file, staging) = self.new_staging()?;
        let ts = now();
        let f = self.attach(&path, || Ok(FileState::Local { file, path: staging, size: 0, created: ts, modified: ts }))?;
        Ok(Handle::File(f))
    }

    /// Cria uma pasta.
    pub fn mkdir(&self, path: &str) -> Result<Handle> {
        let path = self.canonical(path)?;
        self.check_parent(&path)?;
        if self.stat(&path).is_ok() {
            return Err(Error::AlreadyExists(path));
        }
        let d = self.engine.meta().mkdir(&path)?;
        Ok(Handle::Dir { path: Mutex::new(d.path) })
    }

    pub fn attr(&self, h: &Handle) -> Result<Attr> {
        match h {
            Handle::File(f) => Ok(Self::file_attr(f)),
            Handle::Dir { .. } => self.stat(&h.path()),
        }
    }

    // ---- leitura e escrita -----------------------------------------------------

    pub fn read(&self, h: &Handle, offset: u64, buf: &mut [u8]) -> Result<usize> {
        let Handle::File(f) = h else { return Err(Error::IsDirectory(h.path())) };
        let map = {
            let mut state = f.state.lock().unwrap();
            match &mut *state {
                FileState::Local { file, .. } => return read_at(file, offset, buf),
                FileState::Uploading { snapshot, .. } => {
                    let file = File::open(snapshot)?;
                    return read_at(&file, offset, buf);
                }
                FileState::Remote { entry, map } => match map {
                    Some(m) => Arc::clone(m),
                    None => {
                        let m = Arc::new(self.engine.chunk_map(entry)?);
                        *map = Some(Arc::clone(&m));
                        m
                    }
                },
            }
        };
        // Leitura sequencial (continua de onde a anterior parou): começa a
        // baixar os próximos blocos enquanto este é lido.
        let ahead = self.readahead.load(Ordering::Relaxed);
        if ahead > 0 && f.read_end.load(Ordering::Relaxed) == offset {
            self.engine.prefetch(&self.rt, &map, offset, ahead);
        }
        // Leitura remota sem segurar o lock do arquivo.
        let n = self.block_on(self.engine.read_at(&map, offset, buf))?;
        f.read_end.store(offset + n as u64, Ordering::Relaxed);
        Ok(n)
    }

    /// Garante que o arquivo esteja em edição local e devolve o estado travado.
    fn make_local<'a>(&self, f: &'a OpenFile) -> Result<MutexGuard<'a, FileState>> {
        let mut state = f.state.lock().unwrap();
        let (file, staging) = match &*state {
            FileState::Local { .. } => return Ok(state),
            FileState::Uploading { snapshot, .. } => {
                let (file, staging) = self.new_staging()?;
                drop(file);
                std::fs::copy(snapshot, &staging)?;
                let file = OpenOptions::new().read(true).write(true).open(&staging)?;
                (file, staging)
            }
            FileState::Remote { entry, .. } => {
                let (file, staging) = self.new_staging()?;
                let path = entry.path.clone();
                let mut out = tokio::fs::File::from_std(file.try_clone()?);
                self.block_on(self.engine.get_writer(&path, &mut out))?;
                (file, staging)
            }
        };
        let (size, created) = match &*state {
            FileState::Remote { entry, .. } => (entry.size, entry.created),
            FileState::Uploading { size, created, .. } => (*size, *created),
            FileState::Local { .. } => unreachable!(),
        };
        *state = FileState::Local { file, path: staging, size, created, modified: now() };
        Ok(state)
    }

    /// Escreve em `offset` (ou no fim, se `append`). Devolve o novo tamanho.
    pub fn write(&self, h: &Handle, offset: u64, data: &[u8], append: bool) -> Result<u64> {
        let Handle::File(f) = h else { return Err(Error::IsDirectory(h.path())) };
        let mut state = self.make_local(f)?;
        let FileState::Local { file, size, modified, .. } = &mut *state else { unreachable!() };
        let offset = if append { *size } else { offset };
        write_at(file, offset, data)?;
        *size = (*size).max(offset + data.len() as u64);
        *modified = now();
        Ok(*size)
    }

    /// Trunca ou estende o arquivo.
    pub fn set_size(&self, h: &Handle, new_size: u64) -> Result<()> {
        let Handle::File(f) = h else { return Err(Error::IsDirectory(h.path())) };
        // Truncar para zero não precisa baixar o conteúdo antigo.
        if new_size == 0 {
            let mut state = f.state.lock().unwrap();
            if !matches!(&*state, FileState::Local { .. }) {
                let created = match &*state {
                    FileState::Remote { entry, .. } => entry.created,
                    FileState::Uploading { created, .. } => *created,
                    FileState::Local { .. } => unreachable!(),
                };
                let (file, path) = self.new_staging()?;
                *state = FileState::Local { file, path, size: 0, created, modified: now() };
                return Ok(());
            }
        }
        let mut state = self.make_local(f)?;
        let FileState::Local { file, size, modified, .. } = &mut *state else { unreachable!() };
        file.set_len(new_size)?;
        *size = new_size;
        *modified = now();
        Ok(())
    }

    // ---- fechamento, remoção e renomeação ---------------------------------------

    /// Fecha um handle. No último handle de um arquivo editado, agenda o envio.
    pub fn close(&self, h: Handle) -> Result<()> {
        let Handle::File(f) = h else { return Ok(()) };
        let mut table = self.table();
        if f.handles.fetch_sub(1, Ordering::AcqRel) != 1 {
            return Ok(());
        }
        let path = f.path();
        if f.deleted.load(Ordering::Acquire) {
            if let FileState::Local { path: staging, .. } = &*f.state.lock().unwrap() {
                let _ = std::fs::remove_file(staging);
            }
            return Ok(());
        }
        let mut state = f.state.lock().unwrap();
        match &*state {
            FileState::Remote { .. } => {
                table.remove(&key(&path));
            }
            FileState::Uploading { .. } => {} // continua na tabela até o envio terminar
            FileState::Local { path: staging, size, created, modified, .. } => {
                let snapshot = staging.clone();
                let (size, created, modified) = (*size, *created, *modified);
                let job = self.new_id();
                // Troca o estado (fechando o arquivo de preparo) antes de registrar.
                *state = FileState::Uploading { snapshot: snapshot.clone(), size, created, modified, job };
                drop(state);
                self.engine.meta().add_pending(&snapshot.to_string_lossy(), &path)?;
                drop(table);
                self.enqueue(Job { id: job, snapshot, file: Arc::clone(&f) });
            }
        }
        Ok(())
    }

    /// Verifica se o item pode ser apagado (pasta precisa estar vazia).
    pub fn can_delete(&self, h: &Handle) -> Result<()> {
        if let Handle::Dir { .. } = h {
            let path = h.path();
            if path == "/" {
                return Err(Error::InvalidPath("a raiz não pode ser removida".into()));
            }
            if !self.list(&path)?.is_empty() {
                return Err(Error::DirectoryNotEmpty(path));
            }
        }
        Ok(())
    }

    /// Apaga o item do handle (chamado no fechamento, quando o Windows pede exclusão).
    pub fn delete(&self, h: &Handle) -> Result<()> {
        match h {
            Handle::Dir { .. } => {
                self.can_delete(h)?;
                self.engine.meta().rmdir(&h.path())
            }
            Handle::File(f) => {
                let path = f.path();
                {
                    let mut table = self.table();
                    f.deleted.store(true, Ordering::Release);
                    if table.get(&key(&path)).is_some_and(|x| Arc::ptr_eq(x, f)) {
                        table.remove(&key(&path));
                    }
                }
                if let FileState::Uploading { snapshot, .. } = &*f.state.lock().unwrap() {
                    let _ = self.engine.meta().remove_pending(&snapshot.to_string_lossy());
                }
                self.engine.meta().delete_file(&path)?;
                Ok(())
            }
        }
    }

    /// Renomeia/move o item do handle.
    pub fn rename(&self, h: &Handle, new_path: &str, replace: bool) -> Result<()> {
        let src = h.path();
        let dst = self.canonical(new_path)?;
        self.check_parent(&dst)?;
        let mut table = self.table();
        let same = src.eq_ignore_ascii_case(&dst);

        if !same {
            // Destino aberto em edição (ainda não no índice) ocupa o nome.
            if let Some(other) = table.get(&key(&dst)).filter(|o| !o.deleted.load(Ordering::Acquire)).cloned() {
                if !replace || h.is_dir() {
                    return Err(Error::AlreadyExists(dst));
                }
                other.deleted.store(true, Ordering::Release);
                table.remove(&key(&dst));
            }
        }

        match h {
            Handle::Dir { path } => {
                self.engine.meta().rename(&src, &dst, false)?;
                *path.lock().unwrap() = dst.clone();
                // Atualiza arquivos abertos dentro da pasta.
                let moved: Vec<String> = table.keys().filter(|k| is_under(k, &key(&src))).cloned().collect();
                for k in moved {
                    if let Some(f) = table.remove(&k) {
                        let old = f.path();
                        let new = format!("{dst}{}", &old[src.len()..]);
                        self.retarget(&f, &new)?;
                        table.insert(key(&new), f);
                    }
                }
            }
            Handle::File(f) => {
                let in_index = self.engine.meta().get_file(&src)?.is_some();
                if in_index {
                    self.engine.meta().rename(&src, &dst, replace)?;
                } else if !same {
                    match self.engine.meta().lookup(&dst)? {
                        Some(Node::Dir(_)) => return Err(Error::AlreadyExists(dst)),
                        Some(Node::File(_)) if !replace => return Err(Error::AlreadyExists(dst)),
                        Some(Node::File(_)) => {
                            self.engine.meta().delete_file(&dst)?;
                        }
                        None => {}
                    }
                }
                if let Some(x) = table.remove(&key(&src)) {
                    debug_assert!(Arc::ptr_eq(&x, f));
                }
                self.retarget(f, &dst)?;
                table.insert(key(&dst), Arc::clone(f));
            }
        }
        Ok(())
    }

    fn retarget(&self, f: &OpenFile, new_path: &str) -> Result<()> {
        *f.path.lock().unwrap() = new_path.to_owned();
        if let FileState::Uploading { snapshot, .. } = &*f.state.lock().unwrap() {
            self.engine.meta().update_pending_path(&snapshot.to_string_lossy(), new_path)?;
        }
        Ok(())
    }

    // ---- envio em segundo plano ---------------------------------------------------

    /// Conclui um envio: confirma no índice e libera o snapshot, a menos que o
    /// arquivo tenha sido apagado ou editado de novo nesse meio-tempo.
    fn finish_upload(&self, job: &Job, up: &infinityfs_core::Upload) -> Result<()> {
        let mut table = self.table();
        let mut state = job.file.state.lock().unwrap();
        let current = matches!(&*state, FileState::Uploading { job: id, .. } if *id == job.id);
        let deleted = job.file.deleted.load(Ordering::Acquire);
        if current && !deleted {
            let path = job.file.path();
            let entry = self.engine.commit(&path, up)?;
            *state = FileState::Remote { entry, map: None };
            if job.file.handles.load(Ordering::Acquire) == 0
                && table.get(&key(&path)).is_some_and(|x| Arc::ptr_eq(x, &job.file))
            {
                table.remove(&key(&path));
            }
        }
        drop(state);
        drop(table);
        self.engine.meta().remove_pending(&job.snapshot.to_string_lossy())?;
        let _ = std::fs::remove_file(&job.snapshot);
        Ok(())
    }
}

async fn uploader(vfs: std::sync::Weak<Vfs>, mut rx: mpsc::UnboundedReceiver<Job>) {
    while let Some(job) = rx.recv().await {
        let mut attempt = 0u32;
        loop {
            let Some(vfs) = vfs.upgrade() else { return };
            let skip = job.file.deleted.load(Ordering::Acquire)
                || !matches!(&*job.file.state.lock().unwrap(), FileState::Uploading { job: id, .. } if *id == job.id);
            let result = if skip {
                // Editado de novo ou apagado: este snapshot não vale mais.
                let _ = vfs.engine.meta().remove_pending(&job.snapshot.to_string_lossy());
                let _ = std::fs::remove_file(&job.snapshot);
                Ok(())
            } else {
                let path = job.file.path();
                match tokio::fs::File::open(&job.snapshot).await {
                    Ok(file) => {
                        let size = file.metadata().await.map(|m| m.len()).unwrap_or(0);
                        match vfs.engine.upload_tracked(file, &path, size).await {
                            Ok(up) => {
                                let r = vfs.finish_upload(&job, &up);
                                if r.is_ok() {
                                    vfs.engine.activity().info(format!(
                                        "Enviado {path} ({} bloco(s), {} reaproveitado(s))",
                                        up.stats.chunks, up.stats.deduplicated
                                    ));
                                }
                                r
                            }
                            Err(e) => Err(e),
                        }
                    }
                    Err(e) => Err(Error::Io(e)),
                }
            };
            match result {
                Ok(()) => {
                    let (lock, cv) = &*vfs.in_flight;
                    *lock.lock().unwrap() -= 1;
                    cv.notify_all();
                    break;
                }
                Err(e) => {
                    attempt += 1;
                    let wait = Duration::from_secs((2u64.pow(attempt.min(6))).min(60));
                    let msg = format!("falha ao enviar {} (tentativa {attempt}): {e}; nova tentativa em {wait:?}", job.file.path());
                    eprintln!("[infinityfs] {msg}");
                    vfs.engine.activity().warn(msg);
                    drop(vfs);
                    tokio::time::sleep(wait).await;
                }
            }
        }
    }
}

#[cfg(windows)]
fn read_at(file: &File, offset: u64, buf: &mut [u8]) -> Result<usize> {
    use std::os::windows::fs::FileExt;
    let mut done = 0;
    while done < buf.len() {
        let n = file.seek_read(&mut buf[done..], offset + done as u64)?;
        if n == 0 {
            break;
        }
        done += n;
    }
    Ok(done)
}

#[cfg(windows)]
fn write_at(file: &File, offset: u64, data: &[u8]) -> Result<()> {
    use std::os::windows::fs::FileExt;
    let mut done = 0;
    while done < data.len() {
        done += file.seek_write(&data[done..], offset + done as u64)?;
    }
    Ok(())
}

#[cfg(unix)]
fn read_at(file: &File, offset: u64, buf: &mut [u8]) -> Result<usize> {
    use std::os::unix::fs::FileExt;
    let mut done = 0;
    while done < buf.len() {
        let n = file.read_at(&mut buf[done..], offset + done as u64)?;
        if n == 0 {
            break;
        }
        done += n;
    }
    Ok(done)
}

#[cfg(unix)]
fn write_at(file: &File, offset: u64, data: &[u8]) -> Result<()> {
    use std::os::unix::fs::FileExt;
    file.write_all_at(data, offset)?;
    Ok(())
}

/// Diretório padrão de preparo dentro do repositório.
pub fn staging_dir(repo: &Path) -> PathBuf {
    repo.join("staging")
}
