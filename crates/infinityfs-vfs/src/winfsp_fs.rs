//! Adaptador WinFsp: expõe a [`Vfs`] como uma unidade do Windows.
//!
//! Esta camada só traduz chamadas: caminhos UTF-16 ↔ `/a/b`, erros ↔
//! NTSTATUS, horários Unix ↔ FILETIME. Toda a lógica está em [`crate::vfs`].

use std::ffi::c_void;
use std::sync::Arc;

use infinityfs_core::Error;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    HLOCAL, LocalFree, NTSTATUS, STATUS_ACCESS_DENIED, STATUS_DIRECTORY_NOT_EMPTY, STATUS_END_OF_FILE,
    STATUS_FILE_IS_A_DIRECTORY, STATUS_INVALID_DEVICE_REQUEST, STATUS_IO_DEVICE_ERROR, STATUS_NOT_A_DIRECTORY,
    STATUS_OBJECT_NAME_COLLISION, STATUS_OBJECT_NAME_INVALID, STATUS_OBJECT_NAME_NOT_FOUND,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::PSECURITY_DESCRIPTOR;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_DIRECTORY,
};
use winfsp::filesystem::{
    DirBuffer, DirInfo, DirMarker, FileInfo, FileSecurity, FileSystemContext, ModificationDescriptor, OpenFileInfo,
    VolumeInfo, WideNameInfo,
};
use winfsp::host::{FileSystemHost, FineGuard, VolumeParams};
use winfsp::{FspError, U16CStr};

use crate::vfs::{Attr, Handle, Vfs};

/// `FILE_DIRECTORY_FILE` das opções de criação do NT.
const FILE_DIRECTORY_FILE: u32 = 0x0000_0001;
/// Bit de `cleanup` que indica exclusão.
const FSP_CLEANUP_DELETE: u32 = 0x01;
/// Segundos entre 1601-01-01 (FILETIME) e 1970-01-01 (Unix).
const EPOCH_DIFF: u64 = 11_644_473_600;
const ALLOCATION_UNIT: u64 = 4096;

/// Todos têm controle total: a proteção real dos dados é a criptografia do repositório.
const SDDL: PCWSTR = w!("O:BAG:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;WD)");

fn to_filetime(unix: i64) -> u64 {
    (unix.max(0) as u64 + EPOCH_DIFF) * 10_000_000
}

fn status(e: Error) -> FspError {
    let s: NTSTATUS = match &e {
        Error::NotFound(_) => STATUS_OBJECT_NAME_NOT_FOUND,
        Error::AlreadyExists(_) => STATUS_OBJECT_NAME_COLLISION,
        Error::IsDirectory(_) => STATUS_FILE_IS_A_DIRECTORY,
        Error::NotADirectory(_) => STATUS_NOT_A_DIRECTORY,
        Error::DirectoryNotEmpty(_) => STATUS_DIRECTORY_NOT_EMPTY,
        Error::InvalidPath(_) => STATUS_OBJECT_NAME_INVALID,
        Error::WrongPassphrase | Error::Locked(_) => STATUS_ACCESS_DENIED,
        _ => {
            eprintln!("[infinityfs] erro: {e}");
            STATUS_IO_DEVICE_ERROR
        }
    };
    s.into()
}

fn vpath(name: &U16CStr) -> String {
    name.to_string_lossy()
}

fn fill(info: &mut FileInfo, a: &Attr) {
    info.file_attributes = if a.is_dir { FILE_ATTRIBUTE_DIRECTORY.0 } else { FILE_ATTRIBUTE_ARCHIVE.0 };
    info.file_size = a.size;
    info.allocation_size = a.size.div_ceil(ALLOCATION_UNIT) * ALLOCATION_UNIT;
    info.creation_time = to_filetime(a.created);
    info.last_write_time = to_filetime(a.modified);
    info.change_time = info.last_write_time;
    info.last_access_time = info.last_write_time;
    info.reparse_tag = 0;
    info.index_number = 0;
    info.hard_links = 0;
    info.ea_size = 0;
}

pub struct FileCtx {
    handle: Handle,
    dir_buffer: DirBuffer,
}

pub struct InfinityFs {
    vfs: Arc<Vfs>,
    security: Vec<u8>,
    label: String,
}

impl InfinityFs {
    pub fn new(vfs: Arc<Vfs>, label: &str) -> winfsp::Result<Self> {
        Ok(Self { vfs, security: security_descriptor()?, label: label.to_owned() })
    }

