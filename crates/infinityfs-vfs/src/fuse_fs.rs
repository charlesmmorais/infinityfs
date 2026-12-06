//! Adaptador FUSE (Linux e macOS/macFUSE): expõe a [`Vfs`] como um ponto de montagem.
//!
//! O FUSE fala em *inodes* (números), a `Vfs` em caminhos. Este módulo mantém a
//! tradução nos dois sentidos e atualiza os caminhos em renomeações. Os nomes
//! seguem as regras do índice: **sem distinção de maiúsculas/minúsculas**
//! (`Foto.jpg` e `foto.jpg` são o mesmo arquivo), como no Windows.
//!
//! Toda a lógica (edição local, envio em segundo plano, cache, pré-busca) está
//! na `Vfs`; aqui só há tradução de chamadas e de erros.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fuser::{
    BackgroundSession, Config, Errno, FileAttr, FileHandle, FileType, Filesystem, FopenFlags, Generation, INodeNo,
    LockOwner, MountOption, OpenFlags, Owner, RenameFlags, ReplyAttr, ReplyCreate, ReplyData, ReplyDirectory,
    ReplyEmpty, ReplyEntry, ReplyOpen, ReplyStatfs, ReplyWrite, Request, TimeOrNow, WriteFlags,
};
use infinityfs_core::{normalize_path, Error};

use crate::vfs::{Attr, Handle, Vfs};

/// Por quanto tempo o kernel pode guardar atributos e nomes. Só nós alteramos
/// o sistema de arquivos, então um valor curto basta.
const TTL: Duration = Duration::from_secs(1);
const BLOCK: u64 = 4096;

fn errno(e: &Error) -> Errno {
    match e {
        Error::NotFound(_) => Errno::ENOENT,
        Error::AlreadyExists(_) => Errno::EEXIST,
        Error::IsDirectory(_) => Errno::EISDIR,
        Error::NotADirectory(_) => Errno::ENOTDIR,
        Error::DirectoryNotEmpty(_) => Errno::ENOTEMPTY,
        Error::InvalidPath(_) => Errno::EINVAL,
        Error::WrongPassphrase | Error::Locked(_) => Errno::EACCES,
        _ => Errno::EIO,
    }
}

/// Converte `Result` em resposta de erro, registrando falhas inesperadas.
macro_rules! tri {
    ($reply:expr, $e:expr) => {
        match $e {
            Ok(v) => v,
            Err(err) => {
                let code = errno(&err);
                if code == Errno::EIO {
                    eprintln!("[infinityfs] erro: {err}");
                }
                $reply.error(code);
                return;
            }
        }
    };
}

/// Tabela inode ↔ caminho. Inodes nunca são reaproveitados enquanto montado.
struct Inodes {
    paths: HashMap<u64, String>,
    /// Chave em minúsculas (o índice não distingue caixa).
    by_path: HashMap<String, u64>,
    next: u64,
}

impl Inodes {
    fn new() -> Self {
        let mut t = Self { paths: HashMap::new(), by_path: HashMap::new(), next: 2 };
        t.paths.insert(1, "/".into());
        t.by_path.insert("/".into(), 1);
        t
    }

    fn path(&self, ino: INodeNo) -> Result<String, Errno> {
        self.paths.get(&ino.0).cloned().ok_or(Errno::ENOENT)
    }

    fn ino(&mut self, path: &str) -> u64 {
        let k = path.to_ascii_lowercase();
        if let Some(&i) = self.by_path.get(&k) {
            // Mantém a grafia mais recente.
            self.paths.insert(i, path.to_owned());
            return i;
        }
        let i = self.next;
        self.next += 1;
        self.paths.insert(i, path.to_owned());
        self.by_path.insert(k, i);
        i
    }

    fn remove(&mut self, path: &str) {
        if let Some(i) = self.by_path.remove(&path.to_ascii_lowercase()) {
            self.paths.remove(&i);
        }
    }

