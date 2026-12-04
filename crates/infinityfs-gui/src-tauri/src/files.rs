//! Cópias entre o disco local e o repositório, pela camada virtual (os mesmos
//! caminhos usados pela unidade montada). Funções síncronas: rode-as em
//! `spawn_blocking`.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use infinityfs_core::{Error as CoreError, TransferKind};
use infinityfs_vfs::{Handle, Vfs};

const BUF: usize = 1024 * 1024;

pub fn join(dir: &str, name: &str) -> String {
    format!("{}/{}", dir.trim_end_matches('/'), name)
}

pub fn name_of(vpath: &str) -> &str {
    vpath.rsplit('/').next().unwrap_or(vpath)
}

/// Fecha o handle mesmo quando `f` falha.
fn with_handle<T>(vfs: &Vfs, h: Handle, f: impl FnOnce(&Handle) -> Result<T>) -> Result<T> {
    let r = f(&h);
    let closed = vfs.close(h);
    let v = r?;
    closed?;
    Ok(v)
}

/// Cria a pasta virtual se ainda não existir.
pub fn ensure_dir(vfs: &Vfs, vpath: &str) -> Result<()> {
    match vfs.stat(vpath) {
        Ok(a) if a.is_dir => Ok(()),
        Ok(_) => bail!("{vpath} já existe e não é uma pasta"),
        Err(_) => Ok(vfs.close(vfs.mkdir(vpath)?)?),
    }
}

/// Envia um arquivo ou pasta local para dentro da pasta virtual `dest_dir`.
/// O arquivo vai para a área de preparo e é enviado em segundo plano.
pub fn upload(vfs: &Vfs, src: &Path, dest_dir: &str) -> Result<()> {
    let name = src.file_name().with_context(|| format!("caminho inválido: {}", src.display()))?.to_string_lossy();
    let target = join(dest_dir, &name);
    let meta = std::fs::metadata(src).with_context(|| format!("não foi possível ler {}", src.display()))?;
    if meta.is_dir() {
        ensure_dir(vfs, &target)?;
        let mut entries: Vec<PathBuf> = std::fs::read_dir(src)?.filter_map(|e| e.ok().map(|e| e.path())).collect();
        entries.sort();
        for e in entries {
            // Links simbólicos são ignorados de propósito.
            if std::fs::symlink_metadata(&e).is_ok_and(|m| m.file_type().is_symlink()) {
                continue;
            }
            upload(vfs, &e, &target)?;
        }
        Ok(())
    } else {
        copy_in(vfs, src, &target, meta.len())
    }
}

fn copy_in(vfs: &Vfs, src: &Path, vpath: &str, size: u64) -> Result<()> {
    let activity = vfs.engine().activity();
    let transfer = activity.start(TransferKind::Upload, format!("Preparando {vpath}"), size);
    let mut input = File::open(src).with_context(|| format!("não foi possível abrir {}", src.display()))?;
    let h = match vfs.create_file(vpath) {
        Ok(h) => h,
        Err(CoreError::AlreadyExists(_)) => {
            let h = vfs.open(vpath)?;
            if h.is_dir() {
                vfs.close(h)?;
                bail!("{vpath} já existe e é uma pasta");
            }
            if let Err(e) = vfs.set_size(&h, 0) {
                vfs.close(h)?;
                return Err(e.into());
            }
            h
        }
        Err(e) => return Err(e.into()),
    };
    let r = (|| -> Result<()> {
        let mut buf = vec![0u8; BUF];
        let mut offset = 0u64;
        loop {
            let n = input.read(&mut buf)?;
            if n == 0 {
                return Ok(());
            }
            vfs.write(&h, offset, &buf[..n], false)?;
            offset += n as u64;
            transfer.advance(n as u64);
        }
    })();
    if let Err(e) = r {
        // Não deixa um arquivo pela metade no repositório.
        let _ = vfs.delete(&h);
        let _ = vfs.close(h);
        return Err(e.context(format!("copiando {}", src.display())));
    }
    vfs.close(h)?;
    Ok(())
}

/// Recusa nomes vindos do índice que escapariam da pasta de destino.
fn safe_name(name: &str) -> Result<&str> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['\\', ':', '/']) {
        bail!("nome inválido no índice: {name}");
    }
    Ok(name)
}

/// Baixa um arquivo ou pasta virtual para dentro da pasta local `dest_dir`.
pub fn download(vfs: &Vfs, vpath: &str, dest_dir: &Path) -> Result<()> {
    let attr = vfs.stat(vpath)?;
    let name = if vpath == "/" { "InfinityFS" } else { safe_name(name_of(vpath))? };
    let target = dest_dir.join(name);
    if attr.is_dir {
        std::fs::create_dir_all(&target)?;
        for (child, _) in vfs.list(vpath)? {
            download(vfs, &join(vpath, &child), &target)?;
        }
        return Ok(());
    }
    let activity = vfs.engine().activity();
    let transfer = activity.start(TransferKind::Download, vpath, attr.size);
    let partial = target.with_extension(match target.extension() {
        Some(ext) => format!("{}.ifs-partial", ext.to_string_lossy()),
        None => "ifs-partial".into(),
    });
    let h = vfs.open(vpath)?;
    let r = with_handle(vfs, h, |h| {
        let mut out = File::create(&partial).with_context(|| format!("não foi possível criar {}", partial.display()))?;
        let mut buf = vec![0u8; BUF];
        let mut offset = 0u64;
        loop {
            let n = vfs.read(h, offset, &mut buf)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            offset += n as u64;
            transfer.advance(n as u64);
        }
        out.sync_all()?;
        Ok(())
    });
    match r {
        Ok(()) => {
            std::fs::rename(&partial, &target)?;
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_file(&partial);
            Err(e.context(format!("baixando {vpath}")))
        }
    }
}

/// Apaga um arquivo ou uma pasta com todo o conteúdo.
pub fn delete(vfs: &Vfs, vpath: &str) -> Result<()> {
    if vpath == "/" {
        bail!("a raiz não pode ser apagada");
    }
    let h = vfs.open(vpath)?;
    with_handle(vfs, h, |h| {
        if h.is_dir() {
            for (child, _) in vfs.list(vpath)? {
                delete(vfs, &join(vpath, &child))?;
            }
        }
        Ok(vfs.delete(h)?)
    })
}

pub fn rename(vfs: &Vfs, src: &str, dst: &str) -> Result<()> {
    let h = vfs.open(src)?;
    with_handle(vfs, h, |h| Ok(vfs.rename(h, dst, false)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(join("/", "a"), "/a");
        assert_eq!(join("/x/", "a"), "/x/a");
        assert_eq!(name_of("/x/a.txt"), "a.txt");
        assert!(safe_name("..").is_err());
        assert!(safe_name("C:x").is_err());
        assert!(safe_name("ok.txt").is_ok());
    }
}