    fn copy_security(&self, out: Option<&mut [c_void]>) {
        if let Some(buf) = out {
            if buf.len() >= self.security.len() {
                // SAFETY: `buf` tem pelo menos `security.len()` bytes.
                unsafe {
                    std::ptr::copy_nonoverlapping(self.security.as_ptr(), buf.as_mut_ptr().cast::<u8>(), self.security.len())
                };
            }
        }
    }

    fn info(&self, h: &Handle, out: &mut FileInfo) -> winfsp::Result<()> {
        let a = self.vfs.attr(h).map_err(status)?;
        fill(out, &a);
        Ok(())
    }
}

fn security_descriptor() -> winfsp::Result<Vec<u8>> {
    let mut psd = PSECURITY_DESCRIPTOR::default();
    let mut len = 0u32;
    // SAFETY: SDDL é uma string estática válida; liberamos o retorno com LocalFree.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(SDDL, SDDL_REVISION_1, &mut psd, Some(&mut len))?;
        let bytes = std::slice::from_raw_parts(psd.0.cast::<u8>(), len as usize).to_vec();
        LocalFree(Some(HLOCAL(psd.0)));
        Ok(bytes)
    }
}

impl FileSystemContext for InfinityFs {
    type FileContext = FileCtx;

    fn get_security_by_name(
        &self,
        file_name: &U16CStr,
        security_descriptor: Option<&mut [c_void]>,
        _reparse_point_resolver: impl FnOnce(&U16CStr) -> Option<FileSecurity>,
    ) -> winfsp::Result<FileSecurity> {
        let a = self.vfs.stat(&vpath(file_name)).map_err(status)?;
        self.copy_security(security_descriptor);
        Ok(FileSecurity {
            reparse: false,
            sz_security_descriptor: self.security.len() as u64,
            attributes: if a.is_dir { FILE_ATTRIBUTE_DIRECTORY.0 } else { FILE_ATTRIBUTE_ARCHIVE.0 },
        })
    }

    fn open(
        &self,
        file_name: &U16CStr,
        _create_options: u32,
        _granted_access: u32,
        file_info: &mut OpenFileInfo,
    ) -> winfsp::Result<Self::FileContext> {
        let handle = self.vfs.open(&vpath(file_name)).map_err(status)?;
        self.info(&handle, file_info.as_mut())?;
        Ok(FileCtx { handle, dir_buffer: DirBuffer::new() })
    }

    fn close(&self, context: Self::FileContext) {
        if let Err(e) = self.vfs.close(context.handle) {
            eprintln!("[infinityfs] erro ao fechar: {e}");
        }
    }

    fn create(
        &self,
        file_name: &U16CStr,
        create_options: u32,
        _granted_access: u32,
        _file_attributes: u32,
        _security_descriptor: Option<&[c_void]>,
        _allocation_size: u64,
        _extra_buffer: Option<&[u8]>,
        _extra_buffer_is_reparse_point: bool,
        file_info: &mut OpenFileInfo,
    ) -> winfsp::Result<Self::FileContext> {
        let path = vpath(file_name);
        let handle = if create_options & FILE_DIRECTORY_FILE != 0 {
            self.vfs.mkdir(&path)
        } else {
            self.vfs.create_file(&path)
        }
        .map_err(status)?;
        self.info(&handle, file_info.as_mut())?;
        Ok(FileCtx { handle, dir_buffer: DirBuffer::new() })
    }

    fn cleanup(&self, context: &Self::FileContext, _file_name: Option<&U16CStr>, flags: u32) {
        if flags & FSP_CLEANUP_DELETE != 0 {
            if let Err(e) = self.vfs.delete(&context.handle) {
                eprintln!("[infinityfs] erro ao apagar {}: {e}", context.handle.path());
            }
        }
    }

    fn flush(&self, context: Option<&Self::FileContext>, file_info: &mut FileInfo) -> winfsp::Result<()> {
        if let Some(ctx) = context {
            self.info(&ctx.handle, file_info)?;
        }
        Ok(())
    }

    fn get_file_info(&self, context: &Self::FileContext, file_info: &mut FileInfo) -> winfsp::Result<()> {
        self.info(&context.handle, file_info)
    }

    fn get_security(&self, _context: &Self::FileContext, security_descriptor: Option<&mut [c_void]>) -> winfsp::Result<u64> {
        self.copy_security(security_descriptor);
        Ok(self.security.len() as u64)
    }