    /// Atualiza `src` e tudo abaixo dele para `dst`.
    fn rename(&mut self, src: &str, dst: &str) {
        if !src.eq_ignore_ascii_case(dst) {
            self.remove(dst);
        }
        let src_key = src.to_ascii_lowercase();
        let prefix = format!("{src_key}/");
        let moved: Vec<(String, u64)> = self
            .by_path
            .iter()
            .filter(|(k, _)| **k == src_key || k.starts_with(&prefix))
            .map(|(k, i)| (k.clone(), *i))
            .collect();
        for (k, i) in moved {
            self.by_path.remove(&k);
            let old = &self.paths[&i];
            let new = format!("{dst}{}", &old[src.len()..]);
            self.by_path.insert(new.to_ascii_lowercase(), i);
            self.paths.insert(i, new);
        }
    }
}

// Trocar dois nomes de lugar e "whiteout" não são suportados; "não substituir" é.
#[cfg(target_os = "linux")]
const UNSUPPORTED_RENAME: RenameFlags = RenameFlags::RENAME_EXCHANGE.union(RenameFlags::RENAME_WHITEOUT);
#[cfg(target_os = "linux")]
const NOREPLACE: RenameFlags = RenameFlags::RENAME_NOREPLACE;
#[cfg(target_os = "macos")]
const UNSUPPORTED_RENAME: RenameFlags = RenameFlags::RENAME_SWAP;
#[cfg(target_os = "macos")]
const NOREPLACE: RenameFlags = RenameFlags::RENAME_EXCL;

fn join(parent: &str, name: &OsStr) -> Result<String, Errno> {
    let name = name.to_str().ok_or(Errno::EINVAL)?;
    let p = if parent == "/" { format!("/{name}") } else { format!("{parent}/{name}") };
    normalize_path(&p).map_err(|e| errno(&e))
}

fn time(secs: i64) -> SystemTime {
    if secs >= 0 {
        UNIX_EPOCH + Duration::from_secs(secs as u64)
    } else {
        UNIX_EPOCH
    }
}

pub struct InfinityFuse {
    vfs: Arc<Vfs>,
    inodes: Mutex<Inodes>,
    handles: Mutex<HashMap<u64, Arc<Handle>>>,
    next_fh: AtomicU64,
    uid: u32,
    gid: u32,
}

impl InfinityFuse {
    pub fn new(vfs: Arc<Vfs>) -> Self {
        // Os arquivos aparecem como do usuário que montou.
        let (uid, gid) = std::fs::metadata("/proc/self").map(|m| (m.uid(), m.gid())).unwrap_or((0, 0));
        Self {
            vfs,
            inodes: Mutex::new(Inodes::new()),
            handles: Mutex::new(HashMap::new()),
            next_fh: AtomicU64::new(1),
            uid,
            gid,
        }
    }

    fn path(&self, ino: INodeNo) -> Result<String, Errno> {
        self.inodes.lock().unwrap().path(ino)
    }

    fn attr(&self, ino: u64, a: &Attr) -> FileAttr {
        let (kind, perm, nlink) = if a.is_dir { (FileType::Directory, 0o755, 2) } else { (FileType::RegularFile, 0o644, 1) };
        FileAttr {
            ino: INodeNo(ino),
            size: a.size,
            blocks: a.size.div_ceil(512),
            atime: time(a.modified),
            mtime: time(a.modified),
            ctime: time(a.modified),
            crtime: time(a.created),
            kind,
            perm,
            nlink,
            uid: self.uid,
            gid: self.gid,
            rdev: 0,
            blksize: BLOCK as u32,
            flags: 0,
        }
    }

    /// Atributos e inode de um caminho.
    fn entry(&self, path: &str) -> Result<FileAttr, Error> {
        let a = self.vfs.stat(path)?;
        let ino = self.inodes.lock().unwrap().ino(path);
        Ok(self.attr(ino, &a))
    }

