//! Montagem no sistema operacional: unidade do Windows (WinFsp) ou pasta no
//! Linux (FUSE) e no macOS (macFUSE, feature `macfuse`), com a mesma interface
//! para a CLI e a interface gráfica.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use infinityfs_vfs::Vfs;

/// Se este binário sabe montar (no macOS, só com a feature `macfuse`).
pub const SUPPORTED: bool = cfg!(any(windows, target_os = "linux", all(target_os = "macos", feature = "macfuse")));

/// Onde e como montar.
#[derive(Debug, Clone)]
pub struct MountTarget {
    /// Windows: letra ("T:") ou pasta inexistente. Linux/macOS: pasta vazia
    /// existente (`~/` é expandido).
    pub mount_point: String,
    /// Nome exibido no Explorer (só Windows).
    pub label: String,
    /// Acesso para outros usuários (Linux: exige `user_allow_other`; macOS).
    pub allow_other: bool,
}

impl MountTarget {
    pub fn new(mount_point: impl Into<String>) -> Self {
        Self { mount_point: mount_point.into(), label: "InfinityFS".into(), allow_other: false }
    }
}

/// Sistema de arquivos montado.
pub struct Mounted {
    #[cfg(windows)]
    inner: infinityfs_vfs::winfsp_fs::Mounted,
    #[cfg(any(target_os = "linux", all(target_os = "macos", feature = "macfuse")))]
    inner: infinityfs_vfs::fuse_fs::Mounted,
    #[cfg(not(any(windows, target_os = "linux", all(target_os = "macos", feature = "macfuse"))))]
    inner: std::convert::Infallible,
    mount_point: String,
}

impl Mounted {
    pub fn mount_point(&self) -> &str {
        &self.mount_point
    }

    /// Desmonta. Envios pendentes continuam na [`Vfs`].
    pub fn unmount(self) {
        #[cfg(any(windows, target_os = "linux", all(target_os = "macos", feature = "macfuse")))]
        self.inner.unmount();
        #[cfg(not(any(windows, target_os = "linux", all(target_os = "macos", feature = "macfuse"))))]
        match self.inner {}
    }
}

/// Monta a `Vfs`. A chamada é síncrona (o WinFsp/FUSE criam as próprias
/// threads); de dentro do Tokio, use `block_in_place` ou `spawn_blocking`.
#[cfg(windows)]
pub fn mount(vfs: Arc<Vfs>, target: &MountTarget) -> Result<Mounted> {
    use infinityfs_vfs::winfsp_fs::{self, MountOptions};
    let opts = MountOptions { mount_point: target.mount_point.clone(), label: target.label.clone() };
    let inner = winfsp_fs::mount(vfs, &opts).map_err(|e| anyhow::anyhow!(e))?;
    Ok(Mounted { inner, mount_point: target.mount_point.clone() })
}

#[cfg(any(target_os = "linux", all(target_os = "macos", feature = "macfuse")))]
pub fn mount(vfs: Arc<Vfs>, target: &MountTarget) -> Result<Mounted> {
    use infinityfs_vfs::fuse_fs::{self, MountOptions};
    let mount_point = expand_home(&target.mount_point);
    let inner =
        fuse_fs::mount(vfs, &MountOptions { mount_point, allow_other: target.allow_other }).map_err(|e| anyhow::anyhow!(e))?;
    Ok(Mounted { inner, mount_point: target.mount_point.clone() })
}

#[cfg(not(any(windows, target_os = "linux", all(target_os = "macos", feature = "macfuse"))))]
pub fn mount(_vfs: Arc<Vfs>, _target: &MountTarget) -> Result<Mounted> {
    if cfg!(target_os = "macos") {
        anyhow::bail!("esta versão foi compilada sem montagem; no macOS, compile com `--features macfuse` (exige o macFUSE)")
    }
    anyhow::bail!("montagem não suportada neste sistema")
}

/// Letras de unidade livres (Windows), da Z para a D.
pub fn free_drive_letters() -> Vec<String> {
    if !cfg!(windows) {
        return Vec::new();
    }
    ('D'..='Z').rev().filter(|c| !std::path::Path::new(&format!("{c}:\\")).exists()).map(|c| format!("{c}:")).collect()
}

/// Ponto de montagem sugerido: T: (ou a primeira letra livre) no Windows,
/// `~/InfinityFS` no Linux e no macOS.
pub fn default_mount_point() -> String {
    if cfg!(windows) {
        let free = free_drive_letters();
        if free.iter().any(|l| l == "T:") {
            "T:".into()
        } else {
            free.into_iter().next().unwrap_or_else(|| "T:".into())
        }
    } else {
        "~/InfinityFS".into()
    }
}

/// Expande `~/` para a pasta pessoal.
pub fn expand_home(p: &str) -> PathBuf {
    match (p.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(p),
    }
}