    fn set_security(
        &self,
        _context: &Self::FileContext,
        _security_information: u32,
        _modification_descriptor: ModificationDescriptor,
    ) -> winfsp::Result<()> {
        Ok(()) // permissões não são persistidas
    }

    fn overwrite(
        &self,
        context: &Self::FileContext,
        _file_attributes: u32,
        _replace_file_attributes: bool,
        _allocation_size: u64,
        _extra_buffer: Option<&[u8]>,
        file_info: &mut FileInfo,
    ) -> winfsp::Result<()> {
        self.vfs.set_size(&context.handle, 0).map_err(status)?;
        self.info(&context.handle, file_info)
    }

    fn read_directory(
        &self,
        context: &Self::FileContext,
        _pattern: Option<&U16CStr>,
        marker: DirMarker,
        buffer: &mut [u8],
    ) -> winfsp::Result<u32> {
        let path = context.handle.path();
        if let Ok(lock) = context.dir_buffer.acquire(marker.is_none(), None) {
            let mut di = DirInfo::<255>::new();
            if path != "/" {
                let here = self.vfs.stat(&path).map_err(status)?;
                for dot in [".", ".."] {
                    di.reset();
                    fill(di.file_info_mut(), &here);
                    di.set_name(dot)?;
                    lock.write(&mut di)?;
                }
            }
            for (name, attr) in self.vfs.list(&path).map_err(status)? {
                di.reset();
                if di.set_name(&name).is_err() {
                    continue; // nome longo demais para o Windows
                }
                fill(di.file_info_mut(), &attr);
                lock.write(&mut di)?;
            }
        }
        Ok(context.dir_buffer.read(marker, buffer))
    }

    fn rename(
        &self,
        context: &Self::FileContext,
        _file_name: &U16CStr,
        new_file_name: &U16CStr,
        replace_if_exists: bool,
    ) -> winfsp::Result<()> {
        self.vfs.rename(&context.handle, &vpath(new_file_name), replace_if_exists).map_err(status)
    }

    fn set_basic_info(
        &self,
        context: &Self::FileContext,
        _file_attributes: u32,
        _creation_time: u64,
        _last_access_time: u64,
        _last_write_time: u64,
        _last_change_time: u64,
        file_info: &mut FileInfo,
    ) -> winfsp::Result<()> {
        // Atributos e datas definidos pelo usuário não são persistidos na v0.2.
        self.info(&context.handle, file_info)
    }

    fn set_delete(&self, context: &Self::FileContext, _file_name: &U16CStr, delete_file: bool) -> winfsp::Result<()> {
        if delete_file {
            self.vfs.can_delete(&context.handle).map_err(status)?;
        }
        Ok(())
    }

    fn set_file_size(
        &self,
        context: &Self::FileContext,
        new_size: u64,
        set_allocation_size: bool,
        file_info: &mut FileInfo,
    ) -> winfsp::Result<()> {
        let current = self.vfs.attr(&context.handle).map_err(status)?.size;
        // Mudar só a alocação não altera o conteúdo, exceto se ficar menor que o arquivo.
        if !set_allocation_size || new_size < current {
            self.vfs.set_size(&context.handle, new_size).map_err(status)?;
        }
        self.info(&context.handle, file_info)
    }

    fn read(&self, context: &Self::FileContext, buffer: &mut [u8], offset: u64) -> winfsp::Result<u32> {
        let size = self.vfs.attr(&context.handle).map_err(status)?.size;
        if offset >= size {
            return Err(STATUS_END_OF_FILE.into());
        }
        let n = self.vfs.read(&context.handle, offset, buffer).map_err(status)?;
        Ok(n as u32)
    }

    fn write(
        &self,
        context: &Self::FileContext,
        buffer: &[u8],
        offset: u64,
        write_to_eof: bool,
        constrained_io: bool,
        file_info: &mut FileInfo,
    ) -> winfsp::Result<u32> {
        let mut data = buffer;
        if constrained_io {
            // E/S de paginação: não pode aumentar o arquivo.
            let size = self.vfs.attr(&context.handle).map_err(status)?.size;
            if offset >= size {
                return self.info(&context.handle, file_info).map(|_| 0);
            }
            data = &buffer[..buffer.len().min((size - offset) as usize)];
        }
        self.vfs.write(&context.handle, offset, data, write_to_eof).map_err(status)?;
        self.info(&context.handle, file_info)?;
        Ok(data.len() as u32)
    }