    fn keep(&self, h: Handle) -> FileHandle {
        let fh = self.next_fh.fetch_add(1, Ordering::Relaxed);
        self.handles.lock().unwrap().insert(fh, Arc::new(h));
        FileHandle(fh)
    }

    fn handle(&self, fh: FileHandle) -> Result<Arc<Handle>, Errno> {
        self.handles.lock().unwrap().get(&fh.0).cloned().ok_or(Errno::EBADF)
    }

    /// Fecha um handle guardado. Outra operação ainda em andamento pode estar
    /// segurando uma referência por um instante; nesse caso espera.
    fn drop_handle(&self, fh: FileHandle) -> Result<(), Error> {
        let Some(mut h) = self.handles.lock().unwrap().remove(&fh.0) else { return Ok(()) };
        loop {
            match Arc::try_unwrap(h) {
                Ok(h) => return self.vfs.close(h),
                Err(back) => {
                    h = back;
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
    }

    /// Executa `f` com um handle temporário do caminho.
    fn with_path<T>(&self, path: &str, f: impl FnOnce(&Handle) -> Result<T, Error>) -> Result<T, Error> {
        let h = self.vfs.open(path)?;
        let r = f(&h);
        let closed = self.vfs.close(h);
        let v = r?;
        closed?;
        Ok(v)
    }
}

impl Filesystem for InfinityFuse {
    fn lookup(&self, _req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEntry) {
        let path = match self.path(parent).and_then(|p| join(&p, name)) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        let attr = tri!(reply, self.entry(&path));
        reply.entry(&TTL, &attr, Generation(0));
    }

    fn getattr(&self, _req: &Request, ino: INodeNo, fh: Option<FileHandle>, reply: ReplyAttr) {
        // Com handle aberto, o tamanho vem do arquivo em edição.
        if let Some(h) = fh.and_then(|fh| self.handle(fh).ok()) {
            let a = tri!(reply, self.vfs.attr(&h));
            return reply.attr(&TTL, &self.attr(ino.0, &a));
        }
        let path = match self.path(ino) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        let a = tri!(reply, self.vfs.stat(&path));
        reply.attr(&TTL, &self.attr(ino.0, &a));
    }

    fn setattr(
        &self,
        _req: &Request,
        ino: INodeNo,
        _mode: Option<u32>,
        _uid: Option<u32>,
        _gid: Option<u32>,
        size: Option<u64>,
        _atime: Option<TimeOrNow>,
        _mtime: Option<TimeOrNow>,
        _ctime: Option<SystemTime>,
        fh: Option<FileHandle>,
        _crtime: Option<SystemTime>,
        _chgtime: Option<SystemTime>,
        _bkuptime: Option<SystemTime>,
        _flags: Option<fuser::BsdFileFlags>,
        _kill_suid_gid: bool,
        reply: ReplyAttr,
    ) {
        // Permissões, dono e datas não são guardados; só o tamanho importa.
        let path = match self.path(ino) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        let open = fh.and_then(|fh| self.handle(fh).ok());
        let attr = match (size, &open) {
            (Some(n), Some(h)) => self.vfs.set_size(h, n).and_then(|_| self.vfs.attr(h)),
            (Some(n), None) => self.with_path(&path, |h| {
                self.vfs.set_size(h, n)?;
                self.vfs.attr(h)
            }),
            (None, Some(h)) => self.vfs.attr(h),
            (None, None) => self.vfs.stat(&path),
        };
        let a = tri!(reply, attr);
        reply.attr(&TTL, &self.attr(ino.0, &a));
    }

    fn mkdir(
        &self,
        _req: &Request,
        parent: INodeNo,
        name: &OsStr,
        _mode: u32,
        _umask: u32,
        _owner: Owner,
        reply: ReplyEntry,
    ) {
        let path = match self.path(parent).and_then(|p| join(&p, name)) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        let h = tri!(reply, self.vfs.mkdir(&path));
        let _ = self.vfs.close(h);
        let attr = tri!(reply, self.entry(&path));
        reply.entry(&TTL, &attr, Generation(0));
    }

    fn unlink(&self, _req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        let path = match self.path(parent).and_then(|p| join(&p, name)) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        tri!(
            reply,
            self.with_path(&path, |h| {
                if h.is_dir() {
                    return Err(Error::IsDirectory(path.clone()));
                }
                self.vfs.delete(h)
            })
        );
        self.inodes.lock().unwrap().remove(&path);
        reply.ok();
    }

    fn rmdir(&self, _req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        let path = match self.path(parent).and_then(|p| join(&p, name)) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        tri!(
            reply,
            self.with_path(&path, |h| {
                if !h.is_dir() {
                    return Err(Error::NotADirectory(path.clone()));
                }
                self.vfs.delete(h)
            })
        );
        self.inodes.lock().unwrap().remove(&path);
        reply.ok();
    }

    fn rename(
        &self,
        _req: &Request,
        parent: INodeNo,
        name: &OsStr,
        newparent: INodeNo,
        newname: &OsStr,
        flags: RenameFlags,
        _owner: Option<Owner>,
        reply: ReplyEmpty,
    ) {
        if flags.intersects(UNSUPPORTED_RENAME) {
            return reply.error(Errno::EINVAL);
        }
        let paths = self
            .path(parent)
            .and_then(|p| join(&p, name))
            .and_then(|src| Ok((src, self.path(newparent).and_then(|p| join(&p, newname))?)));
        let (src, dst) = match paths {
            Ok(v) => v,
            Err(e) => return reply.error(e),
        };
        let replace = !flags.contains(NOREPLACE);
        tri!(reply, self.with_path(&src, |h| self.vfs.rename(h, &dst, replace)));
        self.inodes.lock().unwrap().rename(&src, &dst);
        reply.ok();
    }

    fn open(&self, _req: &Request, ino: INodeNo, flags: OpenFlags, _kill_suid_gid: bool, reply: ReplyOpen) {
        let path = match self.path(ino) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        let h = tri!(reply, self.vfs.open(&path));
        if h.is_dir() {
            let _ = self.vfs.close(h);
            return reply.error(Errno::EISDIR);
        }
        if flags.0 & libc::O_TRUNC != 0 {
            if let Err(e) = self.vfs.set_size(&h, 0) {
                let _ = self.vfs.close(h);
                return reply.error(errno(&e));
            }
        }
        reply.opened(self.keep(h), FopenFlags::empty());
    }

    fn create(
        &self,
        _req: &Request,
        parent: INodeNo,
        name: &OsStr,
        _mode: u32,
        _umask: u32,
        _flags: i32,
        _kill_suid_gid: bool,
        _owner: Owner,
        reply: ReplyCreate,
    ) {
        let path = match self.path(parent).and_then(|p| join(&p, name)) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        let h = tri!(reply, self.vfs.create_file(&path));
        let a = match self.vfs.attr(&h) {
            Ok(a) => a,
            Err(e) => {
                let _ = self.vfs.close(h);
                return reply.error(errno(&e));
            }
        };
        let ino = self.inodes.lock().unwrap().ino(&path);
        let attr = self.attr(ino, &a);
        reply.created(&TTL, &attr, Generation(0), self.keep(h), FopenFlags::empty());
    }

    fn read(
        &self,
        _req: &Request,
        _ino: INodeNo,
        fh: FileHandle,
        offset: u64,
        size: u32,
        _flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        reply: ReplyData,
    ) {
        let h = match self.handle(fh) {
            Ok(h) => h,
            Err(e) => return reply.error(e),
        };
        let mut buf = vec![0u8; size as usize];
        let n = tri!(reply, self.vfs.read(&h, offset, &mut buf));
        reply.data(&buf[..n]);
    }

    fn write(
        &self,
        _req: &Request,
        _ino: INodeNo,
        fh: FileHandle,
        offset: u64,
        data: &[u8],
        _write_flags: WriteFlags,
        flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        reply: ReplyWrite,
    ) {
        let h = match self.handle(fh) {
            Ok(h) => h,
            Err(e) => return reply.error(e),
        };
        let append = flags.0 & libc::O_APPEND != 0;
        tri!(reply, self.vfs.write(&h, offset, data, append));
        reply.written(data.len() as u32);
    }

    fn flush(&self, _req: &Request, _ino: INodeNo, _fh: FileHandle, _lock_owner: LockOwner, reply: ReplyEmpty) {
        // O envio acontece no último `release`; nada a fazer aqui.
        reply.ok();
    }

    fn fsync(&self, _req: &Request, _ino: INodeNo, _fh: FileHandle, _datasync: bool, reply: ReplyEmpty) {
        reply.ok();
    }

    fn release(
        &self,
        _req: &Request,
        _ino: INodeNo,
        fh: FileHandle,
        _flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        _flush: bool,
        reply: ReplyEmpty,
    ) {
        tri!(reply, self.drop_handle(fh));
        reply.ok();
    }

    fn opendir(&self, _req: &Request, ino: INodeNo, _flags: OpenFlags, reply: ReplyOpen) {
        let path = match self.path(ino) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        let a = tri!(reply, self.vfs.stat(&path));
        if !a.is_dir {
            return reply.error(Errno::ENOTDIR);
        }
        reply.opened(FileHandle(0), FopenFlags::empty());
    }

    fn readdir(&self, _req: &Request, ino: INodeNo, _fh: FileHandle, offset: u64, mut reply: ReplyDirectory) {
        let path = match self.path(ino) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        let items = tri!(reply, self.vfs.list(&path));
        let parent_ino = match infinityfs_core::parent_of(&path) {
            Some(p) => self.inodes.lock().unwrap().ino(p),
            None => 1,
        };
        let mut entries: Vec<(u64, FileType, String)> = vec![
            (ino.0, FileType::Directory, ".".into()),
            (parent_ino, FileType::Directory, "..".into()),
        ];
        {
            let mut inodes = self.inodes.lock().unwrap();
            for (name, a) in items {
                let child = if path == "/" { format!("/{name}") } else { format!("{path}/{name}") };
                let kind = if a.is_dir { FileType::Directory } else { FileType::RegularFile };
                entries.push((inodes.ino(&child), kind, name));
            }
        }
        for (i, (child, kind, name)) in entries.into_iter().enumerate().skip(offset as usize) {
            // `offset` de cada entrada = posição da próxima.
            if reply.add(INodeNo(child), (i + 1) as u64, kind, name) {
                break;
            }
        }
        reply.ok();
    }

    fn statfs(&self, _req: &Request, _ino: INodeNo, reply: ReplyStatfs) {
        let s = self.vfs.volume_stats();
        let blocks = s.total_bytes / BLOCK;
        let free = s.total_bytes.saturating_sub(s.used_bytes) / BLOCK;
        reply.statfs(blocks, free, free, 0, 0, BLOCK as u32, 255, BLOCK as u32);
    }
}

pub struct MountOptions {
    /// Pasta vazia onde montar.
    pub mount_point: std::path::PathBuf,
    /// Permite que outros usuários acessem (exige `user_allow_other` em /etc/fuse.conf).
    pub allow_other: bool,
}

/// Sistema de arquivos montado; desmonta ao chamar [`unmount`](Self::unmount) ou ao ser descartado.
pub struct Mounted {
    session: BackgroundSession,
    vfs: Arc<Vfs>,
}

impl Mounted {
    pub fn vfs(&self) -> &Arc<Vfs> {
        &self.vfs
    }

    /// Desmonta. Envios pendentes continuam na [`Vfs`] (veja [`Vfs::wait_idle`]).
    pub fn unmount(self) {
        if let Err(e) = self.session.umount_and_join() {
            eprintln!("[infinityfs] aviso ao desmontar: {e}");
        }
    }
}

/// Se a libfuse do macFUSE foi carregada. Os pacotes prontos ligam a libfuse de
/// forma fraca (`-weak-lfuse`): sem o macFUSE o programa abre normalmente, e as
/// funções dela ficam nulas, por isso a conferência antes de montar.
#[cfg(target_os = "macos")]
pub fn macfuse_available() -> bool {
    // SAFETY: dlsym com RTLD_DEFAULT e um nome terminado em NUL só consulta símbolos.
    !unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"fuse_mount_compat25".as_ptr()) }.is_null()
}

#[cfg(target_os = "linux")]
const HINT: &str = "o FUSE está instalado? `sudo apt install fuse3`";
#[cfg(target_os = "macos")]
const HINT: &str = "o macFUSE está instalado e a extensão foi permitida em Ajustes do Sistema › Privacidade e Segurança?";

/// Monta a `Vfs` em `opts.mount_point` (FUSE). Não exige root: no Linux usa o
/// `fusermount3`/`fusermount` do sistema (pacote `fuse3`); no macOS, a libfuse
/// do macFUSE.
pub fn mount(vfs: Arc<Vfs>, opts: &MountOptions) -> Result<Mounted, String> {
    #[cfg(target_os = "macos")]
    if !macfuse_available() {
        return Err("o macFUSE não está instalado: instale com `brew install --cask macfuse` (ou em                     https://macfuse.github.io) e permita a extensão em Ajustes do Sistema"
            .into());
    }
    let mp: &Path = &opts.mount_point;
    if !mp.is_dir() {
        return Err(format!("{} não é uma pasta existente", mp.display()));
    }
    let mut config = Config::default();
    config.mount_options = vec![
        MountOption::FSName("infinityfs".into()),
        #[cfg(target_os = "linux")]
        MountOption::Subtype("infinityfs".into()),
        MountOption::NoAtime,
        MountOption::NoDev,
        MountOption::NoSuid,
    ];
    // Nome no Finder e sem arquivos `._*`/.DS_Store enviados ao backend.
    #[cfg(target_os = "macos")]
    config.mount_options.extend([
        MountOption::CUSTOM("volname=InfinityFS".into()),
        MountOption::CUSTOM("noappledouble".into()),
    ]);
    if opts.allow_other {
        config.acl = fuser::SessionACL::All;
    }
    config.n_threads = Some(4);
    let fs = InfinityFuse::new(Arc::clone(&vfs));
    let session = fuser::spawn_mount(fs, mp, &config).map_err(|e| {
        format!("montagem em {} falhou: {e} ({HINT})", mp.display())
    })?;
    Ok(Mounted { session, vfs })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inode_table_renames_subtrees() {
        let mut t = Inodes::new();
        let a = t.ino("/Docs");
        let b = t.ino("/Docs/x.txt");
        let c = t.ino("/Docs/sub/y");
        let other = t.ino("/Docsy");
        assert_eq!(t.ino("/docs/X.TXT"), b);
        t.rename("/Docs", "/Arquivo");
        assert_eq!(t.path(INodeNo(a)).unwrap(), "/Arquivo");
        assert_eq!(t.path(INodeNo(b)).unwrap(), "/Arquivo/X.TXT");
        assert_eq!(t.path(INodeNo(c)).unwrap(), "/Arquivo/sub/y");
        assert_eq!(t.path(INodeNo(other)).unwrap(), "/Docsy");
        assert_eq!(t.ino("/arquivo/sub/Y"), c);
        // Troca só de caixa mantém o inode.
        t.rename("/Arquivo", "/ARQUIVO");
        assert_eq!(t.path(INodeNo(a)).unwrap(), "/ARQUIVO");
        t.remove("/Arquivo/sub/y");
        assert!(t.path(INodeNo(c)).is_err());
    }
}