    fn get_volume_info(&self, out_volume_info: &mut VolumeInfo) -> winfsp::Result<()> {
        let s = self.vfs.volume_stats();
        out_volume_info.total_size = s.total_bytes;
        out_volume_info.free_size = s.total_bytes - s.used_bytes;
        out_volume_info.set_volume_label(&self.label);
        Ok(())
    }

    fn set_volume_label(&self, _volume_label: &U16CStr, volume_info: &mut VolumeInfo) -> winfsp::Result<()> {
        self.get_volume_info(volume_info)
    }

    fn get_stream_info(&self, _context: &Self::FileContext, _buffer: &mut [u8]) -> winfsp::Result<u32> {
        Err(STATUS_INVALID_DEVICE_REQUEST.into())
    }
}

/// Opções de montagem.
pub struct MountOptions {
    /// Letra ("T:") ou pasta vazia onde montar.
    pub mount_point: String,
    pub label: String,
}

/// Unidade montada. O WinFsp desmonta ao descartar o host.
pub struct Mounted {
    host: FileSystemHost<InfinityFs, FineGuard>,
    vfs: Arc<Vfs>,
}

impl Mounted {
    pub fn vfs(&self) -> &Arc<Vfs> {
        &self.vfs
    }

    /// Desmonta a unidade. Envios pendentes continuam na [`Vfs`] (veja
    /// [`Vfs::wait_idle`]) e, se interrompidos, são retomados na próxima montagem.
    pub fn unmount(mut self) {
        self.host.stop();
        self.host.unmount();
    }
}

/// Carrega a DLL do WinFsp a partir da pasta de instalação registrada pelo
/// instalador (`HKLM\SOFTWARE\WOW6432Node\WinFsp\InstallDir`). Com a DLL já
/// carregada, o DELAYLOAD a reaproveita. Sem isso, o Windows só procuraria a
/// DLL ao lado do executável e no PATH. Falhas são ignoradas: `winfsp_init`
/// ainda tenta os caminhos padrão e dá a mensagem de erro.
fn preload_installed_winfsp() {
    use windows::core::{w, HSTRING};
    use windows::Win32::System::LibraryLoader::LoadLibraryW;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};

    let dll = if cfg!(target_arch = "aarch64") { "winfsp-a64.dll" } else { "winfsp-x64.dll" };
    for key in [w!("SOFTWARE\\WOW6432Node\\WinFsp"), w!("SOFTWARE\\WinFsp")] {
        let mut buf = [0u16; 1024];
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: buffer e tamanho válidos; RRF_RT_REG_SZ garante texto terminado em nulo.
        let status = unsafe {
            RegGetValueW(HKEY_LOCAL_MACHINE, key, w!("InstallDir"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size))
        };
        if status.is_err() {
            continue;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let dir = std::path::PathBuf::from(String::from_utf16_lossy(&buf[..len]));
        let path = HSTRING::from(dir.join("bin").join(dll).as_os_str());
        // SAFETY: caminho absoluto de uma DLL do sistema; só carrega o módulo.
        if unsafe { LoadLibraryW(&path) }.is_ok() {
            return;
        }
    }
}

/// Carrega o WinFsp, cria o sistema de arquivos e monta.
pub fn mount(vfs: Arc<Vfs>, opts: &MountOptions) -> std::result::Result<Mounted, String> {
    preload_installed_winfsp();
    winfsp::winfsp_init().map_err(|_| {
        "WinFsp não encontrado. Instale em https://winfsp.dev/rel/ e tente de novo.".to_string()
    })?;

    let mut params = VolumeParams::new();
    params
        .filesystem_name("InfinityFS")
        .sector_size(4096)
        .sectors_per_allocation_unit(1)
        .max_component_length(255)
        .volume_creation_time(to_filetime(infinityfs_core::metadata::now()))
        .volume_serial_number(0x1F5_2026)
        .file_info_timeout(1000)
        .case_sensitive_search(false)
        .case_preserved_names(true)
        .unicode_on_disk(true)
        .persistent_acls(true)
        .post_cleanup_when_modified_only(true);

    let ctx = InfinityFs::new(Arc::clone(&vfs), &opts.label).map_err(|e| format!("descritor de segurança: {e:?}"))?;
    let mut host = FileSystemHost::<InfinityFs, FineGuard>::new(params, ctx).map_err(|e| format!("criação do sistema de arquivos: {e:?}"))?;
    host.mount(opts.mount_point.as_str()).map_err(|e| format!("montagem em {}: {e:?}", opts.mount_point))?;
    host.start().map_err(|e| format!("início do despachante: {e:?}"))?;
    Ok(Mounted { host, vfs })
}
